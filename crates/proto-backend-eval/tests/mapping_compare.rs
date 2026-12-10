#![allow(
    clippy::unwrap_used,
    reason = "テストの補助。失敗はそのままテストの失敗"
)]
//! 写し方 3 案の比較（#3 の (a)）。判定（少数の事実）と、速さの測定（`--ignored`）。
use proto_backend_eval::Proto;
use proto_backend_eval::mapping::*;

const ALL: [Mapping; 4] = [Mapping::A, Mapping::Meta, Mapping::Star, Mapping::StarVer];

fn row(s: &str, p: &str, o: &str, pos: &str) -> Row {
    Row {
        s: s.into(),
        p: p.into(),
        o: o.into(),
        pos: Some(pos.into()),
    }
}

/// 同じ個体の 2 事実が別の位置にある。事実ごとの位置を持てるか。
#[test]
fn position_per_fact() {
    for m in ALL {
        let p = Proto::new();
        cap_add(&p, m, ("t1", "title", "T"), "r1", "p.1", 1).unwrap();
        cap_add(&p, m, ("t1", "assignee", "bob"), "r1", "p.9", 1).unwrap();
        let rows = cap_facts_at(&p, m, 1).unwrap();
        println!("POSFACT {} {rows:?}", m.name());
        match m {
            Mapping::Meta => {
                // 位置は個体単位。2 事実のそれぞれに 2 つの位置が付き、どちらの位置か決まらない
                assert_eq!(rows.len(), 4, "{rows:?}");
            }
            _ => assert_eq!(
                rows,
                vec![
                    row("t1", "assignee", "bob", "p.9"),
                    row("t1", "title", "T", "p.1")
                ]
            ),
        }
    }
}

/// 同じ記録・同じ位置に、版 2 で事実を足す。版指定の断面が、事実ごとに分かれるか。
#[test]
fn version_per_fact() {
    for m in ALL {
        let p = Proto::new();
        cap_add(&p, m, ("a", "title", "A"), "r1", "p.1", 1).unwrap();
        cap_add(&p, m, ("b", "title", "B"), "r1", "p.1", 2).unwrap();
        let v1 = cap_facts_at(&p, m, 1).unwrap();
        let v2 = cap_facts_at(&p, m, 2).unwrap();
        assert_eq!(v1, vec![row("a", "title", "A", "p.1")], "{m:?}");
        assert_eq!(v2.len(), 2, "{m:?}");
        // グラフ数（確定層）
        let gs = p
            .store()
            .named_graphs()
            .filter(|g| matches!(g, Ok(oxigraph::model::NamedOrBlankNode::NamedNode(n)) if n.as_str().contains("/confirmed/")))
            .count();
        println!("VERFACT {} confirmed_graphs={gs}", m.name());
    }
}

/// 同じグラフ（記録＋位置）の 3 事実のうち 1 つを版 2 で取り消す。残りの 2 事実は見え続け、版 1 の断面は変わらない。
#[test]
fn retract_one_fact() {
    for m in ALL {
        let p = Proto::new();
        for (s, o) in [("a", "A"), ("b", "B"), ("c", "C")] {
            cap_add(&p, m, (s, "title", o), "r1", "p.1", 1).unwrap();
        }
        cap_add(&p, m, ("d", "title", "D"), "r1", "p.2", 1).unwrap();
        let touched = cap_retract(&p, m, ("b", "title", "B"), 2).unwrap();
        let v1 = cap_facts_at(&p, m, 1).unwrap();
        let v2 = cap_facts_at(&p, m, 2).unwrap();
        assert_eq!(v1.len(), 4, "{m:?} {v1:?}");
        let objs: Vec<&str> = v2.iter().map(|r| r.o.as_str()).collect();
        assert_eq!(objs, vec!["A", "C", "D"], "{m:?} {v2:?}");
        println!("RETRACT {} touched_quads={touched}", m.name());
    }
}

#[test]
fn roundtrip_small() {
    for m in ALL {
        let p = Proto::new();
        load(
            &p,
            m,
            &Shape {
                individuals: 2500,
                pos_facts: 4,
                per_record: 1000,
            },
        )
        .unwrap();
        let (n, nq, jl) = roundtrip_counts(&p).unwrap();
        println!(
            "ROUNDTRIP {} quads={n} nquads={nq:?} jsonld={jl:?}",
            m.name()
        );
        assert_eq!(nq, Ok(n), "{m:?}");
    }
}

/// 4 形とも、同じ入力から同じ断面（行）になる。版指定、解決込み、位置の取得の行数を含み、
/// 位置あたりの事実が 1・4・40 件の場合（事実ごと・個体ごと・10 個体ごと）を回す。
#[test]
fn sections_agree() {
    for pos_facts in [1usize, 4, 40] {
        let sh = Shape {
            individuals: 2500,
            pos_facts,
            per_record: 1000,
        };
        let mut prev: Option<(Vec<_>, Vec<_>, Vec<_>, usize)> = None;
        for m in ALL {
            let p = Proto::new();
            load(&p, m, &sh).unwrap();
            let sec2 = section(&p, m, 2).unwrap();
            let sec1 = section(&p, m, 1).unwrap();
            assert_eq!(sec2.len(), 25, "{m:?} pos_facts={pos_facts}");
            assert_eq!(sec1.len(), 20, "{m:?} pos_facts={pos_facts}"); // 版 1 は個体 0..2000 の課題 20
            let pos_rows = section_with_position(&p, m, 2).unwrap();
            assert_eq!(pos_rows, 25, "{m:?} pos_facts={pos_facts} 位置の取得");
            p.load_bulk_links(2500, 25).unwrap();
            let resolved = section(&p, m, 2).unwrap();
            let cur = (sec2, sec1, resolved, pos_rows);
            if let Some(pv) = &prev {
                assert_eq!(pv, &cur, "{m:?} pos_facts={pos_facts}");
            }
            prev = Some(cur);
        }
    }
}

fn time(f: &dyn Fn()) -> std::time::Duration {
    let mut v: Vec<_> = (0..5)
        .map(|_| {
            let t = std::time::Instant::now();
            f();
            t.elapsed()
        })
        .collect();
    v.sort();
    v[2]
}

/// `cargo test --release -p proto-backend-eval --test mapping_compare -- --ignored --nocapture measure_mappings`
#[test]
#[ignore = "測定用"]
fn measure_mappings() {
    let only: Option<usize> = std::env::var("MEASURE_FACTS")
        .ok()
        .and_then(|s| s.parse().ok());
    let only_pos: Option<usize> = std::env::var("MEASURE_POS")
        .ok()
        .and_then(|s| s.parse().ok());
    for facts in [100_000usize, 1_000_000] {
        if only.is_some_and(|o| o != facts) {
            continue;
        }
        for pos_facts in [40usize, 4, 1] {
            if only_pos.is_some_and(|o| o != pos_facts) {
                continue;
            }
            for m in ALL {
                if m == Mapping::Meta && pos_facts == 1 {
                    continue; // 個体単位の位置しか持てない
                }
                let sh = Shape {
                    individuals: facts / 4,
                    pos_facts,
                    per_record: 1000,
                };
                let p = Proto::new();
                let t = std::time::Instant::now();
                load(&p, m, &sh).unwrap();
                let load_t = t.elapsed();
                let quads = p.store().len().unwrap();
                let graphs = p.store().named_graphs().count();
                let sec_v = time(&|| {
                    section(&p, m, 1).unwrap();
                });
                let sec_now = time(&|| {
                    section(&p, m, 2).unwrap();
                });
                let sec_pos = time(&|| {
                    section_with_position(&p, m, 2).unwrap();
                });
                // 接続 1%（個体の 1%）を足して解決込み
                p.load_bulk_links(facts / 4, facts / 400).unwrap();
                let sec_res = time(&|| {
                    section(&p, m, 2).unwrap();
                });
                println!(
                    "MEASURE facts={facts} pos_facts={pos_facts} map={} graphs={graphs} quads={quads} load={load_t:?} section_v1={sec_v:?} section_now={sec_now:?} section_pos={sec_pos:?} section_resolved={sec_res:?}",
                    m.name()
                );
            }
        }
    }
}
