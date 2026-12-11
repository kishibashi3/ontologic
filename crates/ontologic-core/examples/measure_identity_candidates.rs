//! 名寄せの候補生成の規模の実測（#12 段 4、段 1 の分）。
//! `cargo run --release -p ontologic-core --example measure_identity_candidates`。メモリ内のストアで測る。
//! 環境変数 SIZES=1000,10000 で個体数、CASES=A,C で場合（A・B・C の大文字。空の要素は無視、知らない名前は panic）を指定できる（既定は SIZES が 1,000・10,000・100,000、CASES は全部）。出力は Markdown の表。

#![allow(
    clippy::expect_used,
    reason = "実測用の example。失敗はそのまま測定の失敗"
)]

use std::time::Instant;

use ontologic_core::backend::NewRecord;
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace, Term,
};
use ontologic_core::{NameOptions, OxigraphBackend, Store};

type S = Store<OxigraphBackend>;

/// 個体 `n` 体に名前を付けて確定した層を作る。`name(i)` が i 番目の個体の名前。
fn build(n: usize, name: &dyn Fn(usize) -> String) -> S {
    block_on(async {
        let s = Store::in_memory().expect("mem");
        let rec = s
            .register_record(NewRecord {
                body: b"x".to_vec(),
                origin: "bench/r".into(),
                content_hash: "h".into(),
            })
            .await
            .expect("record");
        let alice = Actor::agent("alice").expect("a");
        let bob = Approver::human(Actor::human("bob").expect("b")).expect("h");
        let ns = Namespace::new("bench").expect("ns");
        let label = Iri::new("http://www.w3.org/2000/01/rdf-schema#label").expect("iri");
        let mut cands = Vec::with_capacity(n);
        for i in 0..n {
            let who = IndividualId::new(ns.clone(), format!("i{i}")).expect("id");
            let src = s
                .source(&rec, Location::new(format!("l{i}")).expect("loc"))
                .await
                .expect("src");
            cands.push(Candidate::AddFact(Fact::new(
                who.iri(),
                label.clone(),
                Term::Literal(Literal::Plain(name(i))),
                src,
            )));
        }
        let id = s.propose(&alice, cands).await.expect("propose");
        s.confirm(id, &bob).await.expect("confirm");
        s
    })
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or_else(|_| "?".into(), |x| x.trim().to_string())
}

fn main() {
    let sizes: Vec<usize> = std::env::var("SIZES").map_or_else(
        |_| vec![1_000, 10_000, 100_000],
        |v| {
            v.split(',')
                .map(|x| x.trim().parse().expect("SIZES"))
                .collect()
        },
    );
    println!("## 名寄せの候補生成（ms、各 3 回の中央値 [最小–最大]、メモリ内）\n");
    println!(
        "| 場合 | 個体数 | 候補の組 | `identity_candidates` | うち `facts` を 1 回読む時間 | `identity_view` | 構築（確定）|\n|---|---|---|---|---|---|---|"
    );
    for &n in &sizes {
        // A: すべての名前がちょうど 2 体で共有される（n/2 組）
        // B: 1% の個体が汎用の名前「未定」を共有する（k 体なら k(k-1)/2 組）+ 残りは重ならない
        // C: 重なる名前が無い（0 組）
        type Namer = Box<dyn Fn(usize) -> String>;
        let cases: Vec<(&str, Namer)> = vec![
            ("A 2 体ずつ同名", Box::new(|i| format!("n{}", i / 2))),
            (
                "B 1% が「未定」",
                Box::new(move |i| {
                    if i % 100 == 0 {
                        "未定".to_owned()
                    } else {
                        format!("n{i}")
                    }
                }),
            ),
            ("C 重ならない", Box::new(|i| format!("n{i}"))),
        ];
        // CASES=A,C のように、場合の頭文字で絞れる（B は 100 万体だと 5,000 万組になり、メモリを多く使うので外せる）
        let only: Option<Vec<String>> = std::env::var("CASES").ok().map(|v| {
            let names: Vec<String> = v
                .split(',')
                .map(|c| c.trim().to_owned())
                .filter(|c| !c.is_empty())
                .collect();
            for n in &names {
                assert!(
                    ["A", "B", "C"].contains(&n.as_str()),
                    "CASES は A・B・C のコンマ区切り（大文字）: {n}"
                );
            }
            names
        });
        for (label, namer) in cases {
            if only
                .as_ref()
                .is_some_and(|o| !o.iter().any(|c| label.starts_with(c.as_str())))
            {
                continue;
            }
            let t = Instant::now();
            let s = build(n, &namer);
            let build_ms = ms(t);
            let mut times = vec![];
            let mut pairs = 0;
            for _ in 0..3 {
                let t = Instant::now();
                let c = block_on(s.identity_candidates(&NameOptions::default(), None)).expect("c");
                times.push(ms(t));
                pairs = c.len();
            }
            // 内訳: 名前の事実を読むだけ（`facts`）と、そのほか（`identity_view`・`links`・照合）
            let q = ontologic_core::backend::FactQuery {
                subject: None,
                predicate: Some(
                    Iri::new("http://www.w3.org/2000/01/rdf-schema#label").expect("iri"),
                ),
            };
            let t = Instant::now();
            let rows = block_on(s.facts(&q, None)).expect("facts");
            let facts_ms = ms(t);
            assert_eq!(rows.len(), n);
            let t = Instant::now();
            let _ = block_on(s.identity_view(None)).expect("view");
            let view_ms = ms(t);
            times.sort_by(f64::total_cmp);
            println!(
                "| {label} | {n} | {pairs} | {:.1} [{:.1}–{:.1}] | {facts_ms:.1} | {view_ms:.1} | {build_ms:.0} |",
                times[1], times[0], times[2]
            );
        }
    }

    println!("\n## 衝突を出す `open_identity_candidates`（m 件の衝突、ms、1 回、メモリ内）\n");
    println!("| 衝突の件数 m | 時間 | 1 件あたり | loadavg |\n|---|---|---|---|");
    for m in [100usize, 400, 1600] {
        // m 組になるよう、2 体ずつ同名の個体を 2m 体作る
        let s = build(2 * m, &|i| format!("n{}", i / 2));
        let t = Instant::now();
        let ids = block_on(s.open_identity_candidates(&NameOptions::default())).expect("open");
        let e = ms(t);
        assert_eq!(ids.len(), m);
        println!("| {m} | {e:.0} | {:.2} | {} |", e / m as f64, loadavg());
    }
    println!("\nloadavg（終了時）: {}", loadavg());
}
