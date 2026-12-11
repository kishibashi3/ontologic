//! 検算（#12 段 2）の試験: 関数的な述語の矛盾と出典の確かめ。

#![allow(clippy::unwrap_used, reason = "試験。失敗はそのまま試験の失敗")]

use ontologic_core::backend::{ConflictKind, ConflictStatus, NewRecord};
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Basis, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace,
    RecordId, Term,
};
use ontologic_core::record_readers::RecordReaders;
use ontologic_core::records::RecordIndex;
use ontologic_core::{FUNCTIONAL, OxigraphBackend, Resolution, Store};

const P: &str = "urn:test:decidedBy";
const Q: &str = "urn:test:tag";

fn ind(ns: &str, local: &str) -> IndividualId {
    IndividualId::new(Namespace::new(ns).unwrap(), local).unwrap()
}

fn plain(s: &str) -> Term {
    Term::Literal(Literal::Plain(s.to_owned()))
}

struct T {
    store: Store<OxigraphBackend>,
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
    async fn src(&self, loc: &str) -> ontologic_core::model::Source {
        self.store
            .source(&self.rec, Location::new(loc).unwrap())
            .await
            .unwrap()
    }

    async fn add(&self, s: &Iri, p: &str, o: Term, loc: &str) -> Fact {
        let f = Fact::new(s.clone(), Iri::new(p).unwrap(), o, self.src(loc).await);
        self.commit(vec![Candidate::AddFact(f.clone())]).await;
        f
    }

    async fn commit(&self, c: Vec<Candidate>) {
        let id = self.store.propose(&self.alice, c).await.unwrap();
        self.store.confirm(id, &self.bob).await.unwrap();
    }

    async fn functional(&self, p: &str, v: &str, loc: &str) -> Fact {
        self.add(&Iri::new(p).unwrap(), FUNCTIONAL, plain(v), loc)
            .await
    }
}

#[test]
fn only_functional_predicates_contradict_and_only_with_different_objects() {
    block_on(async {
        let t = setup().await;
        let x = ind("A", "x").iri();
        // 関数的でない述語は、目的語が複数あっても矛盾にしない
        t.add(&x, Q, plain("a"), "p1").await;
        t.add(&x, Q, plain("b"), "p2").await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
        // 関数的と宣言されても、"false" は関数的ではない
        t.functional(Q, "false", "p3").await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
        // 関数的と宣言された述語で、同じ目的語を別の出典で 2 回言っても矛盾ではない
        t.functional(P, "true", "p4").await;
        t.add(&x, P, plain("田中"), "p5").await;
        t.add(&x, P, plain("田中"), "p6").await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
        // 食い違う目的語で矛盾
        t.add(&x, P, plain("佐藤"), "p7").await;
        let c = t.store.check_contradictions(None).await.unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].predicate.as_str(), P);
        assert_eq!(c[0].facts.len(), 3);
        // 別の個体の事実とは照合しない
        let y = ind("A", "y").iri();
        t.add(&y, P, plain("鈴木"), "p8").await;
        assert_eq!(t.store.check_contradictions(None).await.unwrap().len(), 1);
    });
}

#[test]
fn retracted_facts_and_past_versions_are_respected() {
    block_on(async {
        let t = setup().await;
        let x = ind("A", "x").iri();
        t.functional(P, "true", "p0").await;
        t.add(&x, P, plain("田中"), "p1").await;
        let v_before = t.store.version().await.unwrap();
        let bad = t.add(&x, P, plain("佐藤"), "p2").await;
        assert_eq!(t.store.check_contradictions(None).await.unwrap().len(), 1);
        // 過去の版では矛盾が無い
        assert!(
            t.store
                .check_contradictions(Some(v_before))
                .await
                .unwrap()
                .is_empty()
        );
        // 取り下げると、数えない
        t.commit(vec![Candidate::Retract {
            key: bad.key(),
            basis: t.src("p3").await,
        }])
        .await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
        // 関数的の宣言を取り下げても、矛盾にならない
        let decl = t.functional(Q, "true", "p4").await;
        t.add(&x, Q, plain("a"), "p5").await;
        t.add(&x, Q, plain("b"), "p6").await;
        assert_eq!(t.store.check_contradictions(None).await.unwrap().len(), 1);
        t.commit(vec![Candidate::Retract {
            key: decl.key(),
            basis: t.src("p7").await,
        }])
        .await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
    });
}

#[test]
fn only_confirmed_links_make_individuals_the_same_for_contradictions() {
    block_on(async {
        let t = setup().await;
        let (a, b) = (ind("A", "1"), ind("B", "1"));
        t.functional(P, "true", "p0").await;
        t.add(&a.iri(), P, plain("田中"), "p1").await;
        t.add(&b.iri(), P, plain("佐藤"), "p2").await;
        // 名前が同じ・別の個体: つながっていないので矛盾にならない
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
        t.commit(vec![Candidate::ClaimIdentity {
            a: a.clone(),
            b: b.clone(),
            basis: Basis::statement("同じ会議の出席者").unwrap(),
        }])
        .await;
        let c = t.store.check_contradictions(None).await.unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].facts.len(), 2);
        let rep = t
            .store
            .identity_view(None)
            .await
            .unwrap()
            .representative(&a);
        assert_eq!(c[0].subject, rep.iri());
    });
}

#[test]
fn contradictions_become_conflicts_once_and_never_change_facts() {
    block_on(async {
        let t = setup().await;
        let x = ind("A", "x").iri();
        t.functional(P, "true", "p0").await;
        t.add(&x, P, plain("田中"), "p1").await;
        t.add(&x, P, plain("佐藤"), "p2").await;
        let before = t
            .store
            .facts(&Default::default(), None)
            .await
            .unwrap()
            .len();
        let ids = t.store.open_contradictions().await.unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(
            t.store
                .facts(&Default::default(), None)
                .await
                .unwrap()
                .len(),
            before
        );
        let q = t.store.conflicts(ConflictStatus::Open).await.unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].kind, ConflictKind::SourceContradiction);
        assert_eq!(q[0].candidates.len(), 2);
        // 2 回目は出さない。解いたあとも出し直さない
        assert!(t.store.open_contradictions().await.unwrap().is_empty());
        t.store
            .resolve_conflict(
                ids[0],
                &t.bob,
                Resolution {
                    basis: Basis::statement("議事録で佐藤と確認").unwrap(),
                },
            )
            .await
            .unwrap();
        assert!(t.store.open_contradictions().await.unwrap().is_empty());
        // 別の食い違いが増えれば、新しい衝突として出る
        t.add(&x, P, plain("鈴木"), "p3").await;
        assert_eq!(t.store.open_contradictions().await.unwrap().len(), 1);
    });
}

#[test]
fn sources_without_an_index_are_unchecked_not_passed() {
    block_on(async {
        let t = setup().await;
        let x = ind("A", "x").iri();
        t.add(&x, Q, plain("a"), "L1").await;
        t.add(&x, Q, plain("b"), "L2").await;
        let r = t.store.check_sources(None, None).await.unwrap();
        assert_eq!(r.checked, 2);
        assert!(r.missing_records.is_empty());
        assert_eq!(r.location_verified, 0);
        assert_eq!(r.location_unchecked, 2); // 合格に数えない
    });
}

#[test]
fn sources_with_an_index_verify_locations_and_flag_missing_ones() {
    block_on(async {
        let t = setup().await;
        let dir = std::env::temp_dir().join(format!("ontologic-verify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "一行目\n二行目\n").unwrap();
        let mut index = RecordIndex::open(":memory:").unwrap();
        let rep = index
            .ingest(&t.store, &dir, &RecordReaders::default())
            .await
            .unwrap();
        let indexed = rep.records[0].id.clone();
        let x = ind("A", "x").iri();
        for (rec, loc, v) in [
            (&indexed, "L1", "ok"),
            (&indexed, "L99", "no-such-line"),
            (&t.rec, "L1", "record-not-indexed"),
        ] {
            let s = t
                .store
                .source(rec, Location::new(loc).unwrap())
                .await
                .unwrap();
            t.commit(vec![Candidate::AddFact(Fact::new(
                x.clone(),
                Iri::new(Q).unwrap(),
                plain(v),
                s,
            ))])
            .await;
        }
        let r = t.store.check_sources(Some(&index), None).await.unwrap();
        assert_eq!(r.checked, 3);
        assert_eq!(r.location_verified, 1);
        assert_eq!(r.missing_locations.len(), 1);
        assert_eq!(r.location_unchecked, 1); // 索引に無い記録は、確かめていない
        assert!(r.missing_records.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn a_contradiction_conflict_does_not_block_confirmations() {
    block_on(async {
        let t = setup().await;
        let x = ind("A", "x").iri();
        t.functional(P, "true", "p0").await;
        let a = t.add(&x, P, plain("田中"), "p1").await;
        t.add(&x, P, plain("佐藤"), "p2").await;
        let ids = t.store.open_contradictions().await.unwrap();
        assert_eq!(ids.len(), 1);
        // 衝突が開いたままでも、事実の取り下げ・追加は確定できる（SourceContradiction は guard を付けない）
        t.commit(vec![Candidate::Retract {
            key: a.key(),
            basis: t.src("p3").await,
        }])
        .await;
        t.add(&x, Q, plain("別の事実"), "p4").await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
        assert_eq!(
            t.store.conflicts(ConflictStatus::Open).await.unwrap().len(),
            1
        );
    });
}

#[test]
fn individual_objects_are_compared_by_representative() {
    block_on(async {
        let t = setup().await;
        let x = ind("A", "x").iri();
        let (bob_a, bob_b) = (ind("A", "bob"), ind("B", "bob"));
        t.functional(P, "true", "p0").await;
        t.add(&x, P, Term::Iri(bob_a.iri()), "p1").await;
        t.add(&x, P, Term::Iri(bob_b.iri()), "p2").await;
        // 名前が同じ別の個体: つながっていないので食い違い
        assert_eq!(t.store.check_contradictions(None).await.unwrap().len(), 1);
        // 人が同一と確定すれば、同じ目的語として矛盾でなくなる
        t.commit(vec![Candidate::ClaimIdentity {
            a: bob_a,
            b: bob_b,
            basis: Basis::statement("同じ人").unwrap(),
        }])
        .await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
    });
}

#[test]
fn same_contradiction_with_more_sources_does_not_reopen_and_new_values_open_a_new_one() {
    block_on(async {
        let t = setup().await;
        let x = ind("A", "x").iri();
        t.functional(P, "true", "p0").await;
        t.add(&x, P, plain("田中"), "p1").await;
        t.add(&x, P, plain("佐藤"), "p2").await;
        let ids = t.store.open_contradictions().await.unwrap();
        assert_eq!(ids.len(), 1);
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
        // 田中に別の出典が増えても、同じ食い違い（述語・主語・目的語の集合が同じ）
        t.add(&x, P, plain("田中"), "p3").await;
        assert!(t.store.open_contradictions().await.unwrap().is_empty());
        // 第三の値で集合が変われば、新しい衝突。古い衝突は閉じない（Resolved のまま）
        t.add(&x, P, plain("鈴木"), "p4").await;
        assert_eq!(t.store.open_contradictions().await.unwrap().len(), 1);
        assert_eq!(
            t.store
                .conflicts(ConflictStatus::Resolved)
                .await
                .unwrap()
                .len(),
            1
        );
    });
}

#[test]
fn a_false_declaration_wins_over_a_true_one_and_only_booleans_declare() {
    block_on(async {
        let t = setup().await;
        let x = ind("A", "x").iri();
        t.functional(P, "true", "p0").await;
        t.add(&x, P, plain("田中"), "p1").await;
        t.add(&x, P, plain("佐藤"), "p2").await;
        assert_eq!(t.store.check_contradictions(None).await.unwrap().len(), 1);
        // "true" を取り下げずに "false" を足すと、関数的としない
        t.functional(P, "false", "p3").await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
        // xsd:boolean 以外の型つき "true" は宣言にならない
        t.add(
            &Iri::new(Q).unwrap(),
            FUNCTIONAL,
            Term::Literal(Literal::Typed {
                value: "true".into(),
                datatype: Iri::new("http://www.w3.org/2001/XMLSchema#integer").unwrap(),
            }),
            "p4",
        )
        .await;
        t.add(&x, Q, plain("a"), "p5").await;
        t.add(&x, Q, plain("b"), "p6").await;
        assert!(t.store.check_contradictions(None).await.unwrap().is_empty());
    });
}

#[test]
fn non_individual_subjects_and_no_record_are_handled() {
    block_on(async {
        let t = setup().await;
        let thing = Iri::new("urn:x:thing").unwrap();
        t.functional(P, "true", "p0").await;
        t.add(&thing, P, plain("a"), "p1").await;
        t.add(&thing, P, Term::NoRecord, "p2").await; // 「記録なし」と値は食い違う
        let c = t.store.check_contradictions(None).await.unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].subject, thing);
        t.store.open_contradictions().await.unwrap();
        let q = t.store.conflicts(ConflictStatus::Open).await.unwrap();
        assert_eq!(
            q[0].target,
            ontologic_core::backend::ConflictTarget::Fact(thing)
        );
    });
}
