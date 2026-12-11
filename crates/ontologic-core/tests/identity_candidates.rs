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
            .open_identity_candidates(&NameOptions::default(), None)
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
            .open_identity_candidates(&NameOptions::default(), None)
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
