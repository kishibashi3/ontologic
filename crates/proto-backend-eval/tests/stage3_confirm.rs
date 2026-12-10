mod common;
use common::*;
use oxigraph::model::NamedNode;
use proto_backend_eval::{Error, Proto};

#[test]
fn proposer_cannot_approve_own_proposal() {
    let p = Proto::new();
    let gs = seed(&p);
    // 提案者（llm-a）と同じ主体では確定できず、何も動かない
    assert_eq!(p.confirm(&gs, &ex("llm-a")), Err(Error::SelfApproval));
    assert_eq!(p.version().unwrap(), 0);
    assert_eq!(
        count_confirmed_facts(&p),
        "\"0\"^^<http://www.w3.org/2001/XMLSchema#integer>"
    );
}

#[test]
fn approval_moves_facts_and_advances_version() {
    let p = Proto::new();
    let gs = seed(&p);
    assert_eq!(p.confirm(&gs, &ex("bob")).unwrap(), 1);
    assert_eq!(p.version().unwrap(), 1);
    assert_eq!(
        count_confirmed_facts(&p),
        "\"10\"^^<http://www.w3.org/2001/XMLSchema#integer>"
    );
    // 提案層のグラフは空になり、二重には確定できない
    assert_eq!(count_facts_in(&p, &gs[0]), 0);
    assert_eq!(p.confirm(&gs, &ex("bob")), Err(Error::NotFound));
    // 同じ主体の取り下げは拒む。別の主体なら版が進む
    let g2 = confirmed_of(&p, &gs[0]);
    assert_eq!(
        p.retract(&g2, &ex("bob"), &ex("bob")),
        Err(Error::SelfApproval)
    );
    assert_eq!(p.retract(&g2, &ex("alice"), &ex("bob")).unwrap(), 2);
}

#[test]
fn identity_conflict_is_not_auto_merged() {
    let p = Proto::new();
    let gs = seed(&p);
    p.confirm(&gs, &ex("bob")).unwrap();
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "同名", &ex("alice"))
        .unwrap();
    // 同一性の衝突が開いている間は、link を確定できない
    let c = p
        .conflict_open(
            &l,
            "同一性",
            &[&ex("tanakaA"), &ex("tanakaB")],
            "名前は同じだが所属が違う",
        )
        .unwrap();
    assert_eq!(p.link_confirm(&l, &ex("bob")), Err(Error::OpenConflict));
    assert!(p.identity_map().unwrap().is_empty());
    // 誰が何を根拠に解いたかを記録して解くと、確定できる
    p.conflict_resolve(&c, &ex("bob"), "社員番号が一致")
        .unwrap();
    p.link_confirm(&l, &ex("carol")).unwrap();
    assert_eq!(p.identity_map().unwrap().len(), 2);
}

/// #42: 接続がつなぐ個体を対象にした「同一性」の衝突でも、接続の確定は止まる（設計書 §2.6 (2)）
#[test]
fn identity_conflict_on_an_end_individual_blocks_link_confirm() {
    let p = Proto::new();
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "同名", &ex("alice"))
        .unwrap();
    let c = p
        .conflict_open(
            &NamedNode::new(ex("tanakaB")).unwrap(),
            proto_backend_eval::IDENTITY_KIND,
            &[&ex("tanakaA"), &ex("tanakaB")],
            "同一人物か疑わしい",
        )
        .unwrap();
    assert_eq!(p.link_confirm(&l, &ex("bob")), Err(Error::OpenConflict));
    assert_eq!(p.version().unwrap(), 0);
    p.conflict_resolve(&c, &ex("bob"), "社員番号が一致")
        .unwrap();
    p.link_confirm(&l, &ex("bob")).unwrap();
}

/// #42: 個体の属性の衝突（同一性以外の種別）は、接続の確定を止めない。接続自身への衝突は種別を問わず止める
#[test]
fn attribute_conflict_on_an_individual_does_not_block_link_confirm() {
    let p = Proto::new();
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "同名", &ex("alice"))
        .unwrap();
    p.conflict_open(
        &NamedNode::new(ex("tanakaA")).unwrap(),
        "属性",
        &[&ex("tanakaA")],
        "所属が違う",
    )
    .unwrap();
    // 無関係な個体への同一性の衝突も止めない
    p.conflict_open(
        &NamedNode::new(ex("other")).unwrap(),
        proto_backend_eval::IDENTITY_KIND,
        &[&ex("other")],
        "別件",
    )
    .unwrap();
    p.link_confirm(&l, &ex("bob")).unwrap();

    let l2 = p
        .link_propose(&ex("x"), &ex("y"), "根拠", &ex("alice"))
        .unwrap();
    p.conflict_open(&l2, "属性", &[&ex("x")], "接続自身への衝突は種別を問わない")
        .unwrap();
    assert_eq!(p.link_confirm(&l2, &ex("bob")), Err(Error::OpenConflict));
}
