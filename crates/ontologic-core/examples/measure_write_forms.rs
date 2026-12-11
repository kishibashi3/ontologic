//! #105 (b): 事実ごとの出典の写し方による、確定 1 回分の書き込みの増分（`docs/library-api.md` §9.2）。
//! `cargo run --release -p ontologic-core --features persistent --example measure_write_forms [persist_dir]`。出力は Markdown の表。
//!
//! Oxigraph に、1 つのトランザクションで N 事実分のクアッドを入れる時間だけを測る（`Store` の
//! 検査・採番・読み取りは含まない）。3 つの形を同じ件数で比べる。
//! - base: 三つ組 `s p o` だけ（出典なし。下限）
//! - reifier: `s p o` ＋ RDF 1.2 の reifier（`?r rdf:reifies <<( s p o )>>`）に出典・位置・導入版・変更を付ける（6 クアッド）
//! - M-A: 本体のアダプタ（`oxigraph_backend.rs` の `add_facts`）と同じ、行のノード 9 クアッド＋有効行の鍵 1（10 クアッド）
//!
//! reifier の形は、本体の写し方（M-A）が持つ「有効な行の鍵」（同じ事実の二重確定の検査）を持たない。
//! その検査を別の形で足す分は含まれない（下限側の比較）。

#![allow(
    clippy::expect_used,
    reason = "実測用の example。失敗はそのまま測定の失敗"
)]

use std::time::Instant;

use oxigraph::model::vocab::rdf;
use oxigraph::model::{BlankNode, GraphName, Literal, NamedNode, Quad, Term, Triple};
use oxigraph::store::Store;

const RUNS: usize = 5;

fn p(name: &str) -> NamedNode {
    NamedNode::new(format!("urn:ontologic:{name}")).expect("iri")
}

fn lit(s: impl Into<String>) -> Literal {
    Literal::new_simple_literal(s.into())
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn quads(form: &str, n: usize) -> Vec<Quad> {
    let g = GraphName::DefaultGraph;
    let mut q = Vec::new();
    for i in 0..n {
        let s = NamedNode::new(format!("urn:bench:i{i}")).expect("iri");
        let pr = NamedNode::new("urn:bench:p").expect("iri");
        let o = lit(format!("v{i}"));
        match form {
            "base" => q.push(Quad::new(s, pr, o, g.clone())),
            "reifier" => {
                q.push(Quad::new(s.clone(), pr.clone(), o.clone(), g.clone()));
                let r = BlankNode::new_from_unique_id(i as u128);
                q.push(Quad::new(
                    r.clone(),
                    rdf::REIFIES,
                    Term::Triple(Box::new(Triple::new(s, pr, o))),
                    g.clone(),
                ));
                for (k, v) in [
                    ("rec", format!("r{}", i % 10)),
                    ("loc", format!("l{}", i / 10)),
                    ("introduced", "1".to_string()),
                    ("change", "1".to_string()),
                ] {
                    q.push(Quad::new(r.clone(), p(k), lit(v), g.clone()));
                }
            }
            "M-A" => {
                let row = p(&format!("row/{i}"));
                q.push(Quad::new(row.clone(), rdf::TYPE, p("Row"), g.clone()));
                for (k, v) in [
                    ("s", s.as_str().to_string()),
                    ("p", pr.as_str().to_string()),
                    ("ot", "p".to_string()),
                    ("ov", format!("v{i}")),
                    ("rec", format!("r{}", i % 10)),
                    ("loc", format!("l{}", i / 10)),
                    ("introduced", "1".to_string()),
                    ("change", "1".to_string()),
                ] {
                    q.push(Quad::new(row.clone(), p(k), lit(v), g.clone()));
                }
                q.push(Quad::new(
                    p(&format!("key/{i}")),
                    p("active"),
                    lit(row.as_str().to_string()),
                    g.clone(),
                ));
            }
            _ => unreachable!(),
        }
    }
    q
}

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or_else(|_| "?".into(), |x| x.trim().to_string())
}

fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "/tmp".into()));
    println!(
        "## 書き込みの形ごとの時間（ms、1 トランザクション、{RUNS} 回、中央値 [最小–最大]）\n"
    );
    println!("| 件数 | 形 | クアッド数 | メモリ内 | 永続 |\n|---|---|---|---|---|");
    for n in [1_000usize, 10_000] {
        for form in ["base", "reifier", "M-A"] {
            let qs = quads(form, n);
            let mut res = [vec![], vec![]];
            for run in 0..RUNS {
                for (k, persistent) in [false, true].into_iter().enumerate() {
                    let path = dir.join(format!("wf-{form}-{n}-{run}-{}", std::process::id()));
                    let store = if persistent {
                        let _ = std::fs::remove_dir_all(&path);
                        Store::open(&path).expect("open")
                    } else {
                        Store::new().expect("new")
                    };
                    let t = Instant::now();
                    let mut tx = store.start_transaction().expect("tx");
                    for q in &qs {
                        tx.insert(q);
                    }
                    tx.commit().expect("commit");
                    res[k].push(t.elapsed().as_secs_f64() * 1000.0);
                    drop(store);
                    if persistent {
                        let _ = std::fs::remove_dir_all(&path);
                    }
                }
            }
            let f = |v: &Vec<f64>| {
                let mn = v.iter().cloned().fold(f64::MAX, f64::min);
                let mx = v.iter().cloned().fold(0.0, f64::max);
                format!("{:.1} [{mn:.1}–{mx:.1}]", median(v.clone()))
            };
            println!(
                "| {n} | {form} | {} | {} | {} |",
                qs.len(),
                f(&res[0]),
                f(&res[1])
            );
            eprintln!("loadavg {n} {form}: {}", loadavg());
        }
    }
}
