use std::fmt::Write as _;

use ontologic_core::{
    backend::{Conflict, ConflictKind, ConflictTarget},
    model::{Basis, Candidate, Fact, IndividualId, Literal, Source, Term},
};

use time::OffsetDateTime;

const PAGE: &str = include_str!("../../web/resolution.html");

pub(super) fn page(open: &[Conflict], resolved: &[Conflict]) -> String {
    PAGE.replace(
        "<!-- queue -->",
        &format!(
            "{}{}",
            queue("未解決", open, "未解決の衝突はありません。"),
            queue("解決済み", resolved, "解決済みの衝突はありません。"),
        ),
    )
}

fn queue(title: &str, conflicts: &[Conflict], empty: &str) -> String {
    let mut html = format!("<section><h2>{title}（{}）</h2>", conflicts.len());
    if conflicts.is_empty() {
        let _ = write!(html, "<p role=\"status\">{empty}</p>");
    }
    for conflict in conflicts {
        let kind = match &conflict.kind {
            ConflictKind::Identity => "名寄せ".into(),
            ConflictKind::TypeMismatch => "型の不適合".into(),
            ConflictKind::SourceContradiction => "出典の矛盾".into(),
            ConflictKind::Other(name) => escape(name),
        };
        let target = match &conflict.target {
            ConflictTarget::Individual(id) => individual(id),
            ConflictTarget::Fact(iri) | ConflictTarget::Type(iri) => escape(iri.as_str()),
            ConflictTarget::Link(id) => format!("接続 {}", id.0),
        };
        let _ = write!(
            html,
            "<details id=\"conflict-{}\"><summary>{kind} <code>衝突 {}</code> · {target}</summary>",
            conflict.id.0, conflict.id.0
        );
        html.push_str("<h3>候補</h3>");
        html.push_str(&list(conflict.candidates.iter().map(describe), "記録なし"));
        if let Some(id) = conflict.pending_proposal {
            let _ = write!(html, "<p class=\"proposal\">提案 {}</p>", id.0);
        }

        html.push_str("<h3>根拠</h3>");
        html.push_str(&list(conflict.basis.iter().map(basis), "記録なし"));

        if let Some(resolution) = &conflict.resolution {
            let proposer = resolution
                .proposed_by
                .as_ref()
                .map_or_else(|| "記録なし".into(), |actor| escape(actor.as_str()));
            let _ = write!(
                html,
                "<h3>解決記録</h3><dl><dt>解いた人</dt><dd>{}</dd><dt>提案者</dt><dd>{proposer}</dd><dt>日時（UTC）</dt><dd>{}</dd><dt>判断の根拠</dt><dd>{}</dd></dl>",
                escape(resolution.resolved_by.as_str()),
                resolved_at(resolution.at),
                basis(&resolution.basis)
            );
        }
        html.push_str("</details>");
    }
    html.push_str("</section>");
    html
}

fn resolved_at(seconds: u64) -> String {
    let date = i64::try_from(seconds)
        .ok()
        .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok());
    date.map_or_else(
        || format!("表示範囲外（UNIX 秒 {seconds}）"),
        |date| {
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                date.year(),
                u8::from(date.month()),
                date.day(),
                date.hour(),
                date.minute()
            )
        },
    )
}

fn describe(candidate: &Candidate) -> String {
    match candidate {
        Candidate::AddFact(value) => format!("事実の追加 · {}", fact(value)),
        Candidate::Retract { key, basis } => {
            format!("事実の取り消し · {} · {}", fact(key.fact()), source(basis))
        }
        Candidate::ChangeType(change) => format!(
            "型の変更 · {} · 取り消しの根拠 {}<div>追加{}</div><div>取り消し{}</div>",
            escape(change.type_id.as_str()),
            source(&change.basis),
            list(change.add.iter().map(fact), "なし"),
            list(change.retract.iter().map(|key| fact(key.fact())), "なし")
        ),
        Candidate::ClaimIdentity { a, b, basis: entry } => format!(
            "同一と接続する · {} ⇔ {} · {}",
            individual(a),
            individual(b),
            basis(entry)
        ),
        Candidate::RevokeIdentity { link, basis: entry } => {
            format!("接続 {} を取り消す · {}", link.0, basis(entry))
        }
        Candidate::Split(spec) => format!(
            "個体の分解 · {} · {}{}",
            individual(&spec.individual),
            basis(&spec.basis),
            list(
                spec.parts.iter().map(|part| format!(
                    "{}{}",
                    individual(&part.id),
                    list(part.facts.iter().map(|key| fact(key.fact())), "なし")
                )),
                "なし"
            )
        ),
        Candidate::SplitType(spec) => format!(
            "型の分解 · {} · {}{}",
            escape(spec.ty.as_str()),
            basis(&spec.basis),
            list(
                spec.parts.iter().map(|part| format!(
                    "{}{}",
                    escape(part.id.as_str()),
                    list(part.facts.iter().map(|key| fact(key.fact())), "なし")
                )),
                "なし"
            )
        ),
    }
}

fn list(items: impl Iterator<Item = String>, empty: &str) -> String {
    let mut items = items.peekable();
    if items.peek().is_none() {
        return format!("<p>{empty}</p>");
    }
    let mut html = String::from("<ul>");
    for item in items {
        let _ = write!(html, "<li>{item}</li>");
    }
    html.push_str("</ul>");
    html
}

fn individual(id: &IndividualId) -> String {
    format!(
        "{}.{} <code>{}</code>",
        escape(id.namespace().as_str()),
        escape(id.local()),
        escape(id.iri().as_str())
    )
}

fn fact(fact: &Fact) -> String {
    let value = match fact.object() {
        Term::Iri(iri) => escape(iri.as_str()),
        Term::Literal(Literal::Plain(value)) => escape(value),
        Term::Literal(Literal::Lang { value, lang }) => {
            format!("{} ({})", escape(value), escape(lang))
        }
        Term::Literal(Literal::Typed { value, datatype }) => {
            format!("{} ({})", escape(value), escape(datatype.as_str()))
        }
        Term::NoRecord => "記録なし".into(),
    };
    format!(
        "{} · {} · {value} · {}",
        escape(fact.subject().as_str()),
        escape(fact.predicate().as_str()),
        source(fact.source())
    )
}

fn basis(entry: &Basis) -> String {
    match entry {
        Basis::Statement(statement) => escape(statement),
        Basis::Source(entry) => source(entry),
    }
}

fn source(source: &Source) -> String {
    let id = source.record().as_str();
    let mut path = String::new();
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'~') {
            path.push(char::from(byte));
        } else {
            let _ = write!(path, "%{byte:02X}");
        }
    }
    format!(
        "<a href=\"/records/{path}\">{} · {}</a>",
        escape(id),
        escape(source.location().as_str())
    )
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ontologic_core::{
        Store,
        backend::NewRecord,
        model::{
            Iri, Location, ModelError, Namespace, SplitPart, SplitSpec, TypeChange, TypeId,
            TypeSplitPart, TypeSplitSpec,
        },
    };

    #[test]
    fn individual_display_distinguishes_dotted_names() -> Result<(), ModelError> {
        let a = IndividualId::new(Namespace::new("A.B")?, "田中")?;
        let b = IndividualId::new(Namespace::new("A")?, "B.田中")?;
        assert_ne!(individual(&a), individual(&b));
        Ok(())
    }

    #[test]
    fn candidate_details_show_facts_at_their_destinations() -> Result<(), Box<dyn std::error::Error>>
    {
        let (new_source, old_source) = tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::in_memory()?;
                let record = store
                    .register_record(NewRecord {
                        body: b"new fixture fact\nold fixture fact".to_vec(),
                        origin: "resolution-fixture.txt".into(),
                        content_hash: "candidate-details-fixture".into(),
                    })
                    .await?;
                let new_source = store.source(&record, Location::new("L1")?).await?;
                let old_source = store.source(&record, Location::new("L2")?).await?;
                Ok::<_, ontologic_core::Error>((new_source, old_source))
            })?;
        let record_link = format!("/records/{}\"", new_source.record().as_str());
        let type_id = TypeId::new("fixture")?;
        let ty = type_id.iri();
        let predicate = Iri::new("urn:fixture:attribute")?;
        let new = Fact::new(
            ty.clone(),
            predicate.clone(),
            Term::Literal(Literal::Plain("<new>".into())),
            new_source,
        );
        let old = Fact::new(
            ty.clone(),
            predicate,
            Term::Literal(Literal::Plain("old".into())),
            old_source.clone(),
        );
        let change = describe(&Candidate::ChangeType(TypeChange {
            type_id,
            add: vec![new.clone()],
            retract: vec![old.key()],
            basis: old_source,
        }));
        assert!(change.contains(&format!("追加<ul><li>{}", fact(&new))));
        assert!(change.contains(&format!("取り消し<ul><li>{}", fact(&old))));
        assert!(change.contains("&lt;new&gt;"));
        assert_eq!(change.matches(&record_link).count(), 3);
        assert!(change.contains(" · L1</a>"));
        assert!(change.contains(" · L2</a>"));

        let id = IndividualId::new(Namespace::new("fixture")?, "part")?;
        let split = describe(&Candidate::Split(SplitSpec {
            individual: id.clone(),
            parts: vec![SplitPart {
                id: id.clone(),
                facts: vec![new.key()],
            }],
            basis: Basis::statement("fixture")?,
        }));
        assert!(split.contains(&format!("<li>{}<ul><li>{}", individual(&id), fact(&new))));

        let part = Iri::new("urn:fixture:type-part")?;
        let split_type = describe(&Candidate::SplitType(TypeSplitSpec {
            ty,
            parts: vec![TypeSplitPart {
                id: part.clone(),
                facts: vec![old.key()],
            }],
            basis: Basis::statement("fixture")?,
        }));
        assert!(split_type.contains(&format!("<li>{}<ul><li>{}", part.as_str(), fact(&old))));
        Ok(())
    }

    #[test]
    fn resolution_timestamp_uses_utc_minutes() {
        assert_eq!(resolved_at(951_827_696), "2000-02-29 12:34");
        assert!(resolved_at(u64::MAX).contains("表示範囲外"));
    }
}
