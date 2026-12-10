#![allow(
    clippy::unwrap_used,
    reason = "テストの補助。失敗はそのままテストの失敗"
)]
mod common;
use common::*;
use oxigraph::io::RdfFormat;
use oxigraph::store::Store;
use proto_backend_eval::{Assignee, IssueRow, Proto};

fn confirmed_seed() -> (Proto, Vec<oxigraph::model::NamedNode>) {
    let p = Proto::new();
    let gs = seed(&p);
    p.confirm(&gs, &ex("bob")).unwrap();
    (p, gs)
}

fn row(issue: &str, title: &str, who: &str) -> IssueRow {
    IssueRow {
        issue: ex(issue),
        title: title.into(),
        assignee: Assignee::Is(ex(who)),
    }
}

#[test]
fn section_lists_only_confirmed_issues() {
    let p = Proto::new();
    seed(&p);
    // 提案層だけのうちは、断面は空
    assert!(p.section_issues(None).unwrap().is_empty());
    let (p, _) = confirmed_seed();
    let rows = p.section_issues(None).unwrap();
    assert_eq!(
        rows,
        vec![
            row("issue1", "見積の再提出", "tanakaA"),
            row("issue2", "仕様の確認", "tanakaB")
        ]
    );
}

#[test]
fn section_follows_links_and_revocation() {
    let (p, _) = confirmed_seed();
    let l = p
        .link_propose(
            &ex("tanakaA"),
            &ex("tanakaB"),
            "社員番号が一致",
            &ex("alice"),
        )
        .unwrap();
    p.link_confirm(&l, &ex("bob")).unwrap();
    // 断面では 2 人の田中が 1 人（代表 tanakaA）に読まれる。個体は統合されていない
    let rows = p.section_issues(None).unwrap();
    assert!(
        rows.iter()
            .all(|r| r.assignee == Assignee::Is(ex("tanakaA")))
    );
    p.link_revoke(&l, &ex("bob"), "誤記").unwrap();
    let rows = p.section_issues(None).unwrap();
    assert_eq!(rows[1].assignee, Assignee::Is(ex("tanakaB")));
}

#[test]
fn section_shows_no_record_and_respects_version() {
    let (p, gs) = confirmed_seed(); // 版 1
    p.add_record(&ex("minutes-c")).unwrap();
    let g = p
        .propose(
            &proto_backend_eval::Source {
                record: &ex("minutes-c"),
                location: "p.3",
            },
            &ex("llm-a"),
            &[
                proto_backend_eval::Fact {
                    s: &ex("issue3"),
                    p: RDF_TYPE,
                    o: proto_backend_eval::Obj::Iri(&ont("Issue")),
                },
                proto_backend_eval::Fact {
                    s: &ex("issue3"),
                    p: &ont("title"),
                    o: proto_backend_eval::Obj::Lit("担当未定"),
                },
                proto_backend_eval::Fact {
                    s: &ex("issue3"),
                    p: &ont("assignee"),
                    o: proto_backend_eval::Obj::Iri(&ont("NoRecord")),
                },
            ],
        )
        .unwrap();
    assert_eq!(p.confirm(&[g], &ex("bob")).unwrap(), 2);
    let now = p.section_issues(None).unwrap();
    assert_eq!(now.len(), 3);
    assert_eq!(
        now[2],
        IssueRow {
            issue: ex("issue3"),
            title: "担当未定".into(),
            assignee: Assignee::NoRecord
        }
    ); // 「記録なし」
    // 版 1 の断面は、その時点のまま（遡って書き換わらない）
    assert_eq!(p.section_issues(Some(1)).unwrap().len(), 2);
    // 取り下げると、版 3 の断面から外れる。版 2 の断面は残る
    let g2 = p.confirmed_graphs(&gs[0]).unwrap().remove(0);
    assert_eq!(p.retract(&g2, &ex("alice"), &ex("bob")).unwrap(), 3);
    assert_eq!(p.section_issues(Some(3)).unwrap().len(), 2);
    assert_eq!(p.section_issues(Some(2)).unwrap().len(), 3);
}

#[test]
fn confirmed_layer_exports_and_reads_back() {
    let (p, _) = confirmed_seed();
    let bytes = p.export_confirmed_nquads(None).unwrap();
    let back = Store::new().unwrap();
    back.load_from_slice(RdfFormat::NQuads, &bytes).unwrap();
    // 確定した事実 10 件。提案層のグラフは出ない。グラフの素性（g:meta）は一緒に出る
    let (meta, facts): (Vec<_>, Vec<_>) = back
        .iter()
        .map(Result::unwrap)
        .partition(|q| q.graph_name.to_string().ends_with("/meta>"));
    assert_eq!(facts.len(), 10, "{facts:?}");
    assert!(!meta.is_empty());
    assert!(
        facts
            .iter()
            .all(|q| q.graph_name.to_string().contains("/confirmed/"))
    );
}

#[test]
fn export_excludes_retracted_and_follows_version() {
    let (p, gs) = confirmed_seed(); // 版 1
    let g2 = p.confirmed_graphs(&gs[0]).unwrap().remove(0);
    let before = p.export_confirmed_nquads(None).unwrap();
    p.retract(&g2, &ex("alice"), &ex("bob")).unwrap(); // 版 2
    let after = p.export_confirmed_nquads(None).unwrap();
    assert!(after.len() < before.len());
    assert!(!String::from_utf8(after).unwrap().contains(g2.as_str()));
    // 版 1 を指せば、取り下げ前の書き出しが戻る
    let v1 = String::from_utf8(p.export_confirmed_nquads(Some(1)).unwrap()).unwrap();
    assert!(v1.contains(g2.as_str()));
}

/// 確定 v1 → 取り下げ v2 → 同じ記録・位置で再提案して確定 v3。過去の版の断面が崩れない。
#[test]
fn reconfirm_keeps_past_sections() {
    let p = Proto::new();
    p.add_record(&ex("minutes-a")).unwrap();
    let propose = |issue: &str, title: &'static str| {
        p.propose(
            &proto_backend_eval::Source {
                record: &ex("minutes-a"),
                location: "p.1",
            },
            &ex("llm-a"),
            &[
                proto_backend_eval::Fact {
                    s: &ex(issue),
                    p: RDF_TYPE,
                    o: proto_backend_eval::Obj::Iri(&ont("Issue")),
                },
                proto_backend_eval::Fact {
                    s: &ex(issue),
                    p: &ont("title"),
                    o: proto_backend_eval::Obj::Lit(title),
                },
            ],
        )
        .unwrap()
    };
    let g1 = propose("i1", "一つ目");
    assert_eq!(p.confirm(std::slice::from_ref(&g1), &ex("bob")).unwrap(), 1);
    let c1 = p.confirmed_graphs(&g1).unwrap().remove(0);
    assert_eq!(p.retract(&c1, &ex("alice"), &ex("bob")).unwrap(), 2);
    let g2 = propose("i2", "二つ目");
    assert_eq!(p.confirm(&[g2], &ex("bob")).unwrap(), 3);
    let titles = |v: Option<u64>| -> Vec<String> {
        p.section_issues(v)
            .unwrap()
            .into_iter()
            .map(|r| r.title)
            .collect()
    };
    assert_eq!(titles(Some(1)), ["一つ目"]);
    assert!(titles(Some(2)).is_empty());
    assert_eq!(titles(Some(3)), ["二つ目"]);
    assert_eq!(titles(None), ["二つ目"]);
}

/// 接続の確定・取り消しは、過去の版の断面を変えない。
#[test]
fn link_changes_do_not_rewrite_past_sections() {
    let (p, _) = confirmed_seed(); // 版 1
    let l = p
        .link_propose(
            &ex("tanakaA"),
            &ex("tanakaB"),
            "社員番号が一致",
            &ex("alice"),
        )
        .unwrap();
    assert_eq!(p.link_confirm(&l, &ex("bob")).unwrap(), 2);
    let a = |v| p.section_issues(Some(v)).unwrap()[1].assignee.clone();
    assert_eq!(a(1), Assignee::Is(ex("tanakaB"))); // 版 1 は接続の前
    assert_eq!(a(2), Assignee::Is(ex("tanakaA")));
    assert_eq!(p.link_revoke(&l, &ex("bob"), "誤記").unwrap(), 3);
    assert_eq!(a(1), Assignee::Is(ex("tanakaB")));
    assert_eq!(a(2), Assignee::Is(ex("tanakaA"))); // 取り消しても版 2 は変わらない
    assert_eq!(a(3), Assignee::Is(ex("tanakaB")));
}

/// 「記録なし」と「担当の事実が無い」は別に出る。
#[test]
fn unstated_assignee_differs_from_no_record() {
    let p = Proto::new();
    p.add_record(&ex("minutes-a")).unwrap();
    let g = p
        .propose(
            &proto_backend_eval::Source {
                record: &ex("minutes-a"),
                location: "p.1",
            },
            &ex("llm-a"),
            &[
                proto_backend_eval::Fact {
                    s: &ex("i1"),
                    p: RDF_TYPE,
                    o: proto_backend_eval::Obj::Iri(&ont("Issue")),
                },
                proto_backend_eval::Fact {
                    s: &ex("i1"),
                    p: &ont("title"),
                    o: proto_backend_eval::Obj::Lit("担当の事実なし"),
                },
            ],
        )
        .unwrap();
    p.confirm(&[g], &ex("bob")).unwrap();
    assert_eq!(
        p.section_issues(None).unwrap()[0].assignee,
        Assignee::Unstated
    );
}

/// 速さの測定。`cargo test --release -p proto-backend-eval -- --ignored --nocapture`
#[test]
#[ignore = "測定用。件数が多く、debug ビルドでは遅い"]
fn measure_section_speed() {
    for individuals in [2_500usize, 25_000, 250_000] {
        let p = Proto::new();
        let t = std::time::Instant::now();
        p.load_bulk_confirmed(individuals).unwrap();
        let load = t.elapsed();
        let facts = p.store().len().unwrap();
        let mut times = Vec::new();
        let mut n = 0;
        for _ in 0..5 {
            let t = std::time::Instant::now();
            n = p.section_issues(None).unwrap().len();
            times.push(t.elapsed());
        }
        times.sort();
        println!(
            "MEASURE facts={facts} issues={n} load={load:?} section_median={:?} (5 回: {times:?})",
            times[2]
        );
    }
}

fn median(mut v: Vec<std::time::Duration>) -> std::time::Duration {
    v.sort();
    v[v.len() / 2]
}

/// グラフ数と名寄せの測定（#38 の写し方の誤りの候補 2 件）。
/// `cargo test --release -p proto-backend-eval --test stage4_section -- --ignored --nocapture measure_graphs_and_links`
#[test]
#[ignore = "測定用。件数が多く、debug ビルドでは遅い"]
fn measure_graphs_and_links() {
    for individuals in [2_500usize, 25_000, 250_000] {
        // 1 グラフあたりの個体数を変える。位置ごとにグラフができる写し方では、小さいほど実態に近い
        for per_graph in [1000usize, 10, 1] {
            let p = Proto::new();
            let t = std::time::Instant::now();
            p.load_bulk_confirmed_with(individuals, per_graph).unwrap();
            let load = t.elapsed();
            let graphs = individuals.div_ceil(per_graph);
            let sec = median(
                (0..5)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        p.section_issues(None).unwrap();
                        t.elapsed()
                    })
                    .collect(),
            );
            println!(
                "MEASURE-GRAPHS facts={} per_graph={per_graph} graphs={graphs} load={load:?} section_median={sec:?}",
                individuals * 4
            );
        }
        // 接続を足して、union-find と断面の時間を測る
        for links in [individuals / 100, individuals / 10] {
            let p = Proto::new();
            p.load_bulk_confirmed(individuals).unwrap();
            let t = std::time::Instant::now();
            p.load_bulk_links(individuals, links).unwrap();
            let load = t.elapsed();
            let mut n = 0;
            let uf = median(
                (0..5)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        n = p.identity_map().unwrap().len();
                        t.elapsed()
                    })
                    .collect(),
            );
            let sec = median(
                (0..5)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        p.section_issues(None).unwrap();
                        t.elapsed()
                    })
                    .collect(),
            );
            println!(
                "MEASURE-LINKS facts={} links={links} mapped={n} link_load={load:?} identity_map_median={uf:?} section_median={sec:?}",
                individuals * 4
            );
        }
    }
}

/// 写し方の直し（グラフは層×記録、位置は g:meta）の測定。
/// `cargo test --release -p proto-backend-eval --test stage4_section -- --ignored --nocapture measure_positioned`
#[test]
#[ignore = "測定用。件数が多く、debug ビルドでは遅い"]
fn measure_positioned() {
    for individuals in [25_000usize, 250_000] {
        for per_position in [10usize, 1] {
            let p = Proto::new();
            let t = std::time::Instant::now();
            p.load_bulk_confirmed_positioned(individuals, 1000, per_position)
                .unwrap();
            let load = t.elapsed();
            let time = |f: &dyn Fn()| {
                median(
                    (0..5)
                        .map(|_| {
                            let t = std::time::Instant::now();
                            f();
                            t.elapsed()
                        })
                        .collect(),
                )
            };
            let sec = time(&|| {
                p.section_issues(None).unwrap();
            });
            let with_pos = time(&|| {
                p.section_issues_with_position().unwrap();
            });
            println!(
                "MEASURE-POSITIONED facts={} per_position={per_position} graphs={} load={load:?} section={sec:?} section_with_position={with_pos:?}",
                individuals * 4,
                individuals.div_ceil(1000)
            );
        }
    }
}
