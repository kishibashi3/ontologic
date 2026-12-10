#![allow(
    clippy::unwrap_used,
    reason = "テストの補助。失敗はそのままテストの失敗"
)]
mod common;
use common::*;
use oxigraph::io::RdfFormat;
use oxigraph::store::Store;
use proto_backend_eval::{IssueRow, Proto};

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
        assignee: Some(ex(who)),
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
            .all(|r| r.assignee.as_deref() == Some(ex("tanakaA").as_str()))
    );
    p.link_revoke(&l, &ex("bob"), "誤記").unwrap();
    let rows = p.section_issues(None).unwrap();
    assert_eq!(rows[1].assignee.as_deref(), Some(ex("tanakaB").as_str()));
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
            assignee: None
        }
    ); // 「記録なし」
    // 版 1 の断面は、その時点のまま（遡って書き換わらない）
    assert_eq!(p.section_issues(Some(1)).unwrap().len(), 2);
    // 取り下げると、版 3 の断面から外れる。版 2 の断面は残る
    let g2 =
        oxigraph::model::NamedNode::new(gs[0].as_str().replacen("/proposal/", "/confirmed/", 1))
            .unwrap();
    assert_eq!(p.retract(&g2, &ex("alice"), &ex("bob")).unwrap(), 3);
    assert_eq!(p.section_issues(Some(3)).unwrap().len(), 2);
    assert_eq!(p.section_issues(Some(2)).unwrap().len(), 3);
}

#[test]
fn confirmed_layer_exports_and_reads_back() {
    let (p, _) = confirmed_seed();
    let bytes = p.export_confirmed_nquads().unwrap();
    let back = Store::new().unwrap();
    back.load_from_slice(RdfFormat::NQuads, &bytes).unwrap();
    assert_eq!(back.len().unwrap(), 10); // 確定した事実 10 件。提案層や管理グラフは出ない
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
