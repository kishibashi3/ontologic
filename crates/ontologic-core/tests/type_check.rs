//! 型の適合の検算（#12 段 3）の試験。

#![allow(clippy::unwrap_used, reason = "試験。失敗はそのまま試験の失敗")]

use ontologic_core::backend::{ConflictKind, ConflictStatus, NewRecord};
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Basis, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace,
    RecordId, Term,
};
use ontologic_core::{OxigraphBackend, Resolution, Side, Store, TypeVerdict};

const TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const DOMAIN: &str = "http://www.w3.org/2000/01/rdf-schema#domain";
const RANGE: &str = "http://www.w3.org/2000/01/rdf-schema#range";
const SUB: &str = "http://www.w3.org/2000/01/rdf-schema#subClassOf";
const PERSON: &str = "urn:t:Person";
const STAFF: &str = "urn:t:Staff";
const ORG: &str = "urn:t:Org";
const MEETING: &str = "urn:t:Meeting";
const AFFIL: &str = "urn:t:affiliatedWith";
const AGE: &str = "urn:t:age";

fn ind(ns: &str, l: &str) -> IndividualId {
    IndividualId::new(Namespace::new(ns).unwrap(), l).unwrap()
}
fn iri(s: &str) -> Iri {
    Iri::new(s).unwrap()
}

struct T {
    store: Store<OxigraphBackend>,
    alice: Actor,
    bob: Approver,
    rec: RecordId,
    n: std::cell::Cell<u32>,
}

async fn setup() -> T {
    let store = Store::in_memory().unwrap();
    let rec = store
        .register_record(NewRecord {
            body: b"x".to_vec(),
            origin: "t".into(),
            content_hash: "h".into(),
        })
        .await
        .unwrap();
    let t = T {
        store,
        alice: Actor::agent("alice").unwrap(),
        bob: Approver::human(Actor::human("bob").unwrap()).unwrap(),
        rec,
        n: std::cell::Cell::new(0),
    };
    // 語彙: affiliatedWith は Person から Org へ。age の値域は xsd:integer。Staff ⊑ Person
    t.add(&iri(AFFIL), DOMAIN, Term::Iri(iri(PERSON))).await;
    t.add(&iri(AFFIL), RANGE, Term::Iri(iri(ORG))).await;
    t.add(
        &iri(AGE),
        RANGE,
        Term::Iri(iri("http://www.w3.org/2001/XMLSchema#integer")),
    )
    .await;
    t.add(&iri(STAFF), SUB, Term::Iri(iri(PERSON))).await;
    t
}

impl T {
    async fn add(&self, s: &Iri, p: &str, o: Term) -> Fact {
        self.n.set(self.n.get() + 1);
        let src = self
            .store
            .source(
                &self.rec,
                Location::new(format!("p{}", self.n.get())).unwrap(),
            )
            .await
            .unwrap();
        let f = Fact::new(s.clone(), iri(p), o, src);
        let id = self
            .store
            .propose(&self.alice, vec![Candidate::AddFact(f.clone())])
            .await
            .unwrap();
        self.store.confirm(id, &self.bob).await.unwrap();
        f
    }
    async fn typed(&self, who: &IndividualId, class: &str) {
        self.add(&who.iri(), TYPE, Term::Iri(iri(class))).await;
    }
}

#[test]
fn matching_types_pass_and_subclasses_count() {
    block_on(async {
        let t = setup().await;
        let (p, o) = (ind("A", "p"), ind("A", "o"));
        t.typed(&p, STAFF).await; // Staff ⊑ Person
        t.typed(&o, ORG).await;
        t.add(&p.iri(), AFFIL, Term::Iri(o.iri())).await;
        assert!(t.store.check_types(None).await.unwrap().is_empty());
    });
}

#[test]
fn mismatch_unknown_and_literal_range_are_told_apart() {
    block_on(async {
        let t = setup().await;
        let (p, m, u) = (ind("A", "p"), ind("A", "m"), ind("A", "u"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        // 値域違反: 目的語が Meeting
        t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        // 定義域違反: 主語が Meeting
        t.add(&m.iri(), AFFIL, Term::Iri(iri("urn:x:none"))).await;
        // 型の事実が無い個体: 不明（不適合ではない）
        t.add(&u.iri(), AFFIL, Term::Iri(m.iri())).await;
        let issues = t.store.check_types(None).await.unwrap();
        let find = |side: Side, subj: &IndividualId| {
            issues
                .iter()
                .filter(|i| i.side == side && *i.fact.subject() == subj.iri())
                .collect::<Vec<_>>()
        };
        assert!(matches!(
            find(Side::Range, &p)[0].verdict,
            TypeVerdict::Mismatch { .. }
        ));
        assert!(matches!(
            find(Side::Domain, &m)[0].verdict,
            TypeVerdict::Mismatch { .. }
        ));
        assert_eq!(find(Side::Domain, &u)[0].verdict, TypeVerdict::Unknown);
        // 目的語が個体でない IRI（型の事実なし）は不明
        assert_eq!(find(Side::Range, &m)[0].verdict, TypeVerdict::Unknown);
        // データ型の値域: xsd:integer
        t.add(
            &p.iri(),
            AGE,
            Term::Literal(Literal::Typed {
                value: "30".into(),
                datatype: iri("http://www.w3.org/2001/XMLSchema#integer"),
            }),
        )
        .await;
        t.add(&p.iri(), AGE, Term::Literal(Literal::Plain("三十".into())))
            .await;
        t.add(&p.iri(), AGE, Term::NoRecord).await; // 記録なしは見ない
        let age: Vec<_> = t
            .store
            .check_types(None)
            .await
            .unwrap()
            .into_iter()
            .filter(|i| i.fact.predicate().as_str() == AGE)
            .collect();
        assert_eq!(age.len(), 1);
        assert!(matches!(age[0].verdict, TypeVerdict::Mismatch { .. }));
        // クラスの値域にリテラルは不適合
        t.add(&p.iri(), AFFIL, Term::Literal(Literal::Plain("X社".into())))
            .await;
        assert!(t.store.check_types(None).await.unwrap().iter().any(|i| {
            i.side == Side::Range
                && matches!(&i.fact.object(), Term::Literal(_))
                && i.fact.predicate().as_str() == AFFIL
        }));
    });
}

#[test]
fn types_follow_confirmed_links_only() {
    block_on(async {
        let t = setup().await;
        let (a, b, org) = (ind("A", "x"), ind("B", "x"), ind("A", "org"));
        t.typed(&org, ORG).await;
        t.typed(&a, PERSON).await;
        // b は型の事実が無い。名前が同じでも別の個体なので不明
        t.add(&b.iri(), AFFIL, Term::Iri(org.iri())).await;
        let before = t.store.check_types(None).await.unwrap();
        assert!(before.iter().any(|i| i.verdict == TypeVerdict::Unknown));
        // 人が同一と確定すると、a の型を使える
        let id = t
            .store
            .propose(
                &t.alice,
                vec![Candidate::ClaimIdentity {
                    a: a.clone(),
                    b: b.clone(),
                    basis: Basis::statement("同じ人").unwrap(),
                }],
            )
            .await
            .unwrap();
        t.store.confirm(id, &t.bob).await.unwrap();
        assert!(t.store.check_types(None).await.unwrap().is_empty());
    });
}

#[test]
fn issues_become_conflicts_once_and_never_block_or_change_facts() {
    block_on(async {
        let t = setup().await;
        let (p, m, u) = (ind("A", "p"), ind("A", "m"), ind("A", "u"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await; // 値域の不適合
        t.add(&u.iri(), AFFIL, Term::Iri(m.iri())).await; // 主語が不明、値域も不適合
        let n_facts = t
            .store
            .facts(&Default::default(), None)
            .await
            .unwrap()
            .len();
        let ids = t.store.open_type_issues().await.unwrap();
        assert_eq!(ids.len(), 3); // (p 値域) と (u 定義域 不明) と (u 値域 不適合)
        assert_eq!(
            t.store
                .facts(&Default::default(), None)
                .await
                .unwrap()
                .len(),
            n_facts
        );
        let q = t.store.conflicts(ConflictStatus::Open).await.unwrap();
        assert_eq!(
            q.iter()
                .filter(|c| c.kind == ConflictKind::TypeMismatch)
                .count(),
            2
        );
        assert_eq!(
            q.iter()
                .filter(|c| matches!(&c.kind, ConflictKind::Other(s) if s == "型が不明"))
                .count(),
            1
        );
        // 2 回目は出さない。解いたあとも出し直さない
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
        t.store
            .resolve_conflict(
                ids[0],
                &t.bob,
                Resolution {
                    basis: Basis::statement("確認した").unwrap(),
                },
            )
            .await
            .unwrap();
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
        // 開いたままでも、確定は止まらない
        t.typed(&u, PERSON).await;
        // 型が付けば u の定義域の不明は消える
        let still = t.store.check_types(None).await.unwrap();
        assert!(!still.iter().any(|i| i.verdict == TypeVerdict::Unknown));
    });
}

#[test]
fn past_versions_and_no_vocabulary_are_handled() {
    block_on(async {
        let t = setup().await;
        let (p, o) = (ind("A", "p"), ind("A", "o"));
        t.typed(&p, PERSON).await;
        let v = t.store.version().await.unwrap();
        t.add(&p.iri(), AFFIL, Term::Iri(o.iri())).await; // o の型が無い: 不明
        assert_eq!(t.store.check_types(None).await.unwrap().len(), 1);
        assert!(t.store.check_types(Some(v)).await.unwrap().is_empty());
        // 語彙の無いストアは何も出さない
        let bare = Store::in_memory().unwrap();
        assert!(bare.check_types(None).await.unwrap().is_empty());
    });
}

#[test]
fn the_report_counts_unknown_apart_from_passed_and_mismatched() {
    block_on(async {
        let t = setup().await;
        let (p, o, m, u) = (ind("A", "p"), ind("A", "o"), ind("A", "m"), ind("A", "u"));
        t.typed(&p, PERSON).await;
        t.typed(&o, ORG).await;
        t.typed(&m, MEETING).await;
        t.add(&p.iri(), AFFIL, Term::Iri(o.iri())).await; // 定義域・値域とも合格（2 件）
        t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await; // 定義域は合格、値域は不適合
        t.add(&u.iri(), AFFIL, Term::Iri(o.iri())).await; // 定義域は不明、値域は合格
        t.add(&p.iri(), AGE, Term::NoRecord).await; // 照合しない
        let r = t.store.type_report(None).await.unwrap();
        assert_eq!((r.checked, r.passed, r.mismatched, r.unknown), (6, 4, 1, 1));
        assert_eq!(r.checked, r.passed + r.mismatched + r.unknown);
        assert_eq!(r.issues.len(), 2);
        assert_eq!(t.store.check_types(None).await.unwrap(), r.issues);
        // 語彙の無いストアは全部 0
        let bare = Store::in_memory().unwrap();
        assert_eq!(bare.type_report(None).await.unwrap().checked, 0);
    });
}
