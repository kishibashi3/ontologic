use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;

use axum::{
    Router,
    extract::{Path, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use ontologic_core::{Error, Store, model::RecordId};

use tokio::net::TcpListener;

use crate::dashboard;

const DASHBOARD: &str = include_str!("../web/index.html");
const SCRIPT: &str = include_str!(concat!(env!("OUT_DIR"), "/dashboard.js"));

pub(crate) fn serve(open_browser: bool) -> io::Result<()> {
    let store_path = std::env::current_dir()?.join(".ontologic/vocabulary");
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?
        .block_on(async {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
            let authority = listener.local_addr()?.to_string();
            let url = format!("http://{authority}/");
            println!("{url}");
            if open_browser {
                tokio::task::spawn_blocking(move || {
                    if let Err(error) = open::that_detached(&url) {
                        eprintln!("ブラウザを開けませんでした。{url} を開いてください。({error})");
                    }
                });
            }

            let app = Router::new()
                .route("/", get(|| async { Html(DASHBOARD) }))
                .route(
                    "/dashboard.js",
                    get(|| async {
                        (
                            [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                            SCRIPT,
                        )
                    }),
                )
                .route("/api/dashboard", get(dashboard_data))
                .route("/records/{id}", get(record))
                .with_state(store_path)
                .layer(middleware::from_fn(move |request: Request, next: Next| {
                    let valid_host = request
                        .headers()
                        .get(header::HOST)
                        .is_some_and(|host| host == authority.as_str());
                    async move {
                        if valid_host {
                            next.run(request).await
                        } else {
                            StatusCode::FORBIDDEN.into_response()
                        }
                    }
                }));
            axum::serve(listener, app).await
        })
}

async fn dashboard_data(State(path): State<PathBuf>) -> Result<Response, StatusCode> {
    let data = if path.try_exists().map_err(read_error)? {
        let store = Store::open(path).map_err(read_error)?;
        dashboard::generate(&store).await.map_err(read_error)?
    } else {
        dashboard::empty()
    };
    let body = serde_json::to_vec(&data).map_err(read_error)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response())
}

async fn record(
    State(path): State<PathBuf>,
    Path(id): Path<String>,
) -> Result<Response, StatusCode> {
    let id = RecordId::new(id).map_err(|_| StatusCode::BAD_REQUEST)?;
    if !path.try_exists().map_err(read_error)? {
        return Err(StatusCode::NOT_FOUND);
    }
    let store = Store::open(path).map_err(read_error)?;
    let record = store.record(&id).await.map_err(|error| match error {
        Error::NotFound(_) => StatusCode::NOT_FOUND,
        error => read_error(error),
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_DISPOSITION, "attachment"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        record.body,
    )
        .into_response())
}

fn read_error(error: impl std::fmt::Display) -> StatusCode {
    eprintln!("案件のデータを読み出せませんでした。({error})");
    StatusCode::INTERNAL_SERVER_ERROR
}
