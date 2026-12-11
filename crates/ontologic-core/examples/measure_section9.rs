//! `docs/library-api.md` §9.1〜9.3 の実測（#8）。`cargo run --release -p ontologic-core --features persistent --example measure_section9`。
//! 使い方: `measure_section9 [persist_dir]`。環境変数 SKIP_9_2 を付けると §9.2 を飛ばす。出力は Markdown の表。

#![allow(
    clippy::expect_used,
    reason = "実測用の example。失敗はそのまま測定の失敗"
)]

use std::time::Instant;

use ontologic_core::backend::NewRecord;
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace, RecordId,
    Term,
};
use ontologic_core::{OxigraphBackend, Store};

const RUNS: usize = 5;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

type S = Store<OxigraphBackend>;

async fn setup(s: &S, records: usize) -> Vec<RecordId> {
    let mut out = vec![];
    for i in 0..records {
        let id = s
            .register_record(NewRecord {
                body: format!("原文 {i}").into_bytes(),
                origin: format!("bench/{i}"),
                content_hash: format!("h{i}"),
            })
            .await
            .expect("record");
        out.push(id);
    }
    out
}

async fn facts(s: &S, recs: &[RecordId], from: usize, n: usize) -> Vec<Candidate> {
    let ns = Namespace::new("bench").expect("ns");
    let mut v = Vec::with_capacity(n);
    for i in from..from + n {
        let subj = IndividualId::new(ns.clone(), format!("i{i}")).expect("id");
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

fn confirm_time(mk: &dyn Fn() -> S, n: usize) -> Vec<f64> {
    (0..RUNS)
        .map(|_| {
            block_on(async {
                let s = mk();
                let recs = setup(&s, 10).await;
                let alice = Actor::agent("alice").expect("a");
                let bob = Approver::human(Actor::human("bob").expect("b")).expect("h");
                let c = facts(&s, &recs, 0, n).await;
                let id = s.propose(&alice, c).await.expect("propose");
                let t = Instant::now();
                s.confirm(id, &bob).await.expect("confirm");
                t.elapsed().as_secs_f64() * 1000.0
            })
        })
        .collect()
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or_else(|_| "?".into(), |x| x.trim().to_string())
}

fn main() {
    let dir = std::env::args().nth(1);
    let tmp = |tag: &str| {
        let d = std::path::PathBuf::from(dir.clone().unwrap_or_else(|| "/tmp".into()))
            .join(format!("o9-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    };
    println!("## §9.2 confirm（ms、{RUNS} 回、中央値 [最小–最大]）\n");
    println!("| 件数 | メモリ内 | 永続 |\n|---|---|---|");
    // SKIP_9_2=1 で §9.2 を飛ばし §9.3 だけ測る（測る中身は変えない）。
    let skip_92 = std::env::var_os("SKIP_9_2").is_some();
    let sizes: &[usize] = if skip_92 { &[] } else { &[10, 1000, 10000] };
    for &n in sizes {
        let m = confirm_time(&|| Store::in_memory().expect("mem"), n);
        let k = std::sync::atomic::AtomicUsize::new(0);
        let p = confirm_time(
            &|| {
                let i = k.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Store::open(tmp(&format!("c{n}-{i}"))).expect("open")
            },
            n,
        );
        let f = |v: &Vec<f64>| {
            let mn = v.iter().cloned().fold(f64::MAX, f64::min);
            let mx = v.iter().cloned().fold(0.0, f64::max);
            format!("{:.1} [{mn:.1}–{mx:.1}]", median(v.clone()))
        };
        println!("| {n} | {} | {} |", f(&m), f(&p));
    }

    println!(
        "\n## §9.3 facts_by_source（ms、確定層の件数別、永続、{RUNS} 記録の中央値 [最小–最大]）\n"
    );
    println!("| 確定件数 | 1 記録・1 位置 | 1 記録全体 |\n|---|---|---|");
    // TOTALS=1000000 のようにカンマ区切りで確定件数を指定できる（既定は 10,000 と 100,000）。
    let totals: Vec<usize> = std::env::var("TOTALS").map_or_else(
        |_| vec![10_000, 100_000],
        |v| {
            v.split(',')
                .map(|x| {
                    x.trim()
                        .parse()
                        .expect("TOTALS は数のカンマ区切り（桁区切りの , は使えない）")
                })
                .collect()
        },
    );
    for total in totals {
        block_on(async {
            let path = tmp(&format!("q{total}"));
            let s = Store::open(&path).expect("open");
            let recs = setup(&s, 1000).await;
            let alice = Actor::agent("alice").expect("a");
            let bob = Approver::human(Actor::human("bob").expect("b")).expect("h");
            let t = Instant::now();
            for chunk in 0..total / 1_000 {
                let c = facts(&s, &recs, chunk * 1_000, 1_000).await;
                let id = s.propose(&alice, c).await.expect("p");
                s.confirm(id, &bob).await.expect("c");
            }
            eprintln!("load {total}: {:.1}s", t.elapsed().as_secs_f64());
            let mut a = vec![];
            let mut b = vec![];
            for rec in recs.iter().take(RUNS) {
                let t = Instant::now();
                let x = s
                    .facts_by_source(rec, Some(&Location::new("l5").expect("l")), None)
                    .await
                    .expect("q");
                a.push(t.elapsed().as_secs_f64() * 1000.0);
                let t = Instant::now();
                let y = s.facts_by_source(rec, None, None).await.expect("q");
                b.push(t.elapsed().as_secs_f64() * 1000.0);
                eprintln!("hits {} / {}", x.len(), y.len());
            }
            let mm = |v: &Vec<f64>| {
                let mn = v.iter().cloned().fold(f64::MAX, f64::min);
                let mx = v.iter().cloned().fold(0.0, f64::max);
                format!("{:.1} [{mn:.1}–{mx:.1}]", median(v.clone()))
            };
            println!("| {total} | {} | {} |", mm(&a), mm(&b));
            eprintln!("loadavg {total}: {}", loadavg());
            drop(s);
            // §9.1 (3) 再起動後の読み取り: 開き直しの時間と全件の読み取りの時間（版の読み取りの時間は測っていない）。
            // 開き直しの open を 3 回測る（open → version → drop）。最後の 1 回だけ facts 全件も測る。
            let mut opens = vec![];
            for _ in 0..3 {
                let t = Instant::now();
                let s = Store::open(&path).expect("reopen");
                opens.push(t.elapsed().as_secs_f64() * 1000.0);
                let ver = s.version().await.expect("version");
                eprintln!("reopen {total}: version {ver:?}, loadavg {}", loadavg());
                drop(s);
            }
            println!("open {total}: {} ms（3 回）", mm(&opens));
            let s = Store::open(&path).expect("reopen");
            let t = Instant::now();
            let all = s
                .facts(&ontologic_core::backend::FactQuery::default(), None)
                .await
                .expect("facts");
            eprintln!(
                "facts(全件) {total}: {} 件 {:.1} ms（1 回）, loadavg {}",
                all.len(),
                t.elapsed().as_secs_f64() * 1000.0,
                loadavg()
            );
            drop(s);
            let _ = std::fs::remove_dir_all(path);
        });
    }
}
