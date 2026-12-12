use std::io;
use std::net::Ipv4Addr;
use std::path::PathBuf;

use axum::{
    Router,
    extract::{Path, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use ontologic_core::{Error, OxigraphBackend, Store, backend::ConflictStatus, model::RecordId};

use tokio::net::TcpListener;

use crate::{dashboard, records};

mod resolution;
mod review;

const DASHBOARD: &str = include_str!("../web/index.html");
const SCRIPT: &str = include_str!(concat!(env!("OUT_DIR"), "/dashboard.js"));

pub(crate) fn serve(open_browser: bool) -> io::Result<()> {
    let store_path = std::env::current_dir()?.join(".ontologic/vocabulary");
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
        .route("/resolve", get(resolution_queue))
        .route("/api/dashboard", get(dashboard_data))
        .route("/records/{id}", get(record))
        .route("/api/record-search", post(record_search))
        .with_state(store_path);
    serve_local(app, open_browser)
}

pub(crate) fn serve_review(args: &[String]) -> io::Result<()> {
    let app = review::router(args)?;
    serve_local(app, false)
}

fn serve_local(app: Router, open_browser: bool) -> io::Result<()> {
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

            let app = app.layer(middleware::from_fn(move |request: Request, next: Next| {
                let valid_host = valid_host(request.headers(), &authority);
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

async fn resolution_queue(State(path): State<PathBuf>) -> Result<Response, Response> {
    let html = if path.try_exists().map_err(read_error_response)? {
        let store = Store::open(path).map_err(open_error)?;
        let open = store
            .conflicts(ConflictStatus::Open)
            .await
            .map_err(read_error_response)?;
        let resolved = store
            .conflicts(ConflictStatus::Resolved)
            .await
            .map_err(read_error_response)?;
        resolution::page(&open, &resolved)
    } else {
        resolution::page(&[], &[])
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Html(html)).into_response())
}

async fn dashboard_data(State(path): State<PathBuf>) -> Result<Response, Response> {
    let data = if path.try_exists().map_err(read_error_response)? {
        let store = Store::open(path).map_err(open_error)?;
        dashboard::generate(&store)
            .await
            .map_err(read_error_response)?
    } else {
        dashboard::empty()
    };
    json_response(&data)
}

async fn record_search(State(path): State<PathBuf>, query: String) -> Result<Response, Response> {
    if !path.try_exists().map_err(read_error_response)? {
        return json_response(&serde_json::json!({
            "stale": false, "indexed_origins": 0, "store_origins": 0, "hits": []
        }));
    }
    let index_path = path.with_file_name("records.sqlite3");
    let store = Store::open(path).map_err(open_error)?;
    let result = records::search(&index_path, &store, &query, false)
        .await
        .map_err(read_error_response)?;
    json_response(&serde_json::json!({
        "stale": result.stale,
        "indexed_origins": result.indexed_origins,
        "store_origins": result.store_origins,
        "hits": records::hits_json(result),
    }))
}

fn json_response(data: &serde_json::Value) -> Result<Response, Response> {
    let body = serde_json::to_vec(data).map_err(read_error_response)?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response())
}

async fn record(State(path): State<PathBuf>, Path(id): Path<String>) -> Result<Response, Response> {
    let id = RecordId::new(id).map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    if !path.try_exists().map_err(read_error_response)? {
        return Err(StatusCode::NOT_FOUND.into_response());
    }
    let store = Store::open(path).map_err(open_error)?;
    record_download(&store, &id).await
}

async fn record_download(
    store: &Store<OxigraphBackend>,
    id: &RecordId,
) -> Result<Response, Response> {
    let record = store.record(id).await.map_err(|error| match error {
        Error::NotFound(_) => StatusCode::NOT_FOUND.into_response(),
        error => read_error_response(error),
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

fn valid_host(headers: &HeaderMap, authority: &str) -> bool {
    let mut hosts = headers.get_all(header::HOST).iter();
    hosts.next().is_some_and(|host| host == authority) && hosts.next().is_none()
}

fn open_error(error: Error) -> Response {
    // Store exposes RocksDB's error as text. Match the lock diagnostics emitted
    // by the pinned RocksDB version, including fcntl contention on Linux.
    if let Error::Backend(message) = &error
        && (message.starts_with("IO error: lock hold by current process")
            || (message.starts_with("IO error: While lock file")
                && (message.ends_with("Resource temporarily unavailable")
                    || message.ends_with("Permission denied"))))
    {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CACHE_CONTROL, "no-store")],
            "別の処理が案件のストアを使用中です。処理が終わってから再読み込みしてください。",
        )
            .into_response();
    }
    read_error_response(error)
}

fn read_error_response(error: impl std::fmt::Display) -> Response {
    eprintln!("案件のデータを読み出せませんでした。({error})");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

fn source_link(source: &ontologic_core::model::Source) -> String {
    use std::fmt::Write as _;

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
    use axum::body::to_bytes;
    use ontologic_core::{
        Resolution,
        backend::{ConflictKind, ConflictTarget, NewConflict, NewRecord},
        model::{Actor, Approver, Basis, Iri, Location},
    };

    use super::*;

    struct TestStore(PathBuf);

    impl Drop for TestStore {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn host_must_match_listener_authority() {
        let authority = "127.0.0.1:12345";
        let mut headers = HeaderMap::new();
        assert!(!valid_host(&headers, authority));
        headers.insert(
            header::HOST,
            header::HeaderValue::from_static("example.invalid"),
        );
        assert!(!valid_host(&headers, authority));
        headers.insert(
            header::HOST,
            header::HeaderValue::from_static("127.0.0.1:12345"),
        );
        assert!(valid_host(&headers, authority));
        headers.append(
            header::HOST,
            header::HeaderValue::from_static("example.invalid"),
        );
        assert!(!valid_host(&headers, authority));
    }

    #[test]
    fn resolution_queue_reads_store_and_escapes_record_text()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = TestStore(
            std::env::temp_dir().join(format!("ontologic-web-resolution-{}", std::process::id())),
        );
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::open(&path.0)?;
                let record = store
                    .register_record(NewRecord {
                        body: b"conflict fixture".to_vec(),
                        origin: "fixture.txt".into(),
                        content_hash: "resolution-fixture".into(),
                    })
                    .await?;
                let source = store.source(&record, Location::new("line:1")?).await?;
                let target = ConflictTarget::Fact(Iri::new("urn:fixture:value")?);
                let open = NewConflict {
                    target,
                    kind: ConflictKind::SourceContradiction,
                    candidates: vec![],
                    basis: vec![Basis::Source(source)],
                };
                store.open_conflict(open.clone()).await?;
                let resolved = store
                    .open_conflict(NewConflict {
                        kind: ConflictKind::TypeMismatch,
                        ..open
                    })
                    .await?;
                let actor = Approver::human(Actor::human("fixture.reviewer")?)?;
                store
                    .resolve_conflict(
                        resolved,
                        &actor,
                        Resolution {
                            basis: Basis::statement("<fixture> & 根拠")?,
                        },
                    )
                    .await?;
                drop(store);

                let response = resolution_queue(State(path.0.clone()))
                    .await
                    .unwrap_or_else(|response| response);
                assert_eq!(response.status(), StatusCode::OK);
                assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
                let html =
                    String::from_utf8(to_bytes(response.into_body(), 16_384).await?.to_vec())?;
                assert!(html.contains("未解決（1）"));
                assert!(html.contains("解決済み（1）"));
                assert!(html.contains(&format!("/records/{}", record.as_str())));
                assert!(html.contains("line:1"));
                assert!(html.contains("fixture.reviewer"));
                assert!(html.contains("&lt;fixture&gt; &amp; 根拠"));
                assert!(!html.contains("<fixture>"));
                Ok(())
            })
    }

    #[test]
    fn record_download_and_locked_store() -> Result<(), Box<dyn std::error::Error>> {
        let path = TestStore(
            std::env::temp_dir().join(format!("ontologic-web-record-{}", std::process::id())),
        );
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::open(&path.0)?;
                let body = b"Original bytes\x00\xff";
                let id = store
                    .register_record(NewRecord {
                        body: body.to_vec(),
                        origin: "record.txt".into(),
                        content_hash: "record-test".into(),
                    })
                    .await?;
                let busy = record(State(path.0.clone()), Path(id.as_str().into()))
                    .await
                    .unwrap_or_else(|response| response);
                assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
                assert!(
                    std::str::from_utf8(&to_bytes(busy.into_body(), 1024).await?)?
                        .contains("使用中")
                );
                let busy = dashboard_data(State(path.0.clone()))
                    .await
                    .unwrap_or_else(|response| response);
                assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
                drop(store);

                let download = record(State(path.0.clone()), Path(id.as_str().into()))
                    .await
                    .unwrap_or_else(|response| response);
                assert_eq!(download.status(), StatusCode::OK);
                assert_eq!(
                    download.headers()[header::CONTENT_TYPE],
                    "application/octet-stream"
                );
                assert_eq!(
                    download.headers()[header::CONTENT_DISPOSITION],
                    "attachment"
                );
                assert_eq!(download.headers()[header::CACHE_CONTROL], "no-store");
                assert_eq!(to_bytes(download.into_body(), 1024).await?.as_ref(), body);

                let missing = record(State(path.0.clone()), Path("missing".into()))
                    .await
                    .unwrap_or_else(|response| response);
                assert_eq!(missing.status(), StatusCode::NOT_FOUND);
                let invalid = record(State(path.0.clone()), Path(String::new()))
                    .await
                    .unwrap_or_else(|response| response);
                assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
                Ok(())
            })
    }

    #[test]
    fn record_search_reports_stale_empty_hits_until_rebuild()
    -> Result<(), Box<dyn std::error::Error>> {
        use ontologic_core::{record_readers::RecordReaders, records::RecordIndex};

        let state = TestStore(
            std::env::temp_dir().join(format!("ontologic-web-search-{}", std::process::id())),
        );
        std::fs::create_dir(&state.0)?;
        let path = state.0.join("vocabulary");
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(async {
                let store = Store::open(&path)?;
                store
                    .register_record(NewRecord {
                        body: b"Example record".to_vec(),
                        origin: "example.txt".into(),
                        content_hash: "web-search".into(),
                    })
                    .await?;
                drop(store);

                let search = || async {
                    let response = record_search(State(path.clone()), "Example".into())
                        .await
                        .unwrap_or_else(|response| response);
                    assert_eq!(response.status(), StatusCode::OK);
                    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
                    let body = to_bytes(response.into_body(), 4096).await?;
                    Ok::<serde_json::Value, Box<dyn std::error::Error>>(serde_json::from_slice(
                        &body,
                    )?)
                };
                let stale = search().await?;
                assert_eq!(stale["stale"], true);
                assert_eq!(stale["indexed_origins"], 0);
                assert_eq!(stale["store_origins"], 1);
                assert_eq!(stale["hits"], serde_json::json!([]));
                assert!(!state.0.join("records.sqlite3").exists());

                let store = Store::open(&path)?;
                RecordIndex::open(state.0.join("records.sqlite3"))?
                    .rebuild(&store, &RecordReaders::default())
                    .await
                    .map_err(|error| -> Box<dyn std::error::Error> { error })?;
                drop(store);
                let fresh = search().await?;
                assert_eq!(fresh["stale"], false);
                assert_eq!(fresh["hits"][0]["text"], "Example record");
                Ok(())
            })
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn store_locked_by_another_process() -> Result<(), Box<dyn std::error::Error>> {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::process::{Command, Stdio};

        const CHILD_STORE: &str = "ONTOLOGIC_TEST_CHILD_STORE";
        const READY: &str = "store locked";

        if let Some(path) = std::env::var_os(CHILD_STORE) {
            let _store = Store::open(PathBuf::from(path))?;
            println!("{READY}");
            io::stdout().flush()?;
            io::stdin().read_to_end(&mut Vec::new())?;
            return Ok(());
        }

        let path = TestStore(
            std::env::temp_dir().join(format!("ontologic-web-child-lock-{}", std::process::id())),
        );
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "web::tests::store_locked_by_another_process",
                "--nocapture",
            ])
            .env(CHILD_STORE, &path.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing child stdout"))?;
        let mut stdout = BufReader::new(stdout);
        let result = (|| -> Result<_, Box<dyn std::error::Error>> {
            for line in stdout.by_ref().lines() {
                if line?.ends_with(READY) {
                    return Ok(tokio::runtime::Builder::new_current_thread()
                        .build()?
                        .block_on(dashboard_data(State(path.0.clone())))
                        .unwrap_or_else(|response| response));
                }
            }
            Err(io::Error::other("child exited before locking the store").into())
        })();
        drop(stdin);
        assert!(child.wait()?.success());
        // RocksDB 11.0.4 (oxrocksdb-sys 0.5.13) reports Linux cross-process
        // contention as "IO error: While lock file ... Resource temporarily unavailable".
        let response = result?;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        Ok(())
    }
}
