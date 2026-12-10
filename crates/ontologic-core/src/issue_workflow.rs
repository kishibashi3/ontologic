//! Issue #45 の CLI から使う暫定の保存と表示。

use std::error::Error;
use std::fmt::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use oxigraph::model::vocab::rdf;
use oxigraph::model::*;
use oxigraph::store::Store;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const RECORDS: &str = "urn:ontologic:record:";
const PROPOSALS: &str = "urn:ontologic:proposal:";
const CONFIRMATIONS: &str = "urn:ontologic:confirmation:";
const PROPOSER: &str = "rule:issue-lines";

const USAGE: &str = "ontologic ingest <file>\n\
    ontologic proposals\n\
    ontologic confirm <proposal-id> --by <actor>\n\
    ontologic issues\n\n\
    Run in the workspace directory. Data is stored in .ontologic/.\n\
    UTF-8 input uses 課題: <title>, optionally followed by 担当: <assignee>\n\
    and/or 期限: <due date> on consecutive lines. The extractor proposes as rule:issue-lines.\n\
    Confirmation times are Unix timestamps in seconds.";

fn node(iri: impl Into<String>) -> NamedNode {
    NamedNode::new_unchecked(iri)
}

fn property(local: &str) -> NamedNode {
    node(format!("urn:ontologic:property:{local}"))
}

/// Temporary CLI entry point for issue #45.
#[doc(hidden)]
pub fn run_issue_workflow(workspace: &Path, args: &[String]) -> Result<String> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let path = workspace.join(".ontologic");
    match args.as_slice() {
        ["--help" | "-h"] => Ok(USAGE.into()),
        ["ingest", file] => {
            let original = std::fs::read_to_string(workspace.join(file))?;
            ingest(&Store::open(path)?, &original)
        }
        ["proposals"] if !path.try_exists()? => Ok(String::new()),
        ["issues"] if !path.try_exists()? => Ok(String::new()),
        ["proposals"] => render(&Store::open(path)?, Layer::Proposal),
        ["issues"] => render(&Store::open(path)?, Layer::Confirmed(u64::MAX)),
        ["confirm", id, "--by", actor] if path.try_exists()? => {
            confirm(&Store::open(path)?, id, actor)
        }
        ["confirm", _, "--by", _] => Err("unknown proposal".into()),
        _ => Err(USAGE.into()),
    }
}

struct Source<'a> {
    record: &'a NamedNode,
    line: usize,
}

fn fact_quads(graph: &NamedNode, fact: Triple, source: Option<Source<'_>>) -> Result<[Quad; 4]> {
    let source = source
        .filter(|source| source.line > 0)
        .ok_or("a fact needs a source")?;
    let annotation = BlankNode::default();
    Ok([
        Quad::new(
            fact.subject.clone(),
            fact.predicate.clone(),
            fact.object.clone(),
            graph.clone(),
        ),
        Quad::new(
            annotation.clone(),
            rdf::REIFIES.into_owned(),
            fact,
            graph.clone(),
        ),
        Quad::new(
            annotation.clone(),
            property("record"),
            source.record.clone(),
            graph.clone(),
        ),
        Quad::new(
            annotation,
            property("line"),
            Literal::from(source.line as u64),
            graph.clone(),
        ),
    ])
}

fn next_id(
    graphs: impl Iterator<Item = std::result::Result<NamedOrBlankNode, oxigraph::store::StorageError>>,
    prefix: &str,
) -> Result<u64> {
    let mut maximum = 0;
    for graph in graphs {
        if let NamedOrBlankNode::NamedNode(graph) = graph?
            && let Some(id) = graph.as_str().strip_prefix(prefix)
        {
            maximum = maximum.max(id.parse::<u64>()?);
        }
    }
    maximum
        .checked_add(1)
        .ok_or_else(|| "identifier exhausted".into())
}

fn ingest(store: &Store, original: &str) -> Result<String> {
    let mut tx = store.start_transaction()?;
    let number = next_id(tx.named_graphs(), RECORDS)?;
    let record = node(format!("{RECORDS}{number}"));
    tx.insert(&Quad::new(
        record.clone(),
        property("original"),
        Literal::new_simple_literal(original),
        record.clone(),
    ));

    let mut proposal = None;
    for (index, line) in original.lines().enumerate() {
        let line_number = index + 1;
        let Some((label, value)) = line.trim().split_once([':', '：']) else {
            proposal = None;
            continue;
        };
        let value = value.trim();
        let field = match (label.trim(), value.is_empty()) {
            ("課題", false) => {
                let graph = node(format!("{PROPOSALS}{number}-{line_number}"));
                tx.insert(&Quad::new(
                    graph.clone(),
                    property("proposer"),
                    Literal::from(PROPOSER),
                    graph.clone(),
                ));
                proposal = Some(graph);
                "title"
            }
            ("担当", false) => "assignee",
            ("期限", false) => "due",
            _ => {
                proposal = None;
                continue;
            }
        };
        if let Some(graph) = &proposal {
            let fact = Triple::new(graph.clone(), property(field), Literal::from(value));
            for quad in fact_quads(
                graph,
                fact,
                Some(Source {
                    record: &record,
                    line: line_number,
                }),
            )? {
                tx.insert(&quad);
            }
        }
    }
    tx.commit()?;
    Ok(format!("record {number}"))
}

fn confirm(store: &Store, id: &str, actor: &str) -> Result<String> {
    let actor = actor.trim();
    if actor.is_empty() || actor.chars().any(char::is_control) {
        return Err("invalid confirmer".into());
    }
    let proposal = NamedNode::new(format!("{PROPOSALS}{id}")).map_err(|_| "unknown proposal")?;
    let mut tx = store.start_transaction()?;
    let quads = tx
        .quads_for_pattern(None, None, None, Some(proposal.as_ref().into()))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if quads.is_empty() {
        let version = property("confirmedVersion");
        let confirmed = tx
            .quads_for_pattern(
                Some(proposal.as_ref().into()),
                Some(version.as_ref()),
                None,
                Some(GraphNameRef::DefaultGraph),
            )
            .next()
            .transpose()?
            .is_some();
        return Err(if confirmed {
            "proposal already confirmed"
        } else {
            "unknown proposal"
        }
        .into());
    }
    let proposer = quads
        .iter()
        .find_map(|quad| (quad.predicate == property("proposer")).then_some(&quad.object));
    let Some(Term::Literal(proposer)) = proposer else {
        return Err("proposal has no proposer".into());
    };
    if proposer.value() == actor {
        return Err("proposer and confirmer must differ".into());
    }

    let version = next_id(tx.named_graphs(), CONFIRMATIONS)?;
    let graph = node(format!("{CONFIRMATIONS}{version}"));
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    for mut quad in quads {
        tx.remove(&quad);
        quad.graph_name = graph.clone().into();
        tx.insert(&quad);
    }
    tx.remove_named_graph(proposal.as_ref())?;
    for (key, value) in [
        ("confirmer", Literal::from(actor)),
        ("confirmedAt", Literal::from(timestamp)),
    ] {
        tx.insert(&Quad::new(
            proposal.clone(),
            property(key),
            value,
            graph.clone(),
        ));
    }
    tx.insert(&Quad::new(
        proposal,
        property("confirmedVersion"),
        Literal::from(version),
        GraphName::DefaultGraph,
    ));
    tx.commit()?;
    Ok(format!(
        "confirmed {id} version {version} by {actor} at {timestamp}"
    ))
}

enum Layer {
    Proposal,
    Confirmed(u64),
}

fn render(store: &Store, layer: Layer) -> Result<String> {
    let store = store.start_transaction()?;
    let mut rows = Vec::new();
    for graph in store.named_graphs() {
        let NamedOrBlankNode::NamedNode(graph) = graph? else {
            continue;
        };
        let version = match layer {
            Layer::Proposal if graph.as_str().starts_with(PROPOSALS) => 0,
            Layer::Confirmed(limit) => {
                let Some(version) = graph.as_str().strip_prefix(CONFIRMATIONS) else {
                    continue;
                };
                let version = version.parse::<u64>()?;
                if version > limit {
                    continue;
                }
                version
            }
            Layer::Proposal => continue,
        };
        for quad in
            store.quads_for_pattern(None, Some(rdf::REIFIES), None, Some(graph.as_ref().into()))
        {
            let quad = quad?;
            let Term::Triple(fact) = quad.object else {
                return Err("invalid reified fact".into());
            };
            let NamedOrBlankNode::NamedNode(proposal) = fact.subject else {
                return Err("invalid proposal identifier".into());
            };
            let id = proposal
                .as_str()
                .strip_prefix(PROPOSALS)
                .ok_or("invalid proposal identifier")?;
            let Term::Literal(value) = fact.object else {
                return Err("invalid fact value".into());
            };
            let label = match fact.predicate.as_str() {
                "urn:ontologic:property:title" => "課題",
                "urn:ontologic:property:assignee" => "担当",
                "urn:ontologic:property:due" => "期限",
                _ => return Err("unknown issue field".into()),
            };
            let source = |key| -> Result<Term> {
                let property = property(key);
                Ok(store
                    .quads_for_pattern(
                        Some(quad.subject.as_ref()),
                        Some(property.as_ref()),
                        None,
                        Some(graph.as_ref().into()),
                    )
                    .next()
                    .transpose()?
                    .ok_or("fact is missing its source")?
                    .object)
            };
            let Term::NamedNode(record) = source("record")? else {
                return Err("invalid source record".into());
            };
            let record = record
                .as_str()
                .strip_prefix(RECORDS)
                .ok_or("invalid source record")?
                .parse::<u64>()?;
            let Term::Literal(line) = source("line")? else {
                return Err("invalid source line".into());
            };
            let line = line.value().parse::<usize>()?;
            rows.push((
                version,
                record,
                line,
                format!(
                    "{id}\t{label}: {value}\t[record {record}, line {line}]",
                    value = value.value().replace('\t', "\\t").replace('\r', "\\r")
                ),
            ));
        }
    }
    rows.sort_unstable();
    let mut output = String::new();
    for (_, _, _, row) in rows {
        writeln!(output, "{row}")?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_is_required_for_each_fact() {
        let graph = node(format!("{PROPOSALS}1-1"));
        let record = node(format!("{RECORDS}1"));
        let fact = Triple::new(graph.clone(), property("title"), Literal::from("課題"));
        assert!(fact_quads(&graph, fact.clone(), None).is_err());
        assert!(
            fact_quads(
                &graph,
                fact,
                Some(Source {
                    record: &record,
                    line: 0
                })
            )
            .is_err()
        );
    }

    #[test]
    fn confirmation_preserves_previous_versions_and_failed_operations_are_inert() -> Result<()> {
        let store = Store::new()?;
        let original =
            "会議\r\n課題: 校正\r\n担当: 担当A\r\n\r\n課題：提出\r\n期限: 2026-12-11\r\n";
        assert_eq!(ingest(&store, original)?, "record 1");
        assert!(store.contains(&Quad::new(
            node(format!("{RECORDS}1")),
            property("original"),
            Literal::from(original),
            node(format!("{RECORDS}1"))
        ))?);

        let before = store.iter().collect::<std::result::Result<Vec<_>, _>>()?;
        assert!(confirm(&store, "1-2", PROPOSER).is_err());
        assert!(confirm(&store, "1-2", " ").is_err());
        assert!(confirm(&store, "1-99", "reviewer").is_err());
        assert_eq!(
            store.iter().collect::<std::result::Result<Vec<_>, _>>()?,
            before
        );
        assert_eq!(render(&store, Layer::Confirmed(0))?, "");
        assert!(confirm(&store, "1-2", "reviewer")?.starts_with("confirmed 1-2 version 1"));
        let first = render(&store, Layer::Confirmed(1))?;
        assert_eq!(
            first,
            "1-2\t課題: 校正\t[record 1, line 2]\n1-2\t担当: 担当A\t[record 1, line 3]\n"
        );
        assert_eq!(
            render(&store, Layer::Proposal)?,
            "1-5\t課題: 提出\t[record 1, line 5]\n1-5\t期限: 2026-12-11\t[record 1, line 6]\n"
        );

        let before = store.iter().collect::<std::result::Result<Vec<_>, _>>()?;
        assert_eq!(
            confirm(&store, "1-2", "reviewer")
                .err()
                .map(|error| error.to_string())
                .as_deref(),
            Some("proposal already confirmed")
        );
        assert_eq!(
            store.iter().collect::<std::result::Result<Vec<_>, _>>()?,
            before
        );
        assert!(confirm(&store, "1-5", "reviewer")?.starts_with("confirmed 1-5 version 2"));
        assert_eq!(render(&store, Layer::Confirmed(1))?, first);
        assert_eq!(
            render(&store, Layer::Confirmed(2))?,
            format!(
                "{first}1-5\t課題: 提出\t[record 1, line 5]\n1-5\t期限: 2026-12-11\t[record 1, line 6]\n"
            )
        );
        assert_eq!(render(&store, Layer::Proposal)?, "");
        Ok(())
    }
}
