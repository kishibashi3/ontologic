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
fn plain(s: &str) -> Term {
    Term::Literal(Literal::Plain(s.to_owned()))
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

#[test]
fn the_same_triple_from_two_sources_opens_one_conflict() {
    block_on(async {
        let t = setup().await;
        let (p, m) = (ind("A", "p"), ind("A", "m"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        // 同じ三つ組が出典 2 つで確定している（値域の不適合）
        t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        assert_eq!(t.store.check_types(None).await.unwrap().len(), 2);
        assert_eq!(t.store.open_type_issues().await.unwrap().len(), 1);
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
    });
}

#[test]
fn literal_ranges_and_iri_objects_for_datatype_ranges() {
    block_on(async {
        let t = setup().await;
        let p = ind("A", "p");
        t.typed(&p, PERSON).await;
        t.add(
            &iri("urn:t:note"),
            RANGE,
            Term::Iri(iri("http://www.w3.org/2000/01/rdf-schema#Literal")),
        )
        .await;
        t.add(
            &iri("urn:t:title"),
            RANGE,
            Term::Iri(iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#langString")),
        )
        .await;
        let lang = Term::Literal(Literal::Lang {
            value: "題".into(),
            lang: "ja".into(),
        });
        // rdfs:Literal はどのリテラルも合格。IRI は不適合
        t.add(&p.iri(), "urn:t:note", plain("メモ")).await;
        t.add(&p.iri(), "urn:t:note", lang.clone()).await;
        t.add(&p.iri(), "urn:t:note", Term::Iri(iri("urn:x:y")))
            .await;
        // rdf:langString は言語タグつきだけ合格
        t.add(&p.iri(), "urn:t:title", lang).await;
        t.add(&p.iri(), "urn:t:title", plain("題")).await;
        // xsd のデータ型の値域に IRI の目的語は不適合（不明ではない）
        t.add(&p.iri(), AGE, Term::Iri(iri("urn:x:z"))).await;
        let issues = t.store.check_types(None).await.unwrap();
        let on = |pred: &str| {
            issues
                .iter()
                .filter(|i| i.fact.predicate().as_str() == pred)
                .collect::<Vec<_>>()
        };
        assert_eq!(on("urn:t:note").len(), 1);
        assert!(matches!(on("urn:t:note")[0].fact.object(), Term::Iri(_)));
        assert!(matches!(
            on("urn:t:note")[0].verdict,
            TypeVerdict::Mismatch { .. }
        ));
        assert_eq!(on("urn:t:title").len(), 1);
        assert!(matches!(
            on("urn:t:title")[0].fact.object(),
            Term::Literal(Literal::Plain(_))
        ));
        assert_eq!(on(AGE).len(), 1);
        assert!(matches!(on(AGE)[0].verdict, TypeVerdict::Mismatch { .. }));
    });
}

#[test]
fn subclass_chains_cycles_multiple_ranges_and_later_vocabulary() {
    block_on(async {
        let t = setup().await;
        let (p, o) = (ind("A", "p"), ind("A", "o"));
        // 多段（Chief ⊑ Staff ⊑ Person）と循環（X ⊑ Y ⊑ X）
        t.add(&iri("urn:t:Chief"), SUB, Term::Iri(iri(STAFF))).await;
        t.add(&iri("urn:t:X"), SUB, Term::Iri(iri("urn:t:Y"))).await;
        t.add(&iri("urn:t:Y"), SUB, Term::Iri(iri("urn:t:X"))).await;
        t.typed(&p, "urn:t:Chief").await;
        t.typed(&o, ORG).await;
        t.add(&p.iri(), AFFIL, Term::Iri(o.iri())).await;
        assert!(t.store.check_types(None).await.unwrap().is_empty());
        // 1 つの述語に複数の値域: すべてを満たすこと
        t.add(&iri(AFFIL), RANGE, Term::Iri(iri("urn:t:Registered")))
            .await;
        let r = t.store.check_types(None).await.unwrap();
        assert_eq!(r.len(), 1); // 値域 Registered を満たさない
        assert_eq!(r[0].expected.as_str(), "urn:t:Registered");
        t.typed(&o, "urn:t:X").await; // 循環の上位でも止まる
        let before = t.store.version().await.unwrap();
        t.add(&o.iri(), SUB, Term::Iri(iri("urn:t:unused"))).await;
        // 過去の版では、あとから足した型の事実・語彙を使わない
        t.add(&iri("urn:t:X"), SUB, Term::Iri(iri("urn:t:Registered")))
            .await;
        assert!(t.store.check_types(None).await.unwrap().is_empty());
        assert_eq!(t.store.check_types(Some(before)).await.unwrap().len(), 1);
    });
}

#[test]
fn the_merged_conflict_offers_a_retract_for_every_source() {
    block_on(async {
        let t = setup().await;
        let (p, m) = (ind("A", "p"), ind("A", "m"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        let f1 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let f2 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let ids = t.store.open_type_issues().await.unwrap();
        assert_eq!(ids.len(), 1);
        let c = t
            .store
            .conflicts(ConflictStatus::Open)
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.id == ids[0])
            .unwrap();
        let retracts: Vec<_> = c
            .candidates
            .iter()
            .filter_map(|c| match c {
                Candidate::Retract { key, basis } => Some((key.clone(), basis.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(retracts.len(), 2);
        // 各 Retract の根拠は、その事実自身の出典
        for f in [&f1, &f2] {
            assert!(
                retracts
                    .iter()
                    .any(|(k, b)| *k == f.key() && b == f.source()),
                "事実 {:?} の Retract の根拠が、その事実の出典でない",
                f.source().location().as_str()
            );
        }
        // 根拠の文に、別の出典（2 件目）の記録と位置が入る
        let statement = c
            .basis
            .iter()
            .find_map(|b| match b {
                Basis::Statement(s) => Some(s.clone()),
                _ => None,
            })
            .expect("根拠の文");
        let other = format!(
            "{} {}",
            f2.source().record().as_str(),
            f2.source().location().as_str()
        );
        assert!(
            statement.contains(&format!("同じ事実の別の出典: {other}")),
            "根拠の文に別の出典が無い: {statement}"
        );
    });
}

/// 衝突の `Retract` 候補が指す事実を返す。
fn retract_keys(c: &ontologic_core::backend::Conflict) -> Vec<ontologic_core::model::FactKey> {
    c.candidates
        .iter()
        .filter_map(|c| match c {
            Candidate::Retract { key, .. } => Some(key.clone()),
            _ => None,
        })
        .collect()
}

/// #191 (1): 出典 f1 だけで開いた衝突の後に、同じ三つ組が別の出典 f2 から来たら、f2 も候補に上がる。
#[test]
fn a_later_source_of_an_already_open_issue_is_raised() {
    block_on(async {
        let t = setup().await;
        let (p, m) = (ind("A", "p"), ind("A", "m"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        let f1 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let first = t.store.open_type_issues().await.unwrap();
        assert_eq!(first.len(), 1);
        // 変化が無ければ出し直さない
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
        let f2 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await; // 同じ三つ組、別の出典
        let second = t.store.open_type_issues().await.unwrap();
        assert_eq!(second.len(), 1);
        assert_ne!(first[0], second[0]);
        let q = t.store.conflicts(ConflictStatus::Open).await.unwrap();
        let c1 = q.iter().find(|c| c.id == first[0]).unwrap();
        let c2 = q.iter().find(|c| c.id == second[0]).unwrap();
        assert_eq!(retract_keys(c1), vec![f1.key()]);
        assert_eq!(retract_keys(c2), vec![f2.key()]);
        // 出し直さない
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
    });
}

/// #191 (2): 並んだ候補のうち 1 件だけを取り消して衝突を解いたとき、残った事実は候補に上がる。
/// 取り消さずに閉じたとき（人が「問題なし」とした）は、上がらない。
#[test]
fn the_remaining_fact_is_raised_after_retracting_only_one_candidate() {
    block_on(async {
        let t = setup().await;
        let (p, m) = (ind("A", "p"), ind("A", "m"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        let f1 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let f2 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let ids = t.store.open_type_issues().await.unwrap();
        assert_eq!(ids.len(), 1);
        // f1 だけを取り消し、衝突を解く
        let id = t
            .store
            .propose(
                &t.alice,
                vec![Candidate::Retract {
                    key: f1.key(),
                    basis: f1.source().clone(),
                }],
            )
            .await
            .unwrap();
        t.store.confirm(id, &t.bob).await.unwrap();
        t.store
            .resolve_conflict(
                ids[0],
                &t.bob,
                Resolution {
                    basis: Basis::statement("f1 を取り消した").unwrap(),
                },
            )
            .await
            .unwrap();
        let again = t.store.open_type_issues().await.unwrap();
        assert_eq!(again.len(), 1);
        let q = t.store.conflicts(ConflictStatus::Open).await.unwrap();
        let c = q.iter().find(|c| c.id == again[0]).unwrap();
        assert_eq!(retract_keys(c), vec![f2.key()]);
        // 出し直さない
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
    });
}

/// #206 (4): 後から来た出典の衝突 C2 を、取り消さずに閉じたら、出し直さない。
#[test]
fn a_later_issue_closed_without_retracting_is_not_raised_again() {
    block_on(async {
        let t = setup().await;
        let (p, m) = (ind("A", "p"), ind("A", "m"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        assert_eq!(t.store.open_type_issues().await.unwrap().len(), 1);
        t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let second = t.store.open_type_issues().await.unwrap();
        assert_eq!(second.len(), 1);
        t.store
            .resolve_conflict(
                second[0],
                &t.bob,
                Resolution {
                    basis: Basis::statement("問題なし").unwrap(),
                },
            )
            .await
            .unwrap();
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
    });
}

/// 事実を取り下げる（提案して確定する）。
async fn retract(t: &T, f: &Fact) {
    let id = t
        .store
        .propose(
            &t.alice,
            vec![Candidate::Retract {
                key: f.key(),
                basis: f.source().clone(),
            }],
        )
        .await
        .unwrap();
    t.store.confirm(id, &t.bob).await.unwrap();
}

/// 限界 1（`open_type_issues` の doc comment）: 取り消さずに「問題なし」と閉じた後に、候補の 1 件が
/// 別の理由で取り下げられると、残りが 1 回上がる。この挙動を固定する（#210）。
#[test]
fn limit_1_a_remaining_fact_is_raised_once_after_a_later_retraction() {
    block_on(async {
        let t = setup().await;
        let (p, m) = (ind("A", "p"), ind("A", "m"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        let f1 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let f2 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let ids = t.store.open_type_issues().await.unwrap();
        assert_eq!(ids.len(), 1);
        t.store
            .resolve_conflict(
                ids[0],
                &t.bob,
                Resolution {
                    basis: Basis::statement("問題なし").unwrap(),
                },
            )
            .await
            .unwrap();
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
        retract(&t, &f1).await; // 別の理由で取り下げ
        let again = t.store.open_type_issues().await.unwrap();
        assert_eq!(again.len(), 1);
        let q = t.store.conflicts(ConflictStatus::Open).await.unwrap();
        let c = q.iter().find(|c| c.id == again[0]).unwrap();
        assert_eq!(retract_keys(c), vec![f2.key()]);
        assert!(t.store.open_type_issues().await.unwrap().is_empty()); // 1 回だけ
    });
}

/// 限界 2: 取り下げた事実を同じ出典で足し直すと、古い `Resolved` の衝突がまた受け持ち、その事実は上がらない。
/// この挙動を固定する（#210）。
#[test]
fn limit_2_a_re_added_fact_with_the_same_source_is_not_raised() {
    block_on(async {
        let t = setup().await;
        let (p, m) = (ind("A", "p"), ind("A", "m"));
        t.typed(&p, PERSON).await;
        t.typed(&m, MEETING).await;
        let f1 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let _f2 = t.add(&p.iri(), AFFIL, Term::Iri(m.iri())).await;
        let ids = t.store.open_type_issues().await.unwrap();
        assert_eq!(ids.len(), 1);
        retract(&t, &f1).await;
        t.store
            .resolve_conflict(
                ids[0],
                &t.bob,
                Resolution {
                    basis: Basis::statement("f1 を取り消した").unwrap(),
                },
            )
            .await
            .unwrap();
        assert_eq!(t.store.open_type_issues().await.unwrap().len(), 1); // f2 が上がる
        // f1 を同じ出典で足し直す
        let id = t
            .store
            .propose(&t.alice, vec![Candidate::AddFact(f1.clone())])
            .await
            .unwrap();
        t.store.confirm(id, &t.bob).await.unwrap();
        assert!(
            t.store
                .check_types(None)
                .await
                .unwrap()
                .iter()
                .any(|i| i.fact == f1),
            "足し直した f1 は検算では不適合のまま"
        );
        // 古い Resolved の衝突が f1 を受け持つので、上がらない（限界）
        assert!(t.store.open_type_issues().await.unwrap().is_empty());
    });
}

#[test]
fn a_type_added_after_version_v_is_not_used_when_reading_v() {
    block_on(async {
        let t = setup().await;
        let (p, o) = (ind("A", "p"), ind("A", "o"));
        t.typed(&p, PERSON).await;
        t.add(&p.iri(), AFFIL, Term::Iri(o.iri())).await; // o の型が無い: 不明
        let v = t.store.version().await.unwrap();
        t.typed(&o, ORG).await; // v の後に型を足す
        assert!(t.store.check_types(None).await.unwrap().is_empty());
        let past = t.store.check_types(Some(v)).await.unwrap();
        assert_eq!(past.len(), 1);
        assert_eq!(past[0].verdict, TypeVerdict::Unknown);
    });
}

/// A〜B と B〜C の 2 本の接続を `order` の順に確定し、A〜B〜C をたどって c の型が合うことを確かめる。
fn two_step_chain(order: [(usize, usize); 2]) {
    block_on(async {
        let t = setup().await;
        let (a, b, c, org) = (ind("A", "x"), ind("B", "x"), ind("C", "x"), ind("A", "org"));
        t.typed(&org, ORG).await;
        t.typed(&a, PERSON).await;
        t.add(&c.iri(), AFFIL, Term::Iri(org.iri())).await; // c は型が無い
        assert!(!t.store.check_types(None).await.unwrap().is_empty());
        let nodes = [&a, &b, &c];
        for (x, y) in order {
            let id = t
                .store
                .propose(
                    &t.alice,
                    vec![Candidate::ClaimIdentity {
                        a: nodes[x].clone(),
                        b: nodes[y].clone(),
                        basis: Basis::statement("同じ人").unwrap(),
                    }],
                )
                .await
                .unwrap();
            t.store.confirm(id, &t.bob).await.unwrap();
        }
        // A〜B〜C をたどって c が Person になる
        assert!(t.store.check_types(None).await.unwrap().is_empty());
    });
}

#[test]
fn types_follow_a_two_step_chain_of_confirmed_links() {
    two_step_chain([(0, 1), (1, 2)]); // A〜B → B〜C
}

#[test]
fn types_follow_a_two_step_chain_confirmed_in_the_other_order() {
    // B〜C → A〜B。後から確定した A〜B で、A の型が C へ 2 段で届く（木が星形にならない順。代表は辞書順で決まるので、A が代表になる前提）
    two_step_chain([(1, 2), (0, 1)]);
}
