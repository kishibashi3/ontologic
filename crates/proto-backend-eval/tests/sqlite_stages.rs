//! SQLite 側（クアッド表）の提案・接続・確定。Oxigraph 側の stage1〜3 と同じ場面を、同じ期待で通す。
#![allow(
    clippy::unwrap_used,
    reason = "テストの補助。失敗はそのままテストの失敗"
)]
use proto_backend_eval::sqlite::SqliteProto;
use proto_backend_eval::{Error, Fact, Obj, Source};

const EX: &str = "https://ontologic.example/ex#";
const ONT: &str = proto_backend_eval::ONT;
const TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

fn ex(l: &str) -> String {
    format!("{EX}{l}")
}
fn ont(l: &str) -> String {
    format!("{ONT}{l}")
}

fn side(p: &SqliteProto, rec: &str, loc: &str, person: &str, issue: &str, title: &str) -> String {
    let (per, iss, name, t, asg) = (
        ex(person),
        ex(issue),
        ont("name"),
        ont("title"),
        ont("assignee"),
    );
    let (person_c, issue_c) = (ont("Person"), ont("Issue"));
    p.propose(
        &Source {
            record: &ex(rec),
            location: loc,
        },
        &ex("llm-a"),
        &[
            Fact {
                s: &per,
                p: TYPE,
                o: Obj::Iri(&person_c),
            },
            Fact {
                s: &per,
                p: &name,
                o: Obj::Lit("田中"),
            },
            Fact {
                s: &iss,
                p: TYPE,
                o: Obj::Iri(&issue_c),
            },
            Fact {
                s: &iss,
                p: &t,
                o: Obj::Lit(title),
            },
            Fact {
                s: &iss,
                p: &asg,
                o: Obj::Iri(&per),
            },
        ],
    )
    .unwrap()
}

fn seed(p: &SqliteProto) -> Vec<String> {
    p.add_record(&ex("minutes-a")).unwrap();
    p.add_record(&ex("minutes-b")).unwrap();
    vec![
        side(p, "minutes-a", "p.1", "tanakaA", "issue1", "見積の再提出"),
        side(p, "minutes-b", "p.2", "tanakaB", "issue2", "仕様の確認"),
    ]
}

fn count(p: &SqliteProto, layer: &str) -> i64 {
    p.connection()
        .query_row(
            "SELECT COUNT(*) FROM quad JOIN graph USING(g) WHERE layer = ?",
            [layer],
            |r| r.get(0),
        )
        .unwrap()
}

// ---- 提案 ----

#[test]
fn proposal_goes_to_proposal_layer() {
    let p = SqliteProto::try_new().unwrap();
    let gs = seed(&p);
    assert_eq!(gs.len(), 2);
    assert_eq!(count(&p, "Proposal"), 10);
    assert_eq!(count(&p, "Confirmed"), 0);
}

#[test]
fn fact_without_source_is_rejected() {
    let p = SqliteProto::try_new().unwrap();
    p.add_record(&ex("r")).unwrap();
    let f = [Fact {
        s: &ex("x"),
        p: &ont("title"),
        o: Obj::Lit("t"),
    }];
    let no_loc = Source {
        record: &ex("r"),
        location: "",
    };
    assert_eq!(p.propose(&no_loc, &ex("a"), &f), Err(Error::NoSource));
    let unknown = Source {
        record: &ex("nope"),
        location: "p.1",
    };
    assert_eq!(p.propose(&unknown, &ex("a"), &f), Err(Error::NoSource));
    let n: i64 = p
        .connection()
        .query_row("SELECT COUNT(*) FROM quad", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn absence_is_written_as_no_record() {
    let p = SqliteProto::try_new().unwrap();
    p.add_record(&ex("r")).unwrap();
    let nr = ont("NoRecord");
    let g = p
        .propose(
            &Source {
                record: &ex("r"),
                location: "p.9",
            },
            &ex("a"),
            &[Fact {
                s: &ex("task1"),
                p: &ont("assignee"),
                o: Obj::Iri(&nr),
            }],
        )
        .unwrap();
    let o: String = p
        .connection()
        .query_row("SELECT o FROM quad WHERE g = ?", [g], |r| r.get(0))
        .unwrap();
    assert_eq!(o, format!("<{nr}>"));
}

// ---- 接続 ----

#[test]
fn same_name_without_link_stays_separate() {
    let p = SqliteProto::try_new().unwrap();
    seed(&p);
    assert!(p.identity_map().unwrap().is_empty());
}

#[test]
fn link_merges_only_when_confirmed_and_revocation_restores() {
    let p = SqliteProto::try_new().unwrap();
    seed(&p);
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "同じ社員番号", &ex("alice"))
        .unwrap();
    assert!(p.identity_map().unwrap().is_empty());
    p.link_confirm(l, &ex("bob")).unwrap();
    let m = p.identity_map().unwrap();
    assert_eq!(m[&ex("tanakaA")], ex("tanakaA"));
    assert_eq!(m[&ex("tanakaB")], ex("tanakaA"));
    p.link_revoke(l, &ex("bob"), "誤記だった").unwrap();
    assert!(p.identity_map().unwrap().is_empty());
    let basis: String = p
        .connection()
        .query_row("SELECT revoke_basis FROM link WHERE l = ?", [l], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(basis, "誤記だった");
}

#[test]
fn link_needs_basis_and_never_uses_same_as() {
    let p = SqliteProto::try_new().unwrap();
    seed(&p);
    assert_eq!(
        p.link_propose(&ex("tanakaA"), &ex("tanakaB"), "", &ex("alice")),
        Err(Error::NoSource)
    );
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "根拠", &ex("alice"))
        .unwrap();
    p.link_confirm(l, &ex("bob")).unwrap();
    let n: i64 = p
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM quad WHERE p = 'http://www.w3.org/2002/07/owl#sameAs'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
}

// ---- 確定 ----

#[test]
fn proposer_cannot_approve_own_proposal() {
    let p = SqliteProto::try_new().unwrap();
    let gs = seed(&p);
    assert_eq!(p.confirm(&gs, &ex("llm-a")), Err(Error::SelfApproval));
    assert_eq!(p.version().unwrap(), 0);
    assert_eq!(count(&p, "Confirmed"), 0);
}

#[test]
fn approval_moves_facts_and_advances_version() {
    let p = SqliteProto::try_new().unwrap();
    let gs = seed(&p);
    assert_eq!(p.confirm(&gs, &ex("bob")).unwrap(), 1);
    assert_eq!(p.version().unwrap(), 1);
    assert_eq!(count(&p, "Confirmed"), 10);
    assert_eq!(count(&p, "Proposal"), 0);
    assert_eq!(p.confirm(&gs, &ex("bob")), Err(Error::NotFound));
    let g2 = p.confirmed_graphs(&gs[0]).unwrap().remove(0);
    assert_eq!(
        p.retract(&g2, &ex("bob"), &ex("bob")),
        Err(Error::SelfApproval)
    );
    assert_eq!(p.retract(&g2, &ex("alice"), &ex("bob")).unwrap(), 2);
}

#[test]
fn identity_conflict_is_not_auto_merged() {
    let p = SqliteProto::try_new().unwrap();
    let gs = seed(&p);
    p.confirm(&gs, &ex("bob")).unwrap();
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "同名", &ex("alice"))
        .unwrap();
    let c = p
        .conflict_open(l, "同一性", "名前は同じだが所属が違う")
        .unwrap();
    assert_eq!(p.link_confirm(l, &ex("bob")), Err(Error::OpenConflict));
    assert!(p.identity_map().unwrap().is_empty());
    p.conflict_resolve(c, &ex("bob"), "社員番号が一致").unwrap();
    p.link_confirm(l, &ex("carol")).unwrap();
    assert_eq!(p.identity_map().unwrap().len(), 2);
}

// ---- #39 レビューの修正の回帰試験 ----

fn one(p: &SqliteProto, who: &str, title: &str) -> String {
    p.propose(
        &Source {
            record: &ex("minutes-a"),
            location: "p.1",
        },
        who,
        &[Fact {
            s: &ex("i"),
            p: &ont("title"),
            o: Obj::Lit(title),
        }],
    )
    .unwrap()
}

/// 確定 v1 → 取り下げ v2 → 同じ記録・位置へ再提案して確定 v3。UNIQUE 違反にならず、版の窓も混ざらない。
#[test]
fn reconfirm_same_record_and_location() {
    let p = SqliteProto::try_new().unwrap();
    p.add_record(&ex("minutes-a")).unwrap();
    let g1 = one(&p, &ex("llm-a"), "一つ目");
    assert_eq!(p.confirm(std::slice::from_ref(&g1), &ex("bob")).unwrap(), 1);
    let c1 = p.confirmed_graphs(&g1).unwrap().remove(0);
    assert_eq!(p.retract(&c1, &ex("alice"), &ex("bob")).unwrap(), 2);
    let g2 = one(&p, &ex("llm-a"), "二つ目");
    assert_ne!(g1, g2);
    assert_eq!(p.confirm(std::slice::from_ref(&g2), &ex("bob")).unwrap(), 3);
    let c2 = p.confirmed_graphs(&g2).unwrap().remove(0);
    assert_ne!(c1, c2);
    let win = |g: &str| -> (i64, Option<i64>) {
        p.connection()
            .query_row(
                "SELECT introduced, retracted FROM graph WHERE g = ?",
                [g],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    };
    assert_eq!(win(&c1), (1, Some(2)));
    assert_eq!(win(&c2), (3, None));
}

/// 接続の確定・取り消しも Change を通り、版が進み、過去の版の名寄せは変わらない。
#[test]
fn link_changes_advance_version_and_keep_past() {
    let p = SqliteProto::try_new().unwrap();
    let gs = seed(&p);
    p.confirm(&gs, &ex("bob")).unwrap(); // 版 1
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "社員番号", &ex("alice"))
        .unwrap();
    assert_eq!(p.link_confirm(l, &ex("bob")).unwrap(), 2);
    assert_eq!(p.version().unwrap(), 2);
    assert_eq!(p.link_revoke(l, &ex("bob"), "誤記").unwrap(), 3);
    assert!(p.identity_map_at(Some(1)).unwrap().is_empty());
    assert_eq!(p.identity_map_at(Some(2)).unwrap().len(), 2);
    assert!(p.identity_map_at(Some(3)).unwrap().is_empty());
    assert!(p.identity_map().unwrap().is_empty());
}

#[test]
fn rejects_missing_targets_and_bad_states() {
    let p = SqliteProto::try_new().unwrap();
    assert_eq!(p.confirm(&[], &ex("bob")), Err(Error::Empty));
    assert_eq!(p.version().unwrap(), 0);
    assert_eq!(
        p.link_propose(&ex("a"), &ex("a"), "x", &ex("alice")),
        Err(Error::SelfLink)
    );
    assert_eq!(p.conflict_open(99, "同一性", "x"), Err(Error::NotFound));
    assert_eq!(
        p.conflict_resolve(99, &ex("bob"), "x"),
        Err(Error::NotFound)
    );
    let l = p
        .link_propose(&ex("a"), &ex("b"), "x", &ex("alice"))
        .unwrap();
    let c = p.conflict_open(l, "同一性", "y").unwrap();
    p.conflict_resolve(c, &ex("bob"), "最初").unwrap();
    assert_eq!(
        p.conflict_resolve(c, &ex("carol"), "二度目"),
        Err(Error::NotFound)
    );
    // 取り消しを 2 回しても、最初の記録は残る
    p.link_revoke(l, &ex("bob"), "最初の根拠").unwrap();
    assert_eq!(
        p.link_revoke(l, &ex("carol"), "二度目"),
        Err(Error::NotFound)
    );
    let basis: String = p
        .connection()
        .query_row("SELECT revoke_basis FROM link WHERE l = ?", [l], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(basis, "最初の根拠");
    // 取り消した接続は確定できない
    assert_eq!(p.link_confirm(l, &ex("bob")), Err(Error::NotFound));
}

#[test]
fn change_records_proposer_and_time() {
    let p = SqliteProto::try_new().unwrap();
    let gs = seed(&p);
    p.confirm(&gs, &ex("bob")).unwrap();
    let (pr, at): (String, i64) = p
        .connection()
        .query_row(
            "SELECT p.proposer, c.at FROM change c JOIN change_proposer p USING(version) WHERE c.version = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(pr, ex("llm-a"));
    assert!(at > 0);
}

/// #42: 個体を対象にした「同一性」の衝突は接続の確定を止め、属性の衝突は止めない
#[test]
fn individual_conflicts_block_link_confirm_only_when_identity() {
    use proto_backend_eval::IDENTITY_KIND;
    let p = SqliteProto::try_new().unwrap();
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "同名", &ex("alice"))
        .unwrap();
    p.conflict_open_on_individual(&ex("tanakaA"), "属性", "所属が違う")
        .unwrap();
    p.conflict_open_on_individual(&ex("other"), IDENTITY_KIND, "別件")
        .unwrap();
    let c = p
        .conflict_open_on_individual(&ex("tanakaB"), IDENTITY_KIND, "同一人物か疑わしい")
        .unwrap();
    assert_eq!(p.link_confirm(l, &ex("bob")), Err(Error::OpenConflict));
    assert_eq!(p.version().unwrap(), 0);
    p.conflict_resolve(c, &ex("bob"), "社員番号が一致").unwrap();
    p.link_confirm(l, &ex("bob")).unwrap();

    let l2 = p
        .link_propose(&ex("x"), &ex("y"), "根拠", &ex("alice"))
        .unwrap();
    p.conflict_open(l2, "属性", "接続自身への衝突は種別を問わない")
        .unwrap();
    assert_eq!(p.link_confirm(l2, &ex("bob")), Err(Error::OpenConflict));
}
