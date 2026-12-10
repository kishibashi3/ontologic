//! バックエンドの適合試験（`docs/library-api.md` §7.4）。
//!
//! 特定のバックエンドに依らない関数として書く。`conformance(|| MyBackend::new())` で、`Backend` の契約
//! 1〜9 と、`Store` が担保する不変条件（出典・分離・人の確認・衝突）を確かめる。同じ関数に、別のバックエンド
//! （SQLite のアダプタなど）をそのまま通す。失敗は `panic!` で示す。

use std::fmt::Debug;

use crate::backend::{Backend, ChangeSet};
use crate::error::{BackendError, Error};
use crate::model::{
    ChangeKind, ConflictKind, ConflictStatus, ConflictTarget, FactQuery, LinkFilter, NewConflict,
    NewRecord, ProposalState, Resolution, Timestamp,
};
use crate::store::{ConflictPolicy, PolicyOutcome, Store};
use crate::types::{
    Actor, ActorId, Approver, Basis, Candidate, Fact, IndividualId, Iri, Literal, Location,
    Namespace, ProposalId, RecordId, Term, TypeChange, TypeId, VersionNo,
};

fn must<T, E: Debug>(r: Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("成功するはずが失敗: {e:?}"),
    }
}

fn is_err<T: Debug>(r: Result<T, Error>, want: &Error) {
    match r {
        Err(e) if e == *want => {}
        other => panic!("{want:?} を期待したが {other:?}"),
    }
}

struct Ctx {
    store: Store,
    alice: Actor,
    bob: Actor,
}

impl Ctx {
    fn new(store: Store) -> Ctx {
        let c = Ctx {
            store,
            alice: Actor::agent("alice"),
            bob: Actor::human("bob"),
        };
        for r in ["r1", "r2"] {
            must(c.store.register_record(NewRecord {
                id: RecordId(r.into()),
                content: format!("原文 {r}").into_bytes(),
                origin: format!("test/{r}"),
                registered_at: Timestamp(0),
            }));
        }
        c
    }

    fn approver(&self) -> Approver {
        must(Approver::human(self.bob.clone()))
    }

    fn src(&self, rec: &str, loc: &str) -> crate::types::Source {
        must(self.store.source(&RecordId(rec.into()), Location(loc.into())))
    }

    fn ind(&self, ns: &str, local: &str) -> IndividualId {
        must(IndividualId::new(must(Namespace::new(ns)), local))
    }

    fn fact(&self, s: &IndividualId, p: &str, o: &str, loc: &str) -> Fact {
        Fact::new(
            s.iri(),
            Iri::new(format!("urn:test:{p}")),
            Term::Literal(Literal::plain(o)),
            self.src("r1", loc),
        )
    }

    fn propose_confirm(&self, cands: Vec<Candidate>) -> crate::model::Change {
        let id = must(self.store.propose(&self.alice, cands));
        must(self.store.confirm(id, &self.approver()))
    }

    fn all_facts(&self, at: Option<VersionNo>) -> usize {
        must(self.store.facts(&FactQuery::default(), at)).len()
    }
}

/// 適合試験のすべて。`make` は空のバックエンドを返す。
pub fn conformance<B: Backend + 'static>(make: impl Fn() -> B) {
    let new = || Ctx::new(Store::with_backend(Box::new(make())));
    source_is_required(&new());
    proposal_and_confirmation_are_separate(&new());
    proposer_and_approver_are_separate(&new());
    facts_are_versioned_and_past_reads_are_stable(&new());
    retract_and_duplicate_rules(&new());
    type_change_has_source_and_version(&new());
    identity_is_a_revocable_link_with_basis(&new());
    revoke_keeps_proposer(&new());
    open_identity_conflict_blocks_link_on_individual(&new());
    conflict_on_link_blocks_revoke(&new());
    conflict_policy_rules(&make);
    conflict_follows_its_proposal(&make);
    proposal_transitions_are_exclusive(&new());
    apply_contracts(&new());
    concurrent_confirms_keep_one_active_row(&make);
}

fn source_is_required(c: &Ctx) {
    // 未登録の記録を指す出典は発行されない（出典のない事実は作れない）
    is_err(
        c.store.source(&RecordId("none".into()), Location("p.1".into())),
        &Error::UnknownRecord(RecordId("none".into())),
    );
    // 「記録なし」の事実にも出典が要る
    let a = c.ind("A", "tanaka");
    let f = Fact::new(
        a.iri(),
        Iri::new("urn:test:assignee"),
        Term::NoRecord,
        c.src("r1", "p.1"),
    );
    c.propose_confirm(vec![Candidate::AddFact(f)]);
    let rows = must(c.store.facts(&FactQuery::default(), None));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].fact.object(), &Term::NoRecord);
    assert_eq!(rows[0].fact.source().record(), &RecordId("r1".into()));
}

fn proposal_and_confirmation_are_separate(c: &Ctx) {
    let a = c.ind("A", "tanaka");
    let id = must(c.store.propose(
        &c.alice,
        vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1"))],
    ));
    // 提案層の事実は確定層に現れない
    assert_eq!(c.all_facts(None), 0);
    assert_eq!(must(c.store.version()), VersionNo(0));
    assert_eq!(must(c.store.proposals(ProposalState::Open)).len(), 1);
    let ch = must(c.store.confirm(id, &c.approver()));
    assert_eq!(ch.version, VersionNo(1));
    assert_eq!(c.all_facts(None), 1);
    assert_eq!(must(c.store.proposals(ProposalState::Open)).len(), 0);
    assert_eq!(must(c.store.proposals(ProposalState::Confirmed)).len(), 1);
    // 確定した提案は再び確定できない
    is_err(c.store.confirm(id, &c.approver()), &Error::ProposalNotOpen(id));
    assert_eq!(must(c.store.version()), VersionNo(1));
}

fn proposer_and_approver_are_separate(c: &Ctx) {
    let a = c.ind("A", "tanaka");
    // 人が提案し、同じ人が承認することはできない
    let id = must(c.store.propose(
        &c.bob,
        vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1"))],
    ));
    is_err(c.store.confirm(id, &c.approver()), &Error::SelfApproval);
    is_err(
        c.store
            .reject(id, &c.approver(), Basis::Statement("理由".into())),
        &Error::SelfApproval,
    );
    assert_eq!(c.all_facts(None), 0);
    // エージェントは承認者になれない
    assert_eq!(Approver::human(c.alice.clone()), Err(Error::NotHuman));
    // 空の根拠・空の提案は拒む
    is_err(c.store.propose(&c.alice, vec![]), &Error::EmptyProposal);
    is_err(
        c.store.propose(
            &c.alice,
            vec![Candidate::ClaimIdentity {
                a: c.ind("A", "x"),
                b: c.ind("B", "x"),
                basis: Basis::Statement("  ".into()),
            }],
        ),
        &Error::EmptyBasis,
    );
    is_err(
        c.store.propose(
            &c.alice,
            vec![Candidate::ClaimIdentity {
                a: c.ind("A", "x"),
                b: c.ind("A", "x"),
                basis: Basis::Statement("同じ".into()),
            }],
        ),
        &Error::SelfLink,
    );
}

fn facts_are_versioned_and_past_reads_are_stable(c: &Ctx) {
    let a = c.ind("A", "tanaka");
    let f1 = c.fact(&a, "name", "田中", "p.1");
    c.propose_confirm(vec![Candidate::AddFact(f1.clone())]); // 版 1
    let at1 = c.all_facts(Some(VersionNo(1)));
    c.propose_confirm(vec![Candidate::AddFact(c.fact(&a, "role", "PM", "p.2"))]); // 版 2
    c.propose_confirm(vec![Candidate::Retract {
        key: f1.key(),
        basis: c.src("r2", "p.9"),
    }]); // 版 3
    // 過去の版の読み取りは、あとから取り下げがあっても変わらない
    assert_eq!(c.all_facts(Some(VersionNo(1))), at1);
    assert_eq!(c.all_facts(Some(VersionNo(2))), 2);
    assert_eq!(c.all_facts(Some(VersionNo(3))), 1);
    assert_eq!(c.all_facts(None), 1);
    // 取り下げた行は消えない（retracted の版が付く）
    let rows = must(c.store.facts(&FactQuery::default(), Some(VersionNo(2))));
    assert!(rows.iter().any(|r| r.retracted == Some(VersionNo(3))));
    // 出典から事実へ
    let by = must(c.store.facts_by_source(&RecordId("r1".into()), Some(&Location("p.2".into())), None));
    assert_eq!(by.len(), 1);
    // 変更の履歴は提案者・承認者・版を持つ
    let changes = must(c.store.changes(None));
    assert_eq!(changes.len(), 3);
    assert!(changes.iter().all(|x| x.proposed_by.0 == "alice" && x.decided_by.0 == "bob"));
    assert_eq!(must(c.store.changes(Some(VersionNo(2)))).len(), 1);
}

fn retract_and_duplicate_rules(c: &Ctx) {
    let a = c.ind("A", "tanaka");
    let f = c.fact(&a, "name", "田中", "p.1");
    c.propose_confirm(vec![Candidate::AddFact(f.clone())]);
    // 同じ組が有効なまま確定済みなら、提案全体が拒まれる
    let dup = must(c.store.propose(
        &c.alice,
        vec![
            Candidate::AddFact(c.fact(&a, "role", "PM", "p.2")),
            Candidate::AddFact(f.clone()),
        ],
    ));
    is_err(c.store.confirm(dup, &c.approver()), &Error::AlreadyConfirmed);
    assert_eq!(c.all_facts(None), 1);
    // 同じ事実が別の出典に支えられるときは別の行
    c.propose_confirm(vec![Candidate::AddFact(Fact::new(
        f.subject().clone(),
        f.predicate().clone(),
        f.object().clone(),
        c.src("r1", "p.7"),
    ))]);
    assert_eq!(c.all_facts(None), 2);
    // 取り下げ → 再確定は新しい行
    c.propose_confirm(vec![Candidate::Retract {
        key: f.key(),
        basis: c.src("r2", "p.1"),
    }]);
    c.propose_confirm(vec![Candidate::AddFact(f.clone())]);
    assert_eq!(c.all_facts(None), 2);
    let all = must(c.store.facts(&FactQuery::default(), Some(VersionNo(3))));
    assert!(all.len() >= 2);
    // 有効な行が無いものの取り下げは NotFound
    let gone = c.fact(&a, "name", "存在しない", "p.99");
    let id = must(c.store.propose(
        &c.alice,
        vec![Candidate::Retract {
            key: gone.key(),
            basis: c.src("r2", "p.1"),
        }],
    ));
    match c.store.confirm(id, &c.approver()) {
        Err(Error::NotFound(_)) => {}
        other => panic!("NotFound を期待したが {other:?}"),
    }
}

fn type_change_has_source_and_version(c: &Ctx) {
    let t = TypeId("Task".into());
    let def = Fact::new(
        t.iri(),
        Iri::new("urn:test:property"),
        Term::Literal(Literal::plain("assignee")),
        c.src("r1", "p.1"),
    );
    let ch = c.propose_confirm(vec![Candidate::ChangeType(TypeChange {
        type_id: t.clone(),
        add: vec![def.clone()],
        retract: vec![],
        basis: c.src("r1", "p.1"),
    })]);
    assert_eq!(ch.kinds, vec![ChangeKind::TypeChange]);
    assert_eq!(ch.version, VersionNo(1));
    // 型の変更は上書きでなく、取り下げと追加で表す
    let def2 = Fact::new(
        t.iri(),
        Iri::new("urn:test:property"),
        Term::Literal(Literal::plain("owner")),
        c.src("r2", "p.2"),
    );
    c.propose_confirm(vec![Candidate::ChangeType(TypeChange {
        type_id: t.clone(),
        add: vec![def2],
        retract: vec![def.key()],
        basis: c.src("r2", "p.2"),
    })]);
    assert_eq!(c.all_facts(Some(VersionNo(1))), 1);
    assert_eq!(c.all_facts(None), 1);
    // 主語が型の IRI と違う定義は拒む
    let bad = Fact::new(
        c.ind("A", "x").iri(),
        Iri::new("urn:test:property"),
        Term::NoRecord,
        c.src("r1", "p.1"),
    );
    match c.store.propose(
        &c.alice,
        vec![Candidate::ChangeType(TypeChange {
            type_id: t,
            add: vec![bad],
            retract: vec![],
            basis: c.src("r1", "p.1"),
        })],
    ) {
        Err(Error::InvalidInput(_)) => {}
        other => panic!("InvalidInput を期待したが {other:?}"),
    }
}

fn identity_is_a_revocable_link_with_basis(c: &Ctx) {
    let ta = c.ind("A部", "田中");
    let tb = c.ind("B部", "田中");
    assert_ne!(ta, tb);
    assert_ne!(ta.iri(), tb.iri());
    // 同名でも、接続が無い限り別の個体
    let v0 = must(c.store.identity_view(None));
    assert!(!v0.same(&ta, &tb));
    let basis = Basis::Source(c.src("r1", "p.3"));
    let ch = c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: ta.clone(),
        b: tb.clone(),
        basis: basis.clone(),
    }]);
    assert_eq!(ch.kinds, vec![ChangeKind::IdentityClaim]);
    let v1 = must(c.store.identity_view(None));
    assert!(v1.same(&ta, &tb));
    // 個体は統合されない（2 つの個体のまま、根拠つきの接続が 1 本）
    let links = must(c.store.links(LinkFilter::Active, None));
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].basis, basis);
    assert_eq!(links[0].proposed_by.0, "alice");
    assert_eq!(links[0].decided_by.0, "bob");
    assert_eq!(links[0].introduced, VersionNo(1));
    // 提案の段階の主張は、読み取りではつながない
    let tc = c.ind("C部", "田中");
    must(c.store.propose(
        &c.alice,
        vec![Candidate::ClaimIdentity {
            a: ta.clone(),
            b: tc.clone(),
            basis: Basis::Statement("同じ人".into()),
        }],
    ));
    assert!(!must(c.store.identity_view(None)).same(&ta, &tc));
    // 取り消すと、現在は別に戻り、過去の版は変わらない
    let link = links[0].id;
    c.propose_confirm(vec![Candidate::RevokeIdentity {
        link,
        basis: Basis::Statement("別人と分かった".into()),
    }]);
    assert!(!must(c.store.identity_view(None)).same(&ta, &tb));
    assert!(must(c.store.identity_view(Some(VersionNo(1)))).same(&ta, &tb));
    assert!(!must(c.store.identity_view(Some(VersionNo(2)))).same(&ta, &tb));
    // 接続の行は消えない
    let all = must(c.store.links(LinkFilter::All, None));
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].revoked, Some(VersionNo(2)));
    // 取り消し済みの接続は、もう一度取り消せない
    let again = must(c.store.propose(
        &c.alice,
        vec![Candidate::RevokeIdentity {
            link,
            basis: Basis::Statement("重ねて".into()),
        }],
    ));
    is_err(c.store.confirm(again, &c.approver()), &Error::AlreadyRevoked);
    // 推移的な接続は連結成分ごとに 1 つの代表
    c.propose_confirm(vec![
        Candidate::ClaimIdentity {
            a: ta.clone(),
            b: tb.clone(),
            basis: Basis::Statement("再び".into()),
        },
        Candidate::ClaimIdentity {
            a: tb.clone(),
            b: tc.clone(),
            basis: Basis::Statement("同じ人".into()),
        },
    ]);
    let v = must(c.store.identity_view(None));
    assert!(v.same(&ta, &tc));
    assert_eq!(v.representative(&ta), v.representative(&tc));
}

/// #44: 取り消しにも提案者が残り、提案者と承認者の分離を後から確かめられる。
fn revoke_keeps_proposer(c: &Ctx) {
    let ta = c.ind("A", "x");
    let tb = c.ind("B", "x");
    c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: ta,
        b: tb,
        basis: Basis::Statement("同じ".into()),
    }]);
    let link = must(c.store.links(LinkFilter::Active, None))[0].id;
    // 取り消しを提案した人は、その取り消しを承認できない
    let id = must(c.store.propose(
        &c.bob,
        vec![Candidate::RevokeIdentity {
            link,
            basis: Basis::Statement("違った".into()),
        }],
    ));
    is_err(c.store.confirm(id, &c.approver()), &Error::SelfApproval);
    let carol = must(Approver::human(Actor::human("carol")));
    let ch = must(c.store.confirm(id, &carol));
    assert_eq!(ch.proposed_by.0, "bob");
    assert_eq!(ch.decided_by.0, "carol");
    assert_eq!(ch.kinds, vec![ChangeKind::IdentityRevoke]);
    let l = &must(c.store.links(LinkFilter::All, None))[0];
    assert_eq!(l.revoke_proposed_by, Some(ActorId("bob".into())));
    assert_eq!(l.revoked_by, Some(ActorId("carol".into())));
    assert_ne!(l.revoke_proposed_by, l.revoked_by);
    // 確定した取り消しの履歴にも提案者が残る
    let last = must(c.store.changes(None)).pop();
    assert_eq!(last.map(|x| x.proposed_by.0), Some("bob".to_string()));
}

fn new_conflict(target: ConflictTarget, kind: ConflictKind) -> NewConflict {
    NewConflict {
        target,
        kind,
        candidates: vec![],
        basis: vec![Basis::Statement("検算で見つかった".into())],
    }
}

/// #42: 同一性の衝突は、接続がつなぐ個体に開いていれば確定を止める。属性の衝突・無関係な個体の衝突は止めない。
fn open_identity_conflict_blocks_link_on_individual(c: &Ctx) {
    let a = c.ind("A", "tanaka");
    let b = c.ind("B", "tanaka");
    let other = c.ind("C", "suzuki");
    let claim = |a: &IndividualId, b: &IndividualId| Candidate::ClaimIdentity {
        a: a.clone(),
        b: b.clone(),
        basis: Basis::Statement("同じ人".into()),
    };
    // 属性の食い違いは衝突にしても確定を止めない
    let attr = must(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(a.clone()),
        ConflictKind::SourceContradiction,
    )));
    // 無関係な個体の同一性の衝突は止めない
    let unrelated = must(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(other),
        ConflictKind::Identity,
    )));
    let ok = must(c.store.propose(&c.alice, vec![claim(&a, &b)]));
    let ch = must(c.store.confirm(ok, &c.approver()));
    assert_eq!(ch.version, VersionNo(1));
    let _ = (attr, unrelated);

    // 端の個体に開いた同一性の衝突があれば止まる（何も書かない）
    let d = c.ind("D", "sato");
    let e = c.ind("E", "sato");
    let blocking = must(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(e.clone()),
        ConflictKind::Identity,
    )));
    let id = must(c.store.propose(&c.alice, vec![claim(&d, &e)]));
    is_err(c.store.confirm(id, &c.approver()), &Error::OpenConflict);
    assert_eq!(must(c.store.version()), VersionNo(1));
    assert_eq!(must(c.store.proposals(ProposalState::Open)).len(), 1);
    // 解決すれば通る
    must(c.store.resolve_conflict(
        blocking,
        &c.approver(),
        Resolution {
            basis: Basis::Statement("同一人物と確認した".into()),
        },
    ));
    let ch = must(c.store.confirm(id, &c.approver()));
    assert_eq!(ch.version, VersionNo(2));
    let solved = must(c.store.conflicts(ConflictStatus::Resolved));
    assert!(solved.iter().any(|x| x.id == blocking
        && x.resolution.as_ref().is_some_and(|r| r.by == "bob")));
}

fn conflict_on_link_blocks_revoke(c: &Ctx) {
    c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: c.ind("A", "x"),
        b: c.ind("B", "x"),
        basis: Basis::Statement("同じ".into()),
    }]);
    let link = must(c.store.links(LinkFilter::Active, None))[0].id;
    // 接続自身への衝突は種別を問わず止める
    let cid = must(c.store.open_conflict(new_conflict(
        ConflictTarget::Link(link),
        ConflictKind::Other("確認待ち".into()),
    )));
    let id = must(c.store.propose(
        &c.alice,
        vec![Candidate::RevokeIdentity {
            link,
            basis: Basis::Statement("違った".into()),
        }],
    ));
    is_err(c.store.confirm(id, &c.approver()), &Error::OpenConflict);
    must(c.store.resolve_conflict(
        cid,
        &c.approver(),
        Resolution {
            basis: Basis::Statement("確認した".into()),
        },
    ));
    must(c.store.confirm(id, &c.approver()));
    assert!(must(c.store.links(LinkFilter::Active, None)).is_empty());
    // 同じ衝突を 2 回解けない
    is_err(
        c.store.resolve_conflict(
            cid,
            &c.approver(),
            Resolution {
                basis: Basis::Statement("もう一度".into()),
            },
        ),
        &Error::ConflictState(cid),
    );
}

#[derive(Clone, Copy)]
enum PolicyKind {
    Auto,
    Propose,
}

struct Fixed(PolicyKind);

impl ConflictPolicy for Fixed {
    fn id(&self) -> String {
        "fixed".into()
    }

    fn assess(&self, c: &crate::model::Conflict) -> PolicyOutcome {
        match self.0 {
            PolicyKind::Auto => PolicyOutcome::AutoResolve(Resolution {
                basis: Basis::Statement("方針で閉じる".into()),
            }),
            PolicyKind::Propose => PolicyOutcome::Propose(c.candidates.clone()),
        }
    }
}

fn with_policy<B: Backend + 'static>(make: &impl Fn() -> B, k: PolicyKind) -> Ctx {
    Ctx::new(Store::with_backend(Box::new(make())).with_policy(Box::new(Fixed(k))))
}

/// 同一性の衝突を方針が黙って閉じることはできない。他の種別は閉じてよく、誰が閉じたかが残る。
fn conflict_policy_rules<B: Backend + 'static>(make: &impl Fn() -> B) {
    let c = with_policy(make, PolicyKind::Auto);
    let a = c.ind("A", "x");
    match c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(a.clone()),
        ConflictKind::Identity,
    )) {
        Err(Error::PolicyViolation(id)) => {
            // 衝突はキューに残り、接続の確定も止まる
            let open = must(c.store.conflicts(ConflictStatus::Open));
            assert!(open.iter().any(|x| x.id == id));
            let claim = must(c.store.propose(
                &c.alice,
                vec![Candidate::ClaimIdentity {
                    a: a.clone(),
                    b: c.ind("B", "x"),
                    basis: Basis::Statement("同じ".into()),
                }],
            ));
            is_err(c.store.confirm(claim, &c.approver()), &Error::OpenConflict);
        }
        other => panic!("PolicyViolation を期待したが {other:?}"),
    }
    // 他の種別は方針が閉じてよい。解いた主体は方針の id
    let id = must(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(a),
        ConflictKind::TypeMismatch,
    )));
    let solved = must(c.store.conflicts(ConflictStatus::Resolved));
    let r = solved.iter().find(|x| x.id == id).and_then(|x| x.resolution.clone());
    assert_eq!(r.map(|r| r.by), Some("policy:fixed".to_string()));
    // 確定層は変わらない
    assert_eq!(must(c.store.version()), VersionNo(0));
}

/// 衝突は、結び付けた提案の確定と同じ単位で閉じ、却下・取り下げでは結び付けが外れて Open のまま残る。
fn conflict_follows_its_proposal<B: Backend + 'static>(make: &impl Fn() -> B) {
    let c = with_policy(make, PolicyKind::Propose);
    let a = c.ind("A", "tanaka");
    let nc = |c: &Ctx| NewConflict {
        target: ConflictTarget::Individual(c.ind("A", "tanaka")),
        kind: ConflictKind::SourceContradiction,
        candidates: vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1"))],
        basis: vec![Basis::Statement("2 つの記録が食い違う".into())],
    };
    // 方針の提案が却下されると、結び付けが外れて衝突は Open のまま残る
    let cid = must(c.store.open_conflict(nc(&c)));
    let open = must(c.store.conflicts(ConflictStatus::Open));
    let pid = open
        .iter()
        .find(|x| x.id == cid)
        .and_then(|x| x.pending_proposal)
        .unwrap_or_else(|| panic!("提案が結び付いていない"));
    must(c.store.reject(pid, &c.approver(), Basis::Statement("採らない".into())));
    let open = must(c.store.conflicts(ConflictStatus::Open));
    let x = open.iter().find(|x| x.id == cid).unwrap_or_else(|| panic!("衝突が消えた"));
    assert_eq!(x.pending_proposal, None);
    assert_eq!(c.all_facts(None), 0);
    // 提案者は方針（エージェント）なので、人は承認でき、確定と同時に衝突が閉じる
    let cid2 = must(c.store.open_conflict(nc(&c)));
    let pid2 = must(c.store.conflicts(ConflictStatus::Open))
        .iter()
        .find(|x| x.id == cid2)
        .and_then(|x| x.pending_proposal)
        .unwrap_or_else(|| panic!("提案が結び付いていない"));
    let ch = must(c.store.confirm(pid2, &c.approver()));
    assert_eq!(ch.proposed_by.0, "policy:fixed");
    let solved = must(c.store.conflicts(ConflictStatus::Resolved));
    let r = solved
        .iter()
        .find(|x| x.id == cid2)
        .and_then(|x| x.resolution.clone())
        .unwrap_or_else(|| panic!("衝突が閉じていない"));
    assert_eq!(r.by, "bob");
    assert_eq!(r.proposed_by.as_deref(), Some("policy:fixed"));
    assert_eq!(c.all_facts(None), 1);
}

fn proposal_transitions_are_exclusive(c: &Ctx) {
    let a = c.ind("A", "x");
    let p = |c: &Ctx, v: &str| {
        must(c.store.propose(
            &c.alice,
            vec![Candidate::AddFact(c.fact(&a, "name", v, "p.1"))],
        ))
    };
    // 提案者だけが取り下げられる
    let id = p(c, "1");
    is_err(c.store.withdraw(id, &c.bob), &Error::NotProposer);
    must(c.store.withdraw(id, &c.alice));
    // 取り下げた提案は確定できず、再び遷移もしない
    is_err(c.store.confirm(id, &c.approver()), &Error::ProposalNotOpen(id));
    is_err(c.store.withdraw(id, &c.alice), &Error::ProposalNotOpen(id));
    // 却下した提案は確定できない
    let id2 = p(c, "2");
    must(c.store.reject(id2, &c.approver(), Basis::Statement("採らない".into())));
    is_err(c.store.confirm(id2, &c.approver()), &Error::ProposalNotOpen(id2));
    assert_eq!(c.all_facts(None), 0);
    assert_eq!(must(c.store.version()), VersionNo(0));
    // 採番は重ならない
    let id3 = p(c, "3");
    assert!(id3 > id2 && id2 > id);
    // 存在しない提案
    match c.store.confirm(ProposalId(9999), &c.approver()) {
        Err(Error::NotFound(_)) => {}
        other => panic!("NotFound を期待したが {other:?}"),
    }
}

/// `Backend` の契約を `Store` の外から直接確かめる（契約 2・3・8・9）。
fn apply_contracts(c: &Ctx) {
    let a = c.ind("A", "x");
    let id = must(c.store.propose(
        &c.alice,
        vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1"))],
    ));
    let cs = || ChangeSet {
        proposal: id,
        proposed_by: ActorId("alice".into()),
        decided_by: ActorId("bob".into()),
        at: Timestamp(0),
        kinds: vec![ChangeKind::Facts],
        add_facts: vec![c.fact(&a, "name", "田中", "p.1")],
        retract_facts: vec![],
        claims: vec![],
        revokes: vec![],
        resolve_conflicts: vec![],
        guards: vec![],
    };
    // 契約 3: expected が違えば何も書かず Stale
    assert_eq!(c.store.backend().apply(cs(), VersionNo(5)).err(), Some(BackendError::Stale));
    assert_eq!(c.all_facts(None), 0);
    assert_eq!(must(c.store.version()), VersionNo(0));
    // 契約 9: 前提が破れていれば何も書かず OpenConflict
    must(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(a.clone()),
        ConflictKind::Identity,
    )));
    let mut guarded = cs();
    guarded.guards.push(crate::backend::ConflictGuard {
        target: ConflictTarget::Individual(a.clone()),
        kind: None,
    });
    assert_eq!(
        c.store.backend().apply(guarded, VersionNo(0)).err(),
        Some(BackendError::OpenConflict)
    );
    assert_eq!(c.all_facts(None), 0);
    // 契約 1: 途中で失敗したら何も残らない（2 件目が重複 → 1 件目も書かれない）
    let mut dup = cs();
    dup.add_facts.push(c.fact(&a, "name", "田中", "p.1"));
    assert_eq!(
        c.store.backend().apply(dup, VersionNo(0)).err(),
        Some(BackendError::AlreadyConfirmed)
    );
    assert_eq!(c.all_facts(None), 0);
    assert_eq!(must(c.store.proposals(ProposalState::Open)).len(), 1);
    // 契約 2: 成功で版がちょうど 1 つ進む
    let applied = must(c.store.backend().apply(cs(), VersionNo(0)));
    assert_eq!(applied.change.version, VersionNo(1));
    assert_eq!(must(c.store.version()), VersionNo(1));
    // 契約 8: 確定済みの提案は、同じ ChangeSet でも二度は確定できない
    assert_eq!(
        c.store.backend().apply(cs(), VersionNo(1)).err(),
        Some(BackendError::ProposalNotOpen(id))
    );
    // 契約 8: close_proposal は Confirmed への遷移を受けない
    assert!(c
        .store
        .backend()
        .close_proposal(
            id,
            ProposalState::Confirmed,
            crate::model::ProposalDecision {
                by: ActorId("bob".into()),
                reason: None,
                at: Timestamp(0),
            }
        )
        .is_err());
}

/// 同じ事実を同時に確定しようとしても、有効な行は 1 つだけ（契約 7・8）。
fn concurrent_confirms_keep_one_active_row<B: Backend + 'static>(make: &impl Fn() -> B) {
    let c = Ctx::new(Store::with_backend(Box::new(make())));
    let a = c.ind("A", "x");
    let ids: Vec<ProposalId> = (0..8)
        .map(|_| {
            must(c.store.propose(
                &c.alice,
                vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1"))],
            ))
        })
        .collect();
    let approver = c.approver();
    let results: Vec<Result<crate::model::Change, Error>> = std::thread::scope(|s| {
        let hs: Vec<_> = ids
            .iter()
            .map(|id| s.spawn(|| c.store.confirm(*id, &approver)))
            .collect();
        hs.into_iter()
            .map(|h| h.join().unwrap_or_else(|_| panic!("スレッドが落ちた")))
            .collect()
    });
    let ok = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(ok, 1, "{results:?}");
    assert!(results
        .iter()
        .filter_map(|r| r.as_ref().err())
        .all(|e| *e == Error::AlreadyConfirmed));
    assert_eq!(c.all_facts(None), 1);
    assert_eq!(must(c.store.version()), VersionNo(1));
}
