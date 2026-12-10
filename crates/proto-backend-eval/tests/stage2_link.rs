mod common;
use common::*;
use proto_backend_eval::{Error, Proto};

#[test]
fn same_name_without_link_stays_separate() {
    let p = Proto::new();
    seed(&p);
    // 名前は同じ「田中」だが、link が無ければ同一視しない
    assert!(p.identity_map().unwrap().is_empty());
}

#[test]
fn link_merges_only_when_confirmed_and_revocation_restores() {
    let p = Proto::new();
    seed(&p);
    let l = p
        .link_propose(
            &ex("tanakaA"),
            &ex("tanakaB"),
            "minutes-a p.1 と minutes-b p.2 が同じ社員番号を書いている",
            &ex("alice"),
        )
        .unwrap();
    // 提案のままでは断面に効かない
    assert!(p.identity_map().unwrap().is_empty());
    p.link_confirm(&l, &ex("bob")).unwrap();
    let m = p.identity_map().unwrap();
    assert_eq!(m[&ex("tanakaA")], ex("tanakaA"));
    assert_eq!(m[&ex("tanakaB")], ex("tanakaA"));
    // 取り消すと戻る。link は消えず、取り消しの根拠が残る
    p.link_revoke(&l, &ex("bob"), "社員番号の誤記だった")
        .unwrap();
    assert!(p.identity_map().unwrap().is_empty());
    let rows = p
        .select(&format!(
            "SELECT ?b WHERE {{ GRAPH <{}meta> {{ {l} <{}> ?b }} }}",
            proto_backend_eval::G,
            ont("revokeBasis")
        ))
        .unwrap();
    assert_eq!(rows.len(), 1);
}

#[test]
fn link_needs_basis_and_never_uses_same_as() {
    let p = Proto::new();
    seed(&p);
    assert_eq!(
        p.link_propose(&ex("tanakaA"), &ex("tanakaB"), "", &ex("alice")),
        Err(Error::NoSource)
    );
    let l = p
        .link_propose(&ex("tanakaA"), &ex("tanakaB"), "根拠", &ex("alice"))
        .unwrap();
    p.link_confirm(&l, &ex("bob")).unwrap();
    // owl:sameAs の事実はどこにも作られない
    let n = p
        .select("SELECT ?s WHERE { GRAPH ?g { ?s <http://www.w3.org/2002/07/owl#sameAs> ?o } }")
        .unwrap();
    assert!(n.is_empty());
}
