use std::{collections::BTreeMap, fmt::Write as _, fs::File, io, path::PathBuf, sync::Arc};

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
    path: PathBuf,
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
    let fields =
        serde_json::from_reader::<_, BTreeMap<String, Vec<String>>>(File::open(definition)?)
            .map_err(io::Error::other)?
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
                let _ = write!(content, "<td>{}</td>", source_link(fact.source()));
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
    if !review.path.try_exists().map_err(read_error_response)? {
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
