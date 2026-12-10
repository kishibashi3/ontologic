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
    let g2 = gs[0].replacen("proposal/", "confirmed/", 1);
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
