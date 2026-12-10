mod common;
use common::*;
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
    assert_eq!(p.confirm(&gs, &ex("bob")), Err(Error::NotFound));
    // 同じ主体の取り下げは拒む。別の主体なら版が進む
    let g2 =
        oxigraph::model::NamedNode::new(gs[0].as_str().replacen("/proposal/", "/confirmed/", 1))
            .unwrap();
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
