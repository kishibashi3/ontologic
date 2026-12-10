//! 比べる相手（SQLite のクアッド表）。#2 の §3 のとおり、断面の速さだけを同じ件数で測る。
//! 提案・接続・確定の 3 段は未実施（報告に書く）。
#![allow(
    clippy::unwrap_used,
    reason = "テストの補助。失敗はそのままテストの失敗"
)]
use rusqlite::{Connection, params};

const ONT: &str = "https://ontologic.example/ont#";

fn load(c: &mut Connection, individuals: usize, per_graph: usize) {
    c.execute_batch(
        "CREATE TABLE quad(s TEXT, p TEXT, o TEXT, g TEXT);
         CREATE TABLE graph(g TEXT PRIMARY KEY, layer TEXT, introduced INTEGER, retracted INTEGER);",
    )
    .unwrap();
    let tx = c.transaction().unwrap();
    {
        let mut q = tx.prepare("INSERT INTO quad VALUES (?,?,?,?)").unwrap();
        let mut g = tx.prepare("INSERT INTO graph VALUES (?,?,?,NULL)").unwrap();
        let ty = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
        for i in 0..individuals {
            let gn = format!("confirmed/bulk{}", i / per_graph);
            if i % per_graph == 0 {
                g.execute(params![gn, "Confirmed", 1]).unwrap();
            }
            let s = format!("n{i}");
            let issue = i % 100 == 0;
            let class = format!("{ONT}{}", if issue { "Issue" } else { "Person" });
            q.execute(params![s, ty, class, gn]).unwrap();
            q.execute(params![s, format!("{ONT}title"), format!("項目 {i}"), gn])
                .unwrap();
            q.execute(params![s, format!("{ONT}note"), format!("メモ {i}"), gn])
                .unwrap();
            let p = if issue { "assignee" } else { "related" };
            q.execute(params![
                s,
                format!("{ONT}{p}"),
                format!("n{}", (i + 1) % individuals),
                gn
            ])
            .unwrap();
        }
    }
    tx.commit().unwrap();
    c.execute_batch(
        "CREATE INDEX spog ON quad(s,p,o,g); CREATE INDEX posg ON quad(p,o,s,g); CREATE INDEX gspo ON quad(g,s,p,o);",
    )
    .unwrap();
}

fn section(c: &Connection) -> usize {
    let mut st = c
        .prepare(
            "SELECT t.s, t.o, a.o FROM graph gr
             JOIN quad ty ON ty.g = gr.g AND ty.p = ?1 AND ty.o = ?2
             JOIN quad t ON t.g = gr.g AND t.s = ty.s AND t.p = ?3
             LEFT JOIN quad a ON a.g = gr.g AND a.s = ty.s AND a.p = ?4
             WHERE gr.layer = 'Confirmed' AND gr.introduced <= 1 AND (gr.retracted IS NULL OR gr.retracted > 1)",
        )
        .unwrap();
    let rows = st
        .query_map(
            params![
                "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
                format!("{ONT}Issue"),
                format!("{ONT}title"),
                format!("{ONT}assignee")
            ],
            |r| r.get::<_, String>(0),
        )
        .unwrap();
    rows.count()
}

#[test]
fn sqlite_section_small() {
    let mut c = Connection::open_in_memory().unwrap();
    load(&mut c, 2_500, 1000);
    assert_eq!(section(&c), 25);
}

#[test]
#[ignore = "測定用。`cargo test --release -- --ignored --nocapture`"]
fn measure_sqlite_section_speed() {
    for individuals in [2_500usize, 25_000, 250_000] {
        let mut c = Connection::open_in_memory().unwrap();
        let t = std::time::Instant::now();
        load(&mut c, individuals, 1000);
        let load_t = t.elapsed();
        let mut times = Vec::new();
        let mut n = 0;
        for _ in 0..5 {
            let t = std::time::Instant::now();
            n = section(&c);
            times.push(t.elapsed());
        }
        times.sort();
        assert_eq!(n, individuals / 100);
        println!(
            "MEASURE-SQLITE facts={} issues={n} load={load_t:?} section_median={:?}",
            individuals * 4,
            times[2]
        );
    }
}

/// 確定済みの接続の表を作る。Oxigraph 側の `load_bulk_links` と同じ組み方。
fn load_links(c: &Connection, individuals: usize, links: usize) {
    c.execute_batch("CREATE TABLE link(a TEXT, b TEXT, status TEXT);")
        .unwrap();
    let step = (individuals / links.max(1)).max(3);
    let mut q = c
        .prepare("INSERT INTO link VALUES (?,?,'Confirmed')")
        .unwrap();
    for k in 0..links {
        q.execute(params![
            format!("n{}", (k * step + 1) % individuals),
            format!("n{}", (k * step + 2) % individuals)
        ])
        .unwrap();
    }
}

/// 名寄せの解決（Rust の union-find、代表は辞書順で最小）。Oxigraph 側の `identity_map` と同じ方式。
fn identity_map(c: &Connection) -> std::collections::HashMap<String, String> {
    use std::collections::HashMap;
    fn find(parent: &mut HashMap<String, String>, x: &str) -> String {
        let mut r = x.to_owned();
        while let Some(p) = parent.get(&r) {
            if *p == r {
                break;
            }
            r = p.clone();
        }
        parent.entry(r.clone()).or_insert_with(|| r.clone());
        r
    }
    let mut st = c
        .prepare("SELECT a, b FROM link WHERE status = 'Confirmed'")
        .unwrap();
    let rows: Vec<(String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let mut parent: HashMap<String, String> = HashMap::new();
    for (a, b) in rows {
        let (ra, rb) = (find(&mut parent, &a), find(&mut parent, &b));
        let (lo, hi) = if ra <= rb { (ra, rb) } else { (rb, ra) };
        parent.insert(hi, lo);
    }
    let keys: Vec<String> = parent.keys().cloned().collect();
    keys.into_iter()
        .map(|k| (k.clone(), find(&mut parent, &k)))
        .collect()
}

fn median(mut v: Vec<std::time::Duration>) -> std::time::Duration {
    v.sort();
    v[v.len() / 2]
}

/// グラフ数と名寄せの測定（#38 の写し方の誤りの候補 2 件）。
/// `cargo test --release -p proto-backend-eval --test sqlite_section -- --ignored --nocapture measure_sqlite_graphs_and_links`
#[test]
#[ignore = "測定用"]
fn measure_sqlite_graphs_and_links() {
    for individuals in [2_500usize, 25_000, 250_000] {
        for per_graph in [1000usize, 10, 1] {
            let mut c = Connection::open_in_memory().unwrap();
            let t = std::time::Instant::now();
            load(&mut c, individuals, per_graph);
            let load_t = t.elapsed();
            let graphs: i64 = c
                .query_row("SELECT count(*) FROM graph", [], |r| r.get(0))
                .unwrap();
            let sec = median(
                (0..5)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        section(&c);
                        t.elapsed()
                    })
                    .collect(),
            );
            println!(
                "MEASURE-SQLITE-GRAPHS facts={} per_graph={per_graph} graphs={graphs} load={load_t:?} section_median={sec:?}",
                individuals * 4
            );
        }
        for links in [individuals / 100, individuals / 10] {
            let mut c = Connection::open_in_memory().unwrap();
            load(&mut c, individuals, 1000);
            load_links(&c, individuals, links);
            let mut n = 0;
            let uf = median(
                (0..5)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        n = identity_map(&c).len();
                        t.elapsed()
                    })
                    .collect(),
            );
            println!(
                "MEASURE-SQLITE-LINKS facts={} links={links} mapped={n} union_find_median={uf:?}",
                individuals * 4
            );
        }
    }
}
