//! #120 `Store::open` の開き直しの時間を回ごとに記録する。
//! `cargo run --release -p ontologic-core --features persistent --example measure_open -- <dir> <確定件数> [開き直しの回数] [drop 後の待ち秒]`。
//! 各回の開始時刻・所要・loadavg を stderr に出す。

#![allow(
    clippy::expect_used,
    reason = "実測用の example。失敗はそのまま測定の失敗"
)]

use std::time::{Duration, Instant};

use ontologic_core::Store;
use ontologic_core::backend::NewRecord;
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace, Term,
};

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or_else(|_| "?".into(), |x| x.trim().to_string())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(a.get(1).expect("dir"))
        .join(format!("open-{}", std::process::id()));
    let total: usize = a.get(2).expect("total").parse().expect("total");
    let reopens: usize = a.get(3).map_or(6, |x| x.parse().expect("reopens"));
    let wait: u64 = a.get(4).map_or(0, |x| x.parse().expect("wait"));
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
        let t = Instant::now();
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
        eprintln!(
            "load {total}: {:.1}s loadavg {}",
            t.elapsed().as_secs_f64(),
            loadavg()
        );
        drop(s);
    });
    for n in 1..=reopens {
        std::thread::sleep(Duration::from_secs(wait));
        let t = Instant::now();
        let s = Store::open(&dir).expect("reopen");
        eprintln!(
            "reopen #{n}: {:.1} ms loadavg {}",
            t.elapsed().as_secs_f64() * 1000.0,
            loadavg()
        );
        drop(s);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
