//! レビュー（#40）の指摘に当たる試験。
#![allow(clippy::unwrap_used, reason = "テスト。失敗はそのままテストの失敗")]
mod common;
use common::*;
use oxigraph::model::NamedNode;
use proto_backend_eval::{Error, Fact, Obj, Proto, Source};

fn meta_count(p: &Proto, g: &NamedNode, pred: &str) -> usize {
    p.select(&format!(
        "SELECT ?o WHERE {{ GRAPH <{}meta> {{ {g} <{}> ?o }} }}",
        proto_backend_eval::G,
        ont(pred)
    ))
    .unwrap()
    .len()
}

/// Critical 1: 名前が `local()` で衝突する提案でも、別のグラフになり、自己承認が通らない
#[test]
fn colliding_proposals_get_distinct_graphs_and_block_self_approval() {
    let p = Proto::new();
    p.add_record(&ex("r")).unwrap();
    let g1 = one_fact(&p, &ex("r"), "p.1", &ex("alice"), "x");
    let g2 = one_fact(&p, &ex("r"), "p_1", &ex("bob"), "y");
    let g3 = one_fact(&p, &ex("r"), "p.1", &ex("alice"), "z");
    assert_ne!(g1, g2);
    assert_ne!(g1, g3);
    assert_eq!(meta_count(&p, &g1, "proposedBy"), 1);
    // alice は自分の提案を承認できない。bob の提案は承認できる
    assert_eq!(
        p.confirm(std::slice::from_ref(&g1), &ex("alice")),
        Err(Error::SelfApproval)
    );
    assert_eq!(
        p.confirm(&[g2, g1.clone()], &ex("alice")),
        Err(Error::SelfApproval)
    );
    assert_eq!(p.version().unwrap(), 0);
    assert_eq!(p.confirm(&[g3], &ex("bob")).unwrap(), 1);
}

/// Critical 2: 確定のたびに新しい確定グラフを作り、版が混ざらない
#[test]
fn each_confirmation_makes_a_new_graph() {
    let p = Proto::new();
    p.add_record(&ex("r")).unwrap();
    let g = one_fact(&p, &ex("r"), "p.1", &ex("alice"), "x");
    p.confirm(std::slice::from_ref(&g), &ex("bob")).unwrap();
    let c1 = confirmed_of(&p, &g);
    p.retract(&c1, &ex("alice"), &ex("bob")).unwrap();
    let g_again = one_fact(&p, &ex("r"), "p.1", &ex("alice"), "x");
    assert_eq!(
        p.confirm(std::slice::from_ref(&g_again), &ex("bob"))
            .unwrap(),
        3
    );
    let c3 = confirmed_of(&p, &g_again);
    assert_ne!(c1, c3);
    // 各グラフの版は 1 つずつ
    assert_eq!(meta_count(&p, &c1, "introducedIn"), 1);
    assert_eq!(meta_count(&p, &c1, "retractedIn"), 1);
    assert_eq!(meta_count(&p, &c3, "introducedIn"), 1);
    assert_eq!(meta_count(&p, &c3, "retractedIn"), 0);
}

/// 同じ Change の中で、記録と位置が同じ 2 つの提案を確定しても、グラフは別になる
#[test]
fn same_change_same_source_stays_in_distinct_graphs() {
    let p = Proto::new();
    p.add_record(&ex("r")).unwrap();
    let a = one_fact(&p, &ex("r"), "p.1", &ex("alice"), "x");
    let b = one_fact(&p, &ex("r"), "p.1", &ex("alice"), "y");
    p.confirm(&[a.clone(), b.clone()], &ex("bob")).unwrap();
    assert_ne!(confirmed_of(&p, &a), confirmed_of(&p, &b));
}

/// Critical 3: `ont:NoRecord` は記録として指せない
#[test]
fn no_record_cannot_be_a_record() {
    let p = Proto::new();
    assert_eq!(p.add_record(&ont("NoRecord")), Err(Error::NoSource));
    let r = p.propose(
        &Source {
            record: &ont("NoRecord"),
            location: "p.1",
        },
        &ex("a"),
        &[Fact {
            s: &ex("x"),
            p: &ont("title"),
            o: Obj::Lit("t"),
        }],
    );
    assert_eq!(r, Err(Error::NoSource));
    assert_eq!(p.store().len().unwrap(), 0);
}

/// Critical 4: 接続の確定も Change を通り、版が進む。Change に提案者・承認者・接続が残る
#[test]
fn link_confirm_goes_through_change() {
    let p = Proto::new();
    let l = p
        .link_propose(&ex("a"), &ex("b"), "根拠", &ex("alice"))
        .unwrap();
    assert_eq!(p.link_confirm(&l, &ex("alice")), Err(Error::SelfApproval));
    assert_eq!(p.version().unwrap(), 0);
    assert_eq!(p.link_confirm(&l, &ex("bob")).unwrap(), 1);
    assert_eq!(p.version().unwrap(), 1);
    let rows = p
        .select(&format!(
            "SELECT ?p ?a ?at WHERE {{ GRAPH <{}meta> {{ ?c <{}> {l} ; <{}> ?p ; <{}> ?a ; <{}> ?at }} }}",
            proto_backend_eval::G,
            ont("confirms"),
            ont("proposedBy"),
            ont("approvedBy"),
            ont("at")
        ))
        .unwrap();
    assert_eq!(rows.len(), 1);
    // 確定済みの接続は、もう一度は確定できない
    assert_eq!(p.link_confirm(&l, &ex("carol")), Err(Error::NotFound));
}

/// Critical 5: 型と状態を確かめる
#[test]
fn link_and_conflict_operations_check_type_and_state() {
    let p = Proto::new();
    let l = p
        .link_propose(&ex("a"), &ex("b"), "根拠", &ex("alice"))
        .unwrap();
    let c = p
        .conflict_open(&l, "同一性", &[&ex("a"), &ex("b")], "根拠")
        .unwrap();
    // 衝突を接続として確定・取り消しできない。衝突は Open のまま
    assert_eq!(p.link_confirm(&c, &ex("bob")), Err(Error::NotFound));
    assert_eq!(p.link_revoke(&c, &ex("bob"), "x"), Err(Error::NotFound));
    // 接続を衝突として解決できない
    assert_eq!(
        p.conflict_resolve(&l, &ex("bob"), "x"),
        Err(Error::NotFound)
    );
    // 存在しない IRI
    let nope = NamedNode::new(ex("nope")).unwrap();
    assert_eq!(p.link_confirm(&nope, &ex("bob")), Err(Error::NotFound));
    assert_eq!(p.link_revoke(&nope, &ex("bob"), "x"), Err(Error::NotFound));
    assert_eq!(
        p.conflict_resolve(&nope, &ex("bob"), "x"),
        Err(Error::NotFound)
    );
    // 衝突を解く → 二度は解けない
    p.conflict_resolve(&c, &ex("bob"), "解いた").unwrap();
    assert_eq!(
        p.conflict_resolve(&c, &ex("bob"), "again"),
        Err(Error::NotFound)
    );
    // 取り消し済みの接続は、確定も再取り消しもできない
    p.link_revoke(&l, &ex("bob"), "誤り").unwrap();
    assert_eq!(p.link_confirm(&l, &ex("bob")), Err(Error::NotFound));
    assert_eq!(p.link_revoke(&l, &ex("bob"), "again"), Err(Error::NotFound));
    assert_eq!(p.version().unwrap(), 0);
}

/// Minor 1・2: 空の確定は拒む。重複は 1 つにして、失敗しても版は進まない
#[test]
fn confirm_is_atomic_and_rejects_empty() {
    let p = Proto::new();
    p.add_record(&ex("r")).unwrap();
    assert_eq!(p.confirm(&[], &ex("bob")), Err(Error::Empty));
    assert_eq!(p.version().unwrap(), 0);
    let g = one_fact(&p, &ex("r"), "p.1", &ex("alice"), "x");
    assert_eq!(p.confirm(&[g.clone(), g.clone()], &ex("bob")).unwrap(), 1);
    // 後ろに確定できないグラフが混ざれば、何も動かない
    let g2 = one_fact(&p, &ex("r"), "p.2", &ex("alice"), "y");
    assert_eq!(
        p.confirm(&[g2.clone(), g], &ex("bob")),
        Err(Error::NotFound)
    );
    assert_eq!(p.version().unwrap(), 1);
    assert_eq!(count_facts_in(&p, &g2), 1);
}

/// Minor 3: Change に `at` と、移す元・移した先が残る
#[test]
fn change_records_from_to_and_at() {
    let p = Proto::new();
    p.add_record(&ex("r")).unwrap();
    let g = one_fact(&p, &ex("r"), "p.1", &ex("alice"), "x");
    p.confirm(std::slice::from_ref(&g), &ex("bob")).unwrap();
    let g2 = confirmed_of(&p, &g);
    assert_eq!(count_facts_in(&p, &g), 0);
    assert_eq!(count_facts_in(&p, &g2), 1);
    assert_eq!(meta_count(&p, &g, "proposedBy"), 1);
    let at = p
        .select(&format!(
            "SELECT ?at WHERE {{ GRAPH <{}meta> {{ <{}change/1> <{}> ?at }} }}",
            proto_backend_eval::G,
            proto_backend_eval::G,
            ont("at")
        ))
        .unwrap();
    assert_eq!(at.len(), 1);
}

/// Minor 5: 事実の IRI が不正なら、何も書かれない
#[test]
fn propose_is_atomic() {
    let p = Proto::new();
    p.add_record(&ex("r")).unwrap();
    let before = p.store().len().unwrap();
    let r = p.propose(
        &Source {
            record: &ex("r"),
            location: "p.1",
        },
        &ex("a"),
        &[
            Fact {
                s: &ex("x"),
                p: &ont("title"),
                o: Obj::Lit("t"),
            },
            Fact {
                s: "not an iri",
                p: &ont("title"),
                o: Obj::Lit("t"),
            },
        ],
    );
    assert!(matches!(r, Err(Error::Store(_))));
    assert_eq!(p.store().len().unwrap(), before);
}

/// Minor 6: 同じ個体どうしの接続と、根拠のない衝突は拒む
#[test]
fn self_link_and_empty_conflict_basis_are_rejected() {
    let p = Proto::new();
    assert_eq!(
        p.link_propose(&ex("a"), &ex("a"), "根拠", &ex("alice")),
        Err(Error::SelfLink)
    );
    let n = NamedNode::new(ex("t")).unwrap();
    assert_eq!(
        p.conflict_open(&n, "k", &[&ex("a")], ""),
        Err(Error::NoSource)
    );
}
