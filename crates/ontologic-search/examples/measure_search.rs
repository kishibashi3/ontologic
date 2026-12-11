//! #105 (c): `docs/library-api.md` §9.3 (2)(3) の実測。
//! `cargo run --release -p ontologic-search --features persistent --example measure_search [persist_dir]`。出力は Markdown の表。
//!
//! (2) 検索の結果の出典から `facts_by_source` を引く時間（確定層 10 万件、永続）。検索・引く・合計。
//! (3) 索引の作り直し（`rebuild`）が別スレッドで走っている間と、走っていないときの、1,000 事実の `confirm` の時間（永続）。

#![allow(
    clippy::expect_used,
    reason = "実測用の example。失敗はそのまま測定の失敗"
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use ontologic_core::backend::NewRecord;
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace, RecordId,
    Term,
};
use ontologic_core::{OxigraphBackend, Store};
use ontologic_search::SearchIndex;

const RUNS: usize = 5;
type S = Store<OxigraphBackend>;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn mm(v: &[f64]) -> String {
    let mn = v.iter().copied().fold(f64::MAX, f64::min);
    let mx = v.iter().copied().fold(0.0, f64::max);
    format!("{:.1} [{mn:.1}–{mx:.1}]", median(v.to_vec()))
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or_else(|_| "?".into(), |x| x.trim().to_string())
}

async fn setup(s: &S, records: usize) -> Vec<RecordId> {
    let mut out = vec![];
    for i in 0..records {
        // 本文は約 1 KB。語 `rec{i}x` はその記録だけに現れる。
        let body = format!(
            "rec{i}x {}",
            "吾輩は猫である。名前はまだ無い。 lorem ipsum ".repeat(20)
        );
        let id = s
            .register_record(NewRecord {
                body: body.into_bytes(),
                origin: format!("bench/{i}"),
                content_hash: format!("h{i}"),
            })
            .await
            .expect("record");
        out.push(id);
    }
    out
}

async fn facts(s: &S, recs: &[RecordId], from: usize, n: usize, tag: &str) -> Vec<Candidate> {
    let ns = Namespace::new("bench").expect("ns");
    let mut v = Vec::with_capacity(n);
    for i in from..from + n {
        let subj = IndividualId::new(ns.clone(), format!("{tag}{i}")).expect("id");
        let src = s
            .source(
                &recs[i % recs.len()],
                Location::new(format!("l{}", i / recs.len())).expect("loc"),
            )
            .await
            .expect("src");
        v.push(Candidate::AddFact(Fact::new(
            subj.iri(),
            Iri::new("urn:bench:p").expect("iri"),
            Term::Literal(Literal::Plain(format!("v{i}"))),
            src,
        )));
    }
    v
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "/tmp".into()));
    let pid = std::process::id();
    let alice = Actor::agent("alice").expect("a");
    let bob = Approver::human(Actor::human("bob").expect("b")).expect("h");

    // ---- (2) 検索 → facts_by_source（確定層 10 万件） ----
    println!(
        "## §9.3 (2) 検索の結果から `facts_by_source`（ms、確定層 100,000 件・記録 1,000 件、永続、{RUNS} 記録の中央値 [最小–最大]）\n"
    );
    let path = dir.join(format!("ms-q-{pid}"));
    let _ = std::fs::remove_dir_all(&path);
    block_on(async {
        let s = Store::open(&path).expect("open");
        let recs = setup(&s, 1000).await;
        for chunk in 0..100 {
            let c = facts(&s, &recs, chunk * 1000, 1000, "i").await;
            let id = s.propose(&alice, c).await.expect("p");
            s.confirm(id, &bob).await.expect("c");
        }
        let idx = SearchIndex::in_ram().expect("idx");
        let t = Instant::now();
        let n = idx.rebuild(&s).await.expect("rebuild");
        eprintln!(
            "rebuild {n} 記録: {:.1} ms, loadavg {}",
            t.elapsed().as_secs_f64() * 1000.0,
            loadavg()
        );
        let (mut a, mut b, mut c) = (vec![], vec![], vec![]);
        for k in 0..RUNS {
            let q = format!("rec{}x", 100 + k * 150);
            let t0 = Instant::now();
            let hits = idx.search(&q, 10).expect("search");
            let t1 = Instant::now();
            assert_eq!(hits.len(), 1, "検索語 {q} のヒットが 1 件でない");
            let rec = RecordId::new(hits[0].clone()).expect("id");
            let facts = s.facts_by_source(&rec, None, None).await.expect("q");
            let t2 = Instant::now();
            a.push((t1 - t0).as_secs_f64() * 1000.0);
            b.push((t2 - t1).as_secs_f64() * 1000.0);
            c.push((t2 - t0).as_secs_f64() * 1000.0);
            eprintln!("hits {} → facts {}", hits.len(), facts.len());
        }
        println!("| 検索 | `facts_by_source`（1 記録全体） | 合計 |\n|---|---|---|");
        println!("| {} | {} | {} |", mm(&a), mm(&b), mm(&c));
        eprintln!("loadavg (2): {}", loadavg());
    });
    let _ = std::fs::remove_dir_all(&path);

    // ---- (3) 索引の作り直しの最中の confirm ----
    println!("\n## §9.3 (3) 1,000 事実の `confirm`（ms、永続、{RUNS} 回、中央値 [最小–最大]）\n");
    let path = dir.join(format!("ms-c-{pid}"));
    let _ = std::fs::remove_dir_all(&path);
    {
        let s = Store::open(&path).expect("open");
        let recs = block_on(setup(&s, 10_000));
        let confirm_once = |tag: String| {
            block_on(async {
                let c = facts(&s, &recs, 0, 1000, &tag).await;
                let id = s.propose(&alice, c).await.expect("p");
                let t = Instant::now();
                s.confirm(id, &bob).await.expect("c");
                t.elapsed().as_secs_f64() * 1000.0
            })
        };
        let alone: Vec<f64> = (0..RUNS).map(|k| confirm_once(format!("a{k}-"))).collect();
        eprintln!("loadavg (3 単独): {}", loadavg());
        let stop = AtomicBool::new(false);
        let idx = SearchIndex::in_ram().expect("idx");
        let (with_index, rebuilds, rebuild_ms) = std::thread::scope(|sc| {
            let h = sc.spawn(|| {
                let (mut n, mut total) = (0usize, 0.0);
                while !stop.load(Ordering::SeqCst) {
                    let t = Instant::now();
                    block_on(idx.rebuild(&s)).expect("rebuild");
                    total += t.elapsed().as_secs_f64() * 1000.0;
                    n += 1;
                }
                (n, total)
            });
            // 作り直しが走り始めてから測る
            std::thread::sleep(std::time::Duration::from_millis(200));
            let v: Vec<f64> = (0..RUNS).map(|k| confirm_once(format!("b{k}-"))).collect();
            stop.store(true, Ordering::SeqCst);
            let (n, total) = h.join().expect("thread");
            (v, n, total)
        });
        eprintln!("loadavg (3 並行): {}", loadavg());
        println!("| 条件 | `confirm` |\n|---|---|");
        println!("| 索引の作り直しなし | {} |", mm(&alone));
        println!(
            "| 別スレッドで作り直し中（10,000 記録を {rebuilds} 回、1 回 平均 {:.0} ms） | {} |",
            rebuild_ms / rebuilds.max(1) as f64,
            mm(&with_index)
        );
    }
    let _ = std::fs::remove_dir_all(&path);
}
