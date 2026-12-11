//! #142 `Store::open` の中の処理ごとの時間と、`Store` 経由の保存量。
//! `cargo run --release -p ontologic-core --features persistent --example measure_open_parts -- <dir> <確定件数> [開き直しの回数]`。
//! `Store` が書いたディレクトリを (a) `Store::open` と (b) oxigraph の `Store::open` で交互に開き、時間と quad 数を出す。各回は oxigraph 直接 → `Store::open` の順なので、`Store::open` の値は各回の 2 回目の open（直前に oxigraph 直接の open と drop を済ませた後）の値である。
//! `Store::open` は `OxigraphBackend::open` が `OxStore::open` を呼ぶだけで、SQLite も標準語彙の照合も open では行わない。

#![allow(clippy::expect_used, reason = "実測用の example")]

use std::time::Instant;

use ontologic_core::Store;
use ontologic_core::backend::NewRecord;
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace, Term,
};

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or_else(|_| "?".into(), |x| x.trim().to_string())
}

fn dir_bytes(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p).map_or(0, |d| {
        d.flatten()
            .map(|e| {
                let m = e.metadata().expect("meta");
                if m.is_dir() {
                    dir_bytes(&e.path())
                } else {
                    m.len()
                }
            })
            .sum()
    })
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(a.get(1).expect("dir"))
        .join(format!("parts-{}", std::process::id()));
    let total: usize = a.get(2).expect("total").parse().expect("total");
    let reopens: usize = a.get(3).map_or(3, |x| x.parse().expect("reopens"));
    let _ = std::fs::remove_dir_all(&dir);
    block_on(async {
        let s = Store::open(&dir).expect("open");
        let mut recs = vec![];
        for i in 0..1000 {
            recs.push(
                s.register_record(NewRecord {
                    body: format!("原文 {i}").into_bytes(),
                    origin: format!("bench/{i}"),
                    content_hash: format!("h{i}"),
                })
                .await
                .expect("rec"),
            );
        }
        let ns = Namespace::new("bench").expect("ns");
        let alice = Actor::agent("alice").expect("a");
        let bob = Approver::human(Actor::human("bob").expect("b")).expect("h");
        for chunk in 0..total / 1000 {
            let mut v = Vec::with_capacity(1000);
            for i in chunk * 1000..(chunk + 1) * 1000 {
                let src = s
                    .source(
                        &recs[i % 1000],
                        Location::new(format!("l{}", i / 1000)).expect("l"),
                    )
                    .await
                    .expect("src");
                v.push(Candidate::AddFact(Fact::new(
                    IndividualId::new(ns.clone(), format!("i{i}"))
                        .expect("id")
                        .iri(),
                    Iri::new("urn:bench:p").expect("iri"),
                    Term::Literal(Literal::Plain(format!("v{i}"))),
                    src,
                )));
            }
            let id = s.propose(&alice, v).await.expect("p");
            s.confirm(id, &bob).await.expect("c");
        }
        let t = Instant::now();
        drop(s);
        eprintln!(
            "Store drop(flush 込み) {:.1} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
    });
    eprintln!(
        "{total} 件、ディレクトリ {} MiB",
        dir_bytes(&dir) / (1 << 20)
    );
    for n in 1..=reopens {
        let t = Instant::now();
        let s = oxigraph::store::Store::open(&dir).expect("raw");
        let raw = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let q = s.len().expect("len");
        eprintln!(
            "#{n} oxigraph 直接 open {raw:.1} ms / len() {:.1} ms / quad {q} / loadavg {}",
            t.elapsed().as_secs_f64() * 1000.0,
            loadavg()
        );
        drop(s);
        let t = Instant::now();
        let s = Store::open(&dir).expect("store");
        eprintln!(
            "#{n} Store::open {:.1} ms loadavg {}",
            t.elapsed().as_secs_f64() * 1000.0,
            loadavg()
        );
        drop(s);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
