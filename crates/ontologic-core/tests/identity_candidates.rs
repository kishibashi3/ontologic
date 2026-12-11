//! 名寄せの候補生成（#12 段 1）の試験。名前が同じでも接続は作られず、候補は取りこぼされない。

#![allow(clippy::unwrap_used, reason = "試験。失敗はそのまま試験の失敗")]

use ontologic_core::backend::{ConflictKind, ConflictStatus, LinkFilter, NewRecord};
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Basis, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace,
    RecordId, Term,
};
use ontologic_core::{NameOptions, Store, name_key};

const LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";

fn ind(ns: &str, local: &str) -> IndividualId {
    IndividualId::new(Namespace::new(ns).unwrap(), local).unwrap()
}

struct T {
    store: Store<ontologic_core::OxigraphBackend>,
    alice: Actor,
    bob: Approver,
    rec: RecordId,
}

async fn setup() -> T {
    let store = Store::in_memory().unwrap();
    let rec = store
        .register_record(NewRecord {
            body: b"x".to_vec(),
            origin: "test/r".into(),
            content_hash: "h".into(),
        })
        .await
        .unwrap();
    T {
        store,
        alice: Actor::agent("alice").unwrap(),
        bob: Approver::human(Actor::human("bob").unwrap()).unwrap(),
        rec,
    }
}

impl T {
    async fn name(&self, who: &IndividualId, label: &str, loc: &str) {
        let src = self
            .store
            .source(&self.rec, Location::new(loc).unwrap())
            .await
            .unwrap();
        let f = Fact::new(
            who.iri(),
            Iri::new(LABEL).unwrap(),
            Term::Literal(Literal::Plain(label.to_owned())),
            src,
        );
        let id = self
            .store
            .propose(&self.alice, vec![Candidate::AddFact(f)])
            .await
            .unwrap();
        self.store.confirm(id, &self.bob).await.unwrap();
    }
}

#[test]
fn same_name_makes_a_candidate_but_never_a_link() {
    block_on(async {
        let t = setup().await;
        let a = ind("A部", "u1");
        let b = ind("B部", "u2");
        t.name(&a, "田中", "p1").await;
        t.name(&b, "田中", "p2").await;
        let c = t
            .store
            .identity_candidates(&NameOptions::default(), None)
            .await
            .unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!((c[0].a.clone(), c[0].b.clone()), (a.clone(), b.clone()));
        let ids = t
            .store
            .open_identity_candidates(&NameOptions::default())
            .await
            .unwrap();
        assert_eq!(ids.len(), 1);
        // 接続は作られず、読み取りでは別の個体のまま
        let links = t
            .store
            .links(
                LinkFilter {
                    individual: None,
                    include_revoked: true,
                },
                None,
            )
            .await
            .unwrap();
        assert!(links.is_empty());
        assert!(!t.store.identity_view(None).await.unwrap().same(&a, &b));
        let q = t.store.conflicts(ConflictStatus::Open).await.unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].kind, ConflictKind::Identity);
        assert!(matches!(
            q[0].candidates[0],
            Candidate::ClaimIdentity { .. }
        ));
        // 2 回目は同じ組を出し直さない
        let again = t
            .store
            .open_identity_candidates(&NameOptions::default())
            .await
            .unwrap();
        assert!(again.is_empty());
    });
}

#[test]
fn candidates_equal_the_brute_force_over_all_pairs() {
    block_on(async {
        let t = setup().await;
        // 表記ゆれ（全角・大小・空白）を含む。同名が 3 個体ある名前もある
        let names = [
            ("A", "1", "田中"),
            ("B", "1", "田中"),
            ("C", "1", "田中"),
            ("A", "2", "Ｔａｎａｋａ  Taro"),
            ("B", "2", "tanaka taro"),
            ("A", "3", "佐藤"),
            ("A", "4", "鈴木"),
        ];
        for (i, (ns, l, n)) in names.iter().enumerate() {
            t.name(&ind(ns, l), n, &format!("p{i}")).await;
        }
        let got: Vec<(IndividualId, IndividualId)> = t
            .store
            .identity_candidates(&NameOptions::default(), None)
            .await
            .unwrap()
            .into_iter()
            .map(|c| (c.a, c.b))
            .collect();
        let mut want = vec![];
        for i in 0..names.len() {
            for j in i + 1..names.len() {
                if name_key(names[i].2) == name_key(names[j].2) {
                    let (x, y) = (ind(names[i].0, names[i].1), ind(names[j].0, names[j].1));
                    want.push(if x <= y { (x, y) } else { (y, x) });
                }
            }
        }
        want.sort();
        assert_eq!(got, want);
        assert_eq!(got.len(), 4); // 田中の 3 組 + Tanaka Taro の 1 組
    });
}

#[test]
fn connected_pairs_are_not_candidates_and_revoked_ones_are_flagged() {
    block_on(async {
        let t = setup().await;
        let a = ind("A", "1");
        let b = ind("B", "1");
        t.name(&a, "田中", "p1").await;
        t.name(&b, "田中", "p2").await;
        let id = t
            .store
            .propose(
                &t.alice,
                vec![Candidate::ClaimIdentity {
                    a: a.clone(),
                    b: b.clone(),
                    basis: Basis::statement("同じ会議の出席者").unwrap(),
                }],
            )
            .await
            .unwrap();
        t.store.confirm(id, &t.bob).await.unwrap();
        let o = NameOptions::default();
        assert!(
            t.store
                .identity_candidates(&o, None)
                .await
                .unwrap()
                .is_empty()
        );
        // 取り消すと再び候補になり、過去に取り消されたと分かる
        let link = t.store.links(LinkFilter::default(), None).await.unwrap()[0].id;
        let id = t
            .store
            .propose(
                &t.alice,
                vec![Candidate::RevokeIdentity {
                    link,
                    basis: Basis::statement("別人と分かった").unwrap(),
                }],
            )
            .await
            .unwrap();
        t.store.confirm(id, &t.bob).await.unwrap();
        let c = t.store.identity_candidates(&o, None).await.unwrap();
        assert_eq!(c.len(), 1);
        assert!(c[0].previously_revoked);
    });
}

#[test]
fn non_name_literals_and_individual_less_subjects_are_ignored() {
    block_on(async {
        let t = setup().await;
        // 個体でない主語（語彙の項目）が同じ label を持っても、候補にならない
        let src = t
            .store
            .source(&t.rec, Location::new("p1").unwrap())
            .await
            .unwrap();
        for s in ["urn:x:a", "urn:x:b"] {
            let f = Fact::new(
                Iri::new(s).unwrap(),
                Iri::new(LABEL).unwrap(),
                Term::Literal(Literal::Plain("人".into())),
                src.clone(),
            );
            let id = t
                .store
                .propose(&t.alice, vec![Candidate::AddFact(f)])
                .await
                .unwrap();
            t.store.confirm(id, &t.bob).await.unwrap();
        }
        assert!(
            t.store
                .identity_candidates(&NameOptions::default(), None)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(name_key("   "), None);
    });
}

impl T {
    async fn fact(&self, who: &IndividualId, pred: &str, o: Term, loc: &str) {
        let src = self
            .store
            .source(&self.rec, Location::new(loc).unwrap())
            .await
            .unwrap();
        let f = Fact::new(who.iri(), Iri::new(pred).unwrap(), o, src);
        let id = self
            .store
            .propose(&self.alice, vec![Candidate::AddFact(f)])
            .await
            .unwrap();
        self.store.confirm(id, &self.bob).await.unwrap();
    }

    async fn claim(&self, a: &IndividualId, b: &IndividualId, why: &str) {
        let id = self
            .store
            .propose(
                &self.alice,
                vec![Candidate::ClaimIdentity {
                    a: a.clone(),
                    b: b.clone(),
                    basis: Basis::statement(why).unwrap(),
                }],
            )
            .await
            .unwrap();
        self.store.confirm(id, &self.bob).await.unwrap();
    }
}

fn plain(s: &str) -> Term {
    Term::Literal(Literal::Plain(s.to_owned()))
}

#[test]
fn several_names_and_predicates_make_one_pair_with_all_shared_names() {
    block_on(async {
        let t = setup().await;
        let alt = "urn:test:altName";
        let a = ind("A", "1");
        let b = ind("B", "1");
        t.name(&a, "田中太郎", "p1").await;
        t.fact(&a, alt, plain("Taro Tanaka"), "p2").await;
        t.name(&b, "TARO  tanaka", "p3").await;
        t.name(&b, "田中太郎", "p4").await;
        // alt を名前の述語に入れなければ、田中太郎の 1 件だけが共有される
        let one = t
            .store
            .identity_candidates(&NameOptions::default(), None)
            .await
            .unwrap();
        assert_eq!((one.len(), one[0].shared.len()), (1, 1)); // 田中太郎だけ（a の alt は読まない）
        let opts = NameOptions {
            name_predicates: vec![Iri::new(LABEL).unwrap(), Iri::new(alt).unwrap()],
        };
        let c = t.store.identity_candidates(&opts, None).await.unwrap();
        assert_eq!(c.len(), 1);
        let keys: Vec<&str> = c[0].shared.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, vec!["taro tanaka", "田中太郎"]);
    });
}

#[test]
fn only_string_literals_count_as_names() {
    block_on(async {
        let t = setup().await;
        let (a, b, c) = (ind("A", "1"), ind("B", "1"), ind("C", "1"));
        t.fact(
            &a,
            LABEL,
            Term::Literal(Literal::Lang {
                value: "田中".into(),
                lang: "ja".into(),
            }),
            "p1",
        )
        .await;
        t.fact(
            &b,
            LABEL,
            Term::Literal(Literal::Typed {
                value: "田中".into(),
                datatype: Iri::new("http://www.w3.org/2001/XMLSchema#string").unwrap(),
            }),
            "p2",
        )
        .await;
        t.fact(&c, LABEL, Term::Iri(Iri::new("田中").unwrap()), "p3")
            .await;
        let got = t
            .store
            .identity_candidates(&NameOptions::default(), None)
            .await
            .unwrap();
        assert_eq!(got.len(), 1); // Lang と Typed は名前、IRI の目的語は名前でない
        assert_eq!((got[0].a.clone(), got[0].b.clone()), (a, b));
    });
}

#[test]
fn past_version_reads_the_past_and_transitive_pairs_are_handled() {
    block_on(async {
        let t = setup().await;
        let (a, b, c) = (ind("A", "1"), ind("B", "1"), ind("C", "1"));
        t.name(&a, "田中", "p1").await;
        t.name(&b, "田中", "p2").await;
        let v2 = t.store.version().await.unwrap();
        t.name(&c, "田中", "p3").await;
        let o = NameOptions::default();
        assert_eq!(
            t.store
                .identity_candidates(&o, Some(v2))
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            t.store.identity_candidates(&o, None).await.unwrap().len(),
            3
        );
        // A〜B をつなぐと (A,B) は除かれ、(A,C)・(B,C) は残る（代表ごとにはまとめない）
        t.claim(&a, &b, "同じ会議の出席者").await;
        let got: Vec<_> = t
            .store
            .identity_candidates(&o, None)
            .await
            .unwrap()
            .into_iter()
            .map(|x| (x.a, x.b))
            .collect();
        assert_eq!(got, vec![(a.clone(), c.clone()), (b.clone(), c.clone())]);
    });
}

#[test]
fn resolved_conflicts_are_not_reopened_and_resolution_then_claim_works() {
    block_on(async {
        let t = setup().await;
        let (a, b) = (ind("A", "1"), ind("B", "1"));
        t.name(&a, "田中", "p1").await;
        t.name(&b, "田中", "p2").await;
        let o = NameOptions::default();
        let ids = t.store.open_identity_candidates(&o).await.unwrap();
        assert_eq!(ids.len(), 1);
        // 衝突が開いている間は、a の同一性の確定が止まる（#42 の guard）
        let p = t
            .store
            .propose(
                &t.alice,
                vec![Candidate::ClaimIdentity {
                    a: a.clone(),
                    b: b.clone(),
                    basis: Basis::statement("同じ会議の出席者").unwrap(),
                }],
            )
            .await
            .unwrap();
        assert!(t.store.confirm(p, &t.bob).await.is_err());
        // 人が衝突を解いて（判断と根拠を残して）から、提案・確定する
        t.store
            .resolve_conflict(
                ids[0],
                &t.bob,
                ontologic_core::Resolution {
                    basis: Basis::statement("議事録 p.3 の出席者表で同一と確認").unwrap(),
                },
            )
            .await
            .unwrap();
        t.store.confirm(p, &t.bob).await.unwrap();
        assert!(t.store.identity_view(None).await.unwrap().same(&a, &b));
        // 取り消して候補に戻っても、解かれた衝突は黙って開き直さない
        let link = t.store.links(LinkFilter::default(), None).await.unwrap()[0].id;
        let r = t
            .store
            .propose(
                &t.alice,
                vec![Candidate::RevokeIdentity {
                    link,
                    basis: Basis::statement("別人と分かった").unwrap(),
                }],
            )
            .await
            .unwrap();
        t.store.confirm(r, &t.bob).await.unwrap();
        assert_eq!(
            t.store.identity_candidates(&o, None).await.unwrap().len(),
            1
        );
        assert!(
            t.store
                .open_identity_candidates(&o)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            t.store
                .conflicts(ConflictStatus::Open)
                .await
                .unwrap()
                .is_empty()
        );
    });
}

#[test]
fn revoked_pair_outside_the_queue_is_flagged_in_the_conflict_basis_and_order_is_ignored() {
    block_on(async {
        let t = setup().await;
        let (a, b) = (ind("A", "1"), ind("B", "1"));
        t.name(&a, "田中", "p1").await;
        t.name(&b, "田中", "p2").await;
        t.claim(&a, &b, "同じ会議の出席者").await;
        let link = t.store.links(LinkFilter::default(), None).await.unwrap()[0].id;
        let r = t
            .store
            .propose(
                &t.alice,
                vec![Candidate::RevokeIdentity {
                    link,
                    basis: Basis::statement("別人と分かった").unwrap(),
                }],
            )
            .await
            .unwrap();
        t.store.confirm(r, &t.bob).await.unwrap();
        let o = NameOptions::default();
        let ids = t.store.open_identity_candidates(&o).await.unwrap();
        assert_eq!(ids.len(), 1);
        let q = t.store.conflicts(ConflictStatus::Open).await.unwrap();
        assert!(
            q[0].basis
                .iter()
                .any(|b| matches!(b, Basis::Statement(s) if s.contains("取り消されている")))
        );
        // 既存の衝突の組が (b, a) の順で入っていても、同じ組として照合される
        let t2 = setup().await;
        t2.name(&a, "田中", "p1").await;
        t2.name(&b, "田中", "p2").await;
        t2.store
            .open_conflict(ontologic_core::backend::NewConflict {
                target: ontologic_core::backend::ConflictTarget::Individual(b.clone()),
                kind: ConflictKind::Identity,
                candidates: vec![Candidate::ClaimIdentity {
                    a: b.clone(),
                    b: a.clone(),
                    basis: Basis::statement("手で出した").unwrap(),
                }],
                basis: vec![Basis::statement("手で出した").unwrap()],
            })
            .await
            .unwrap();
        assert!(
            t2.store
                .open_identity_candidates(&o)
                .await
                .unwrap()
                .is_empty()
        );
    });
}
