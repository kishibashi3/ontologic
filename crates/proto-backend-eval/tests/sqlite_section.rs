//! 比べる相手（SQLite のクアッド表）。#2 の §3 のとおり、断面の速さだけを同じ件数で測る。
//! 提案・接続・確定の 3 段は未実施（報告に書く）。
#![allow(
    clippy::unwrap_used,
    reason = "テストの補助。失敗はそのままテストの失敗"
)]
use rusqlite::{Connection, params};

const ONT: &str = "https://ontologic.example/ont#";

fn load(c: &mut Connection, individuals: usize) {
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
            let gn = format!("confirmed/bulk{}", i / 1000);
            if i % 1000 == 0 {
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
    load(&mut c, 2_500);
    assert_eq!(section(&c), 25);
}

#[test]
#[ignore = "測定用。`cargo test --release -- --ignored --nocapture`"]
fn measure_sqlite_section_speed() {
    for individuals in [2_500usize, 25_000, 250_000] {
        let mut c = Connection::open_in_memory().unwrap();
        let t = std::time::Instant::now();
        load(&mut c, individuals);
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
