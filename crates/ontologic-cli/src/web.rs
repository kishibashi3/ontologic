use std::io;
use std::net::Ipv4Addr;

use axum::{Router, http::header, response::Html, routing::get};
use tokio::net::TcpListener;

const DASHBOARD: &str = include_str!("../web/index.html");
const SCRIPT: &str = include_str!(concat!(env!("OUT_DIR"), "/dashboard.js"));

pub(crate) fn serve(open_browser: bool) -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?
        .block_on(async {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
            let url = format!("http://{}/", listener.local_addr()?);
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
                );
            axum::serve(listener, app).await
        })
}
