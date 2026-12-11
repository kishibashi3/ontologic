//! #108・#120 の切り分け: oxigraph の RocksDB を直接使い、quad の書き込み時間（`MEM=1` でメモリ内との比較）と、drop 前の flush の有無による開き直しの時間を見る。
//! `measure_open_raw <dir> <件数> <flush: 0|1> [開き直しの回数]`。件数は 1,000 の倍数（端数は捨てる）。

#![allow(clippy::expect_used, reason = "実測用の example")]

use std::time::Instant;

use oxigraph::model::{GraphName, Literal, NamedNode, Quad};
use oxigraph::store::Store;

fn loadavg() -> String {
    std::fs::read_to_string("/proc/loadavg").map_or_else(|_| "?".into(), |x| x.trim().to_string())
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(a.get(1).expect("dir"))
        .join(format!("raw-{}", std::process::id()));
    let total: usize = a.get(2).expect("n").parse().expect("n");
    let flush = a.get(3).expect("flush") == "1";
    let reopens: usize = a.get(4).map_or(4, |x| x.parse().expect("k"));
    let _ = std::fs::remove_dir_all(&dir);
    let mem = std::env::var_os("MEM").is_some();
    let s = if mem {
        Store::new().expect("mem")
    } else {
        Store::open(&dir).expect("open")
    };
    let load = Instant::now();
    let p = NamedNode::new("urn:bench:p").expect("p");
    for chunk in 0..total / 1000 {
        let mut tx = s.start_transaction().expect("tx");
        for i in chunk * 1000..(chunk + 1) * 1000 {
            let sub = NamedNode::new(format!("urn:bench:s{i}")).expect("s");
            tx.insert(&Quad::new(
                sub,
                p.clone(),
                Literal::new_simple_literal(format!("v{i}")),
                GraphName::DefaultGraph,
            ));
        }
        tx.commit().expect("commit");
    }
    eprintln!(
        "load {total} quad（{}）: {:.1} ms",
        if mem { "メモリ内" } else { "永続" },
        load.elapsed().as_secs_f64() * 1000.0
    );
    if mem {
        return;
    }
    let t = Instant::now();
    if flush {
        s.flush().expect("flush");
    }
    eprintln!(
        "flush={flush} flush時間 {:.1} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    let t = Instant::now();
    drop(s);
    eprintln!("drop {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    for n in 1..=reopens {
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
