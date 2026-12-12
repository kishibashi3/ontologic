use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    fs::File,
    io,
    path::PathBuf,
    sync::Arc,
};

use axum::{
    Router,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use ontologic_core::{
    OxigraphBackend, Store,
    backend::FactQuery,
    model::{Fact, Iri, Literal, RecordId, Term},
};

use super::{escape, open_error, read_error_response, source_link};

const PAGE: &str = include_str!("../../web/review.html");

#[derive(Clone, Copy)]
enum Audience {
    Customer,
    Staff,
    Manager,
}

impl Audience {
    fn label(self) -> &'static str {
        match self {
            Self::Customer => "顧客",
            Self::Staff => "社内担当者",
            Self::Manager => "上司",
        }
    }

    fn shows_sources(self) -> bool {
        !matches!(self, Self::Customer)
    }
}

struct Review {
    audience: Audience,
    fields: BTreeMap<Iri, Vec<Iri>>,
    allowed_records: BTreeSet<RecordId>,
    path: PathBuf,
}

impl Review {
    fn allows_record(&self, id: &RecordId) -> bool {
        self.audience.shows_sources() && self.allowed_records.contains(id)
    }
}

pub(super) fn router(args: &[String]) -> io::Result<Router> {
    let [audience, definition] = args else {
        return Err(usage());
    };
    let audience = match audience.as_str() {
        "customer" => Audience::Customer,
        "staff" => Audience::Staff,
        "manager" => Audience::Manager,
        _ => return Err(usage()),
    };
    let mut definition =
        serde_json::from_reader::<_, BTreeMap<String, Vec<String>>>(File::open(definition)?)
            .map_err(io::Error::other)?;
    let allowed_records = definition
        .remove("$allowedRecords")
        .unwrap_or_default()
        .into_iter()
        .map(RecordId::new)
        .collect::<Result<_, _>>()
        .map_err(io::Error::other)?;
    let fields = definition
        .into_iter()
        .map(|(subject, predicates)| {
            let subject = Iri::new(subject)?;
            let mut predicates = predicates
                .into_iter()
                .map(Iri::new)
                .collect::<Result<Vec<_>, _>>()?;
            predicates.sort_unstable();
            predicates.dedup();
            Ok((subject, predicates))
        })
        .collect::<Result<_, ontologic_core::Error>>()
        .map_err(io::Error::other)?;
    let review = Arc::new(Review {
        audience,
        fields,
        allowed_records,
        path: std::env::current_dir()?.join(".ontologic/vocabulary"),
    });

    let app = Router::new().route("/", get(page));
    let app = if audience.shows_sources() {
        app.route("/records/{id}", get(record))
    } else {
        app
    };
    Ok(app.with_state(review))
}

fn usage() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "ontologic review <customer|staff|manager> <definition.json>",
    )
}

async fn confirmed_facts(
    store: &Store<OxigraphBackend>,
    review: &Review,
) -> Result<Vec<Fact>, Response> {
    let version = store.version().await.map_err(read_error_response)?;
    let mut facts = Vec::new();
    for (subject, predicates) in &review.fields {
        for predicate in predicates {
            let query = FactQuery {
                subject: Some(subject.clone()),
                predicate: Some(predicate.clone()),
            };
            let rows = store
                .facts(&query, Some(version))
                .await
                .map_err(read_error_response)?;
            facts.extend(rows.into_iter().map(|row| row.fact));
        }
    }
    Ok(facts)
}

async fn page(State(review): State<Arc<Review>>) -> Result<Response, Response> {
    let mut content = format!("<p>閲覧対象は{}です。</p>", review.audience.label());
    let facts = if review.path.try_exists().map_err(read_error_response)? {
        let store = Store::open(&review.path).map_err(open_error)?;
        confirmed_facts(&store, &review).await?
    } else {
        Vec::new()
    };
    if facts.is_empty() {
        content.push_str("<p>この断面に表示できる確定済みの事実はありません。</p>");
    } else {
        content.push_str("<table><thead><tr><th scope=\"col\">対象</th><th scope=\"col\">項目</th><th scope=\"col\">値</th>");
        if review.audience.shows_sources() {
            content.push_str("<th scope=\"col\">出典</th>");
        }
        content.push_str("</tr></thead><tbody>");
        for fact in facts {
            let value = match fact.object() {
                Term::Iri(iri) => iri.as_str(),
                Term::Literal(
                    Literal::Plain(value)
                    | Literal::Lang { value, .. }
                    | Literal::Typed { value, .. },
                ) => value,
                Term::NoRecord => "記録なし",
            };
            let _ = write!(
                content,
                "<tr><td>{}</td><td>{}</td><td>{}</td>",
                escape(fact.subject().as_str()),
                escape(fact.predicate().as_str()),
                escape(value)
            );
            if review.audience.shows_sources() {
                content.push_str("<td>");
                if review.allows_record(fact.source().record()) {
                    content.push_str(&source_link(fact.source()));
                }
                content.push_str("</td>");
            }
            content.push_str("</tr>");
        }
        content.push_str("</tbody></table>");
    }
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Html(PAGE.replace("<!-- facts -->", &content)),
    )
        .into_response())
}

async fn record(
    State(review): State<Arc<Review>>,
    Path(id): Path<String>,
) -> Result<Response, Response> {
    let id = RecordId::new(id).map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    if !review.allows_record(&id) || !review.path.try_exists().map_err(read_error_response)? {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    let store = Store::open(&review.path).map_err(open_error)?;
    if !confirmed_facts(&store, &review)
        .await?
        .iter()
        .any(|fact| fact.source().record() == &id)
    {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    super::record_download(&store, &id).await
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use ontologic_core::{
        backend::NewRecord,
        model::{Actor, Approver, Candidate, Location},
    };

    use super::*;

    #[test]
    fn visible_fact_does_not_authorize_its_original() -> Result<(), Box<dyn std::error::Error>> {
        let path =
            std::env::temp_dir().join(format!("ontologic-review-record-{}", std::process::id()));
        let result = tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::open(&path)?;
                let body = b"Visible summary\nRestricted original text";
                let id = store
                    .register_record(NewRecord {
                        body: body.to_vec(),
                        origin: "fixture.txt".into(),
                        content_hash: "review-record-fixture".into(),
                    })
                    .await?;
                let subject = Iri::new("urn:fixture:delivery")?;
                let predicate = Iri::new("urn:fixture:summary")?;
                let source = store.source(&id, Location::new("line:1")?).await?;
                let proposal = store
                    .propose(
                        &Actor::agent("fixture-extractor")?,
                        vec![Candidate::AddFact(Fact::new(
                            subject.clone(),
                            predicate.clone(),
                            Term::Literal(Literal::Plain("Visible summary".into())),
                            source,
                        ))],
                    )
                    .await?;
                store
                    .confirm(
                        proposal,
                        &Approver::human(Actor::human("fixture-reviewer")?)?,
                    )
                    .await?;
                drop(store);

                for (audience, listed, permitted) in [
                    (Audience::Staff, false, false),
                    (Audience::Manager, true, true),
                    (Audience::Customer, true, false),
                ] {
                    let review = Arc::new(Review {
                        audience,
                        fields: BTreeMap::from([(subject.clone(), vec![predicate.clone()])]),
                        allowed_records: if listed {
                            BTreeSet::from([id.clone()])
                        } else {
                            BTreeSet::new()
                        },
                        path: path.clone(),
                    });
                    let response = page(State(review.clone())).await.unwrap_or_else(|r| r);
                    assert_eq!(response.status(), StatusCode::OK);
                    let html =
                        String::from_utf8(to_bytes(response.into_body(), 16_384).await?.to_vec())?;
                    assert!(html.contains("Visible summary"));
                    assert!(!html.contains("Restricted original text"));
                    assert_eq!(html.contains("href=\"/records/"), permitted);

                    let response = record(State(review), Path(id.as_str().into()))
                        .await
                        .unwrap_or_else(|r| r);
                    if permitted {
                        assert_eq!(response.status(), StatusCode::OK);
                        assert_eq!(to_bytes(response.into_body(), 1024).await?.as_ref(), body);
                    } else {
                        assert_eq!(response.status(), StatusCode::NOT_FOUND);
                    }
                }
                Ok(())
            });
        let _ = std::fs::remove_dir_all(path);
        result
    }
}
