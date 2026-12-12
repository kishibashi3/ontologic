//! バックエンドの適合試験（`docs/library-api.md` §7.4）。
//!
//! 特定のバックエンドに依らない関数として書く。`conformance(|| MyBackend::new()).await` で、`Backend` の契約
//! 1〜10 と、`Store` が担保する不変条件（出典・分離・人の確認・衝突）を確かめる。同じ関数に、別のバックエンド
//! （SQLite のアダプタなど）をそのまま通す。失敗は `panic!` で示す。
//!
//! ランタイムに依らない。バックエンドの future が `await` を挟まずに終わるなら、`block_on` で足りる。

use std::fmt::Debug;
use std::future::Future;
use std::task::{Context, Poll, Waker};

use crate::backend::{
    Backend, BackendError, Change, ChangeKind, ChangeSet, ConflictKind, ConflictStatus,
    ConflictTarget, FactQuery, LinkFilter, NewConflict, NewLink, NewRecord, ProposalState,
};
use crate::error::Error;
use crate::model::{
    Actor, ActorId, Approver, Basis, Candidate, ConflictId, Fact, IndividualId, Iri, Literal,
    Location, ModelError, Namespace, ProposalId, RecordId, Source, SplitPart, SplitSpec, Term,
    TypeChange, TypeId, TypeSplitPart, TypeSplitSpec, VersionNo,
};
use crate::store::{ConflictPolicy, PolicyOutcome, Store};
use crate::view::{Resolution, SourceSelector, SplitRule, TypeRowCounts, TypeSplitRule};

/// ランタイム無しで future を最後まで進める。`Pending` を返さずに終わる future 専用（バックエンドが
/// 実行器に処理を渡す場合は、そのランタイムの `block_on` を使う）。
pub fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

fn must<T, E: Debug>(r: Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("成功するはずが失敗: {e:?}"),
    }
}

async fn amust<T, E: Debug>(r: impl Future<Output = Result<T, E>>) -> T {
    must(r.await)
}

async fn ais_err<T: Debug>(r: impl Future<Output = Result<T, Error>>, want: &Error) {
    match r.await {
        Err(e) if e == *want => {}
        other => panic!("{want:?} を期待したが {other:?}"),
    }
}

fn rid(s: &str) -> RecordId {
    must(RecordId::new(s))
}

fn loc(s: &str) -> Location {
    must(Location::new(s))
}

fn aid(s: &str) -> ActorId {
    must(ActorId::new(s))
}

fn tid(s: &str) -> TypeId {
    must(TypeId::new(s))
}

fn iri(s: impl Into<String>) -> Iri {
    must(Iri::new(s))
}

fn active() -> LinkFilter {
    LinkFilter {
        individual: None,
        include_revoked: false,
    }
}

fn all_links() -> LinkFilter {
    LinkFilter {
        individual: None,
        include_revoked: true,
    }
}

struct Ctx<B: Backend> {
    store: Store<B>,
    alice: Actor,
    bob: Actor,
}

impl<B: Backend> Ctx<B> {
    async fn new(store: Store<B>) -> Self {
        let c = Ctx {
            store,
            alice: must(Actor::agent("alice")),
            bob: must(Actor::human("bob")),
        };
        for r in ["r1", "r2"] {
            amust(c.store.register_record(NewRecord {
                body: format!("原文 {r}").into_bytes(),
                origin: format!("test/{r}"),
                content_hash: r.to_string(),
            }))
            .await;
        }
        c
    }

    fn approver(&self) -> Approver {
        must(Approver::human(self.bob.clone()))
    }

    async fn src(&self, rec: &str, at: &str) -> Source {
        amust(self.store.source(&rid(rec), loc(at))).await
    }

    fn ind(&self, ns: &str, local: &str) -> IndividualId {
        must(IndividualId::new(must(Namespace::new(ns)), local))
    }

    async fn fact(&self, s: &IndividualId, p: &str, o: &str, at: &str) -> Fact {
        Fact::new(
            s.iri(),
            iri(format!("urn:test:{p}")),
            Term::Literal(Literal::Plain(o.to_string())),
            self.src("r1", at).await,
        )
    }

    async fn propose_confirm(&self, cands: Vec<Candidate>) -> Change {
        let id = amust(self.store.propose(&self.alice, cands)).await;
        amust(self.store.confirm(id, &self.approver())).await
    }

    async fn all_facts(&self, at: Option<VersionNo>) -> usize {
        amust(self.store.facts(&FactQuery::default(), at))
            .await
            .len()
    }
}

/// 適合試験のすべて。`make` は空のバックエンドを返す。
pub async fn conformance<B: Backend + 'static>(make: impl Fn() -> B + Sync) {
    let new = || async { Ctx::new(Store::with_backend(make())).await };
    source_is_required(&new().await).await;
    proposal_and_confirmation_are_separate(&new().await).await;
    proposer_and_approver_are_separate(&new().await).await;
    facts_are_versioned_and_past_reads_are_stable(&new().await).await;
    retract_and_duplicate_rules(&new().await).await;
    type_change_has_source_and_version(&new().await).await;
    identity_is_a_revocable_link_with_basis(&new().await).await;
    revoke_keeps_proposer(&new().await).await;
    open_identity_conflict_blocks_link_on_individual(&new().await).await;
    conflict_on_link_blocks_revoke(&new().await).await;
    conflict_policy_rules(&make).await;
    conflict_follows_its_proposal(&make).await;
    proposal_transitions_are_exclusive(&new().await).await;
    apply_contracts(&new().await).await;
    apply_closing_conflict_does_not_block(&make).await;
    apply_rejects_unregistered_source(&make).await;
    concurrent_confirms_keep_one_active_row(&make).await;
    export_keeps_sources(&new().await).await;
    export_statements_read_back(&new().await).await;
    export_layers_links_history(&new().await).await;
    export_type_change_facts_are_separate_nodes(&new().await).await;
    split_routes_facts_by_source(&new().await).await;
    split_rejections(&new().await).await;
    split_keeps_original_and_guards_later_writes(&new().await).await;
    split_is_atomic_at_apply(&new().await).await;
    split_candidates_in_one_proposal(&new().await).await;
    split_part_seen_only_as_object_or_link_end(&new().await).await;
    type_split_moves_rows_and_preserves_versions(&new().await).await;
    type_split_rejects_invalid_or_incomplete_changes(
        &with_policy(&make, PolicyKind::Propose).await,
    )
    .await;
    type_split_rejects_shared_rows(&new().await).await;
    type_split_can_keep_original(&new().await).await;
}

async fn source_is_required<B: Backend>(c: &Ctx<B>) {
    // 未登録の記録を指す出典は発行されない（出典のない事実は作れない）
    ais_err(
        c.store.source(&rid("none"), loc("p.1")),
        &Error::UnknownRecord(rid("none")),
    )
    .await;
    // 「記録なし」の事実にも出典が要る
    let a = c.ind("A", "tanaka");
    let f = Fact::new(
        a.iri(),
        iri("urn:test:assignee"),
        Term::NoRecord,
        c.src("r1", "p.1").await,
    );
    c.propose_confirm(vec![Candidate::AddFact(f)]).await;
    let rows = amust(c.store.facts(&FactQuery::default(), None)).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].fact.object(), &Term::NoRecord);
    assert_eq!(rows[0].fact.source().record(), &rid("r1"));
    // 登録済みかだけを本文を読まずに返し、`record` と食い違わない（#194）
    for id in ["r1", "none"] {
        let exists = amust(c.store.backend().record_exists(&rid(id))).await;
        let found = amust(c.store.backend().record(&rid(id))).await.is_some();
        assert_eq!(exists, found, "record_exists と record が食い違う: {id}");
        assert_eq!(exists, id == "r1");
    }
}

async fn proposal_and_confirmation_are_separate<B: Backend>(c: &Ctx<B>) {
    let a = c.ind("A", "tanaka");
    let id = amust(c.store.propose(
        &c.alice,
        vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1").await)],
    ))
    .await;
    // 提案層の事実は確定層に現れない
    assert_eq!(c.all_facts(None).await, 0);
    assert_eq!(amust(c.store.version()).await, VersionNo(0));
    assert_eq!(amust(c.store.proposals(ProposalState::Open)).await.len(), 1);
    let ch = amust(c.store.confirm(id, &c.approver())).await;
    assert_eq!(ch.version, VersionNo(1));
    assert_eq!(c.all_facts(None).await, 1);
    assert_eq!(amust(c.store.proposals(ProposalState::Open)).await.len(), 0);
    assert_eq!(
        amust(c.store.proposals(ProposalState::Confirmed))
            .await
            .len(),
        1
    );
    // 確定した提案は再び確定できない
    ais_err(
        c.store.confirm(id, &c.approver()),
        &Error::ProposalNotOpen(id),
    )
    .await;
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
}

async fn proposer_and_approver_are_separate<B: Backend>(c: &Ctx<B>) {
    let a = c.ind("A", "tanaka");
    // 人が提案し、同じ人が承認することはできない
    let id = amust(c.store.propose(
        &c.bob,
        vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1").await)],
    ))
    .await;
    ais_err(c.store.confirm(id, &c.approver()), &Error::SelfApproval).await;
    ais_err(
        c.store
            .reject(id, &c.approver(), Basis::Statement("理由".into())),
        &Error::SelfApproval,
    )
    .await;
    assert_eq!(c.all_facts(None).await, 0);
    // エージェントは承認者になれない
    assert_eq!(Approver::human(c.alice.clone()), Err(ModelError::NotHuman));
    // 空の根拠・空の提案は拒む
    ais_err(c.store.propose(&c.alice, vec![]), &Error::EmptyProposal).await;
    ais_err(
        c.store.propose(
            &c.alice,
            vec![Candidate::ClaimIdentity {
                a: c.ind("A", "x"),
                b: c.ind("B", "x"),
                basis: Basis::Statement("  ".into()),
            }],
        ),
        &Error::EmptyBasis,
    )
    .await;
    ais_err(
        c.store.propose(
            &c.alice,
            vec![Candidate::ClaimIdentity {
                a: c.ind("A", "x"),
                b: c.ind("A", "x"),
                basis: Basis::Statement("同じ".into()),
            }],
        ),
        &Error::SelfLink,
    )
    .await;
}

async fn facts_are_versioned_and_past_reads_are_stable<B: Backend>(c: &Ctx<B>) {
    let a = c.ind("A", "tanaka");
    let f1 = c.fact(&a, "name", "田中", "p.1").await;
    c.propose_confirm(vec![Candidate::AddFact(f1.clone())])
        .await; // 版 1
    let at1 = c.all_facts(Some(VersionNo(1))).await;
    c.propose_confirm(vec![Candidate::AddFact(
        c.fact(&a, "role", "PM", "p.2").await,
    )])
    .await; // 版 2
    c.propose_confirm(vec![Candidate::Retract {
        key: f1.key(),
        basis: c.src("r2", "p.9").await,
    }])
    .await; // 版 3
    // 過去の版の読み取りは、あとから取り下げがあっても変わらない
    assert_eq!(c.all_facts(Some(VersionNo(1))).await, at1);
    assert_eq!(c.all_facts(Some(VersionNo(2))).await, 2);
    assert_eq!(c.all_facts(Some(VersionNo(3))).await, 1);
    assert_eq!(c.all_facts(None).await, 1);
    // 取り下げた行は消えない（retracted の版が付く）
    let rows = amust(c.store.facts(&FactQuery::default(), Some(VersionNo(2)))).await;
    assert!(rows.iter().any(|r| r.retracted == Some(VersionNo(3))));
    // 出典から事実へ
    let by = amust(c.store.facts_by_source(&rid("r1"), Some(&loc("p.2")), None)).await;
    assert_eq!(by.len(), 1);
    // 変更の履歴は提案者・承認者・版を持つ
    let changes = amust(c.store.changes(None)).await;
    assert_eq!(changes.len(), 3);
    assert!(
        changes
            .iter()
            .all(|x| x.proposed_by.as_str() == "alice" && x.decided_by.as_str() == "bob")
    );
    assert_eq!(amust(c.store.changes(Some(VersionNo(2)))).await.len(), 1);
}

async fn retract_and_duplicate_rules<B: Backend>(c: &Ctx<B>) {
    let a = c.ind("A", "tanaka");
    let f = c.fact(&a, "name", "田中", "p.1").await;
    c.propose_confirm(vec![Candidate::AddFact(f.clone())]).await;
    // 同じ組が有効なまま確定済みなら、提案全体が拒まれる
    let dup = amust(c.store.propose(
        &c.alice,
        vec![
            Candidate::AddFact(c.fact(&a, "role", "PM", "p.2").await),
            Candidate::AddFact(f.clone()),
        ],
    ))
    .await;
    ais_err(
        c.store.confirm(dup, &c.approver()),
        &Error::AlreadyConfirmed,
    )
    .await;
    assert_eq!(c.all_facts(None).await, 1);
    // 同じ事実が別の出典に支えられるときは別の行
    c.propose_confirm(vec![Candidate::AddFact(Fact::new(
        f.subject().clone(),
        f.predicate().clone(),
        f.object().clone(),
        c.src("r1", "p.7").await,
    ))])
    .await;
    assert_eq!(c.all_facts(None).await, 2);
    // 取り下げ → 再確定は新しい行
    c.propose_confirm(vec![Candidate::Retract {
        key: f.key(),
        basis: c.src("r2", "p.1").await,
    }])
    .await;
    c.propose_confirm(vec![Candidate::AddFact(f.clone())]).await;
    assert_eq!(c.all_facts(None).await, 2);
    let all = amust(c.store.facts(&FactQuery::default(), Some(VersionNo(2)))).await;
    assert_eq!(all.len(), 2);
    // 取り下げの版では、取り下げた行は見えない
    assert_eq!(c.all_facts(Some(VersionNo(3))).await, 1);
    // 有効な行が無いものの取り下げは NotFound
    let gone = c.fact(&a, "name", "存在しない", "p.99").await;
    let id = amust(c.store.propose(
        &c.alice,
        vec![Candidate::Retract {
            key: gone.key(),
            basis: c.src("r2", "p.1").await,
        }],
    ))
    .await;
    match c.store.confirm(id, &c.approver()).await {
        Err(Error::NotFound(_)) => {}
        other => panic!("NotFound を期待したが {other:?}"),
    }
}

async fn type_change_has_source_and_version<B: Backend>(c: &Ctx<B>) {
    let t = tid("Task");
    let def = Fact::new(
        t.iri(),
        iri("urn:test:property"),
        Term::Literal(Literal::Plain("assignee".into())),
        c.src("r1", "p.1").await,
    );
    let ch = c
        .propose_confirm(vec![Candidate::ChangeType(TypeChange {
            type_id: t.clone(),
            add: vec![def.clone()],
            retract: vec![],
            basis: c.src("r1", "p.1").await,
        })])
        .await;
    assert_eq!(ch.kinds, vec![ChangeKind::TypeChange]);
    assert_eq!(ch.version, VersionNo(1));
    // 型の変更は上書きでなく、取り下げと追加で表す
    let def2 = Fact::new(
        t.iri(),
        iri("urn:test:property"),
        Term::Literal(Literal::Plain("owner".into())),
        c.src("r2", "p.2").await,
    );
    c.propose_confirm(vec![Candidate::ChangeType(TypeChange {
        type_id: t.clone(),
        add: vec![def2],
        retract: vec![def.key()],
        basis: c.src("r2", "p.2").await,
    })])
    .await;
    assert_eq!(c.all_facts(Some(VersionNo(1))).await, 1);
    assert_eq!(c.all_facts(None).await, 1);
    // 主語が型の IRI と違う定義は拒む
    let bad = Fact::new(
        c.ind("A", "x").iri(),
        iri("urn:test:property"),
        Term::NoRecord,
        c.src("r1", "p.1").await,
    );
    match c
        .store
        .propose(
            &c.alice,
            vec![Candidate::ChangeType(TypeChange {
                type_id: t,
                add: vec![bad],
                retract: vec![],
                basis: c.src("r1", "p.1").await,
            })],
        )
        .await
    {
        Err(Error::InvalidInput(_)) => {}
        other => panic!("InvalidInput を期待したが {other:?}"),
    }
}

async fn identity_is_a_revocable_link_with_basis<B: Backend>(c: &Ctx<B>) {
    let ta = c.ind("A部", "田中");
    let tb = c.ind("B部", "田中");
    assert_ne!(ta, tb);
    assert_ne!(ta.iri(), tb.iri());
    // 同名でも、接続が無い限り別の個体
    let v0 = amust(c.store.identity_view(None)).await;
    assert!(!v0.same(&ta, &tb));
    let basis = Basis::Source(c.src("r1", "p.3").await);
    let ch = c
        .propose_confirm(vec![Candidate::ClaimIdentity {
            a: ta.clone(),
            b: tb.clone(),
            basis: basis.clone(),
        }])
        .await;
    assert_eq!(ch.kinds, vec![ChangeKind::IdentityClaim]);
    let v1 = amust(c.store.identity_view(None)).await;
    assert!(v1.same(&ta, &tb));
    // 個体は統合されない（2 つの個体のまま、根拠つきの接続が 1 本）
    let links = amust(c.store.links(active(), None)).await;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].basis, basis);
    assert_eq!(links[0].proposed_by.as_str(), "alice");
    assert_eq!(links[0].decided_by.as_str(), "bob");
    assert_eq!(links[0].introduced, VersionNo(1));
    // 提案の段階の主張は、読み取りではつながない
    let tc = c.ind("C部", "田中");
    amust(c.store.propose(
        &c.alice,
        vec![Candidate::ClaimIdentity {
            a: ta.clone(),
            b: tc.clone(),
            basis: Basis::Statement("同じ人".into()),
        }],
    ))
    .await;
    assert!(!amust(c.store.identity_view(None)).await.same(&ta, &tc));
    // 取り消すと、現在は別に戻り、過去の版は変わらない
    let link = links[0].id;
    c.propose_confirm(vec![Candidate::RevokeIdentity {
        link,
        basis: Basis::Statement("別人と分かった".into()),
    }])
    .await;
    assert!(!amust(c.store.identity_view(None)).await.same(&ta, &tb));
    assert!(
        amust(c.store.identity_view(Some(VersionNo(1))))
            .await
            .same(&ta, &tb)
    );
    assert!(
        !amust(c.store.identity_view(Some(VersionNo(2))))
            .await
            .same(&ta, &tb)
    );
    // 接続の行は消えない
    let all = amust(c.store.links(all_links(), None)).await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].revoked, Some(VersionNo(2)));
    // 取り消し済みの接続は、もう一度取り消せない
    let again = amust(c.store.propose(
        &c.alice,
        vec![Candidate::RevokeIdentity {
            link,
            basis: Basis::Statement("重ねて".into()),
        }],
    ))
    .await;
    ais_err(
        c.store.confirm(again, &c.approver()),
        &Error::AlreadyRevoked,
    )
    .await;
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
    ])
    .await;
    let v = amust(c.store.identity_view(None)).await;
    assert!(v.same(&ta, &tc));
    assert_eq!(v.representative(&ta), v.representative(&tc));
}

/// #44: 取り消しにも提案者が残り、提案者と承認者の分離を後から確かめられる。
async fn revoke_keeps_proposer<B: Backend>(c: &Ctx<B>) {
    let ta = c.ind("A", "x");
    let tb = c.ind("B", "x");
    c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: ta,
        b: tb,
        basis: Basis::Statement("同じ".into()),
    }])
    .await;
    let link = amust(c.store.links(active(), None)).await[0].id;
    // 取り消しを提案した人は、その取り消しを承認できない
    let id = amust(c.store.propose(
        &c.bob,
        vec![Candidate::RevokeIdentity {
            link,
            basis: Basis::Statement("違った".into()),
        }],
    ))
    .await;
    ais_err(c.store.confirm(id, &c.approver()), &Error::SelfApproval).await;
    let carol = must(Approver::human(must(Actor::human("carol"))));
    let ch = amust(c.store.confirm(id, &carol)).await;
    assert_eq!(ch.proposed_by.as_str(), "bob");
    assert_eq!(ch.decided_by.as_str(), "carol");
    assert_eq!(ch.kinds, vec![ChangeKind::IdentityRevoke]);
    let l = &amust(c.store.links(all_links(), None)).await[0];
    assert_eq!(l.revoke_proposed_by, Some(aid("bob")));
    assert_eq!(l.revoked_by, Some(aid("carol")));
    assert_ne!(l.revoke_proposed_by, l.revoked_by);
    // 確定した取り消しの履歴にも提案者が残る
    let last = amust(c.store.changes(None)).await.pop();
    assert_eq!(
        last.map(|x| x.proposed_by.as_str().to_string()),
        Some("bob".to_string())
    );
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
async fn open_identity_conflict_blocks_link_on_individual<B: Backend>(c: &Ctx<B>) {
    let a = c.ind("A", "tanaka");
    let b = c.ind("B", "tanaka");
    let other = c.ind("C", "suzuki");
    let claim = |a: &IndividualId, b: &IndividualId| Candidate::ClaimIdentity {
        a: a.clone(),
        b: b.clone(),
        basis: Basis::Statement("同じ人".into()),
    };
    // 属性の食い違いは衝突にしても確定を止めない
    let attr = amust(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(a.clone()),
        ConflictKind::SourceContradiction,
    )))
    .await;
    // 無関係な個体の同一性の衝突は止めない
    let unrelated = amust(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(other),
        ConflictKind::Identity,
    )))
    .await;
    let ok = amust(c.store.propose(&c.alice, vec![claim(&a, &b)])).await;
    let ch = amust(c.store.confirm(ok, &c.approver())).await;
    assert_eq!(ch.version, VersionNo(1));
    let _ = (attr, unrelated);

    // 端の個体に開いた同一性の衝突があれば止まる（何も書かない）
    let d = c.ind("D", "sato");
    let e = c.ind("E", "sato");
    let blocking = amust(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(e.clone()),
        ConflictKind::Identity,
    )))
    .await;
    let id = amust(c.store.propose(&c.alice, vec![claim(&d, &e)])).await;
    ais_err(c.store.confirm(id, &c.approver()), &Error::OpenConflict).await;
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
    assert_eq!(amust(c.store.proposals(ProposalState::Open)).await.len(), 1);
    // 解決すれば通る
    amust(c.store.resolve_conflict(
        blocking,
        &c.approver(),
        Resolution {
            basis: Basis::Statement("同一人物と確認した".into()),
        },
    ))
    .await;
    let ch = amust(c.store.confirm(id, &c.approver())).await;
    assert_eq!(ch.version, VersionNo(2));
    let solved = amust(c.store.conflicts(ConflictStatus::Resolved)).await;
    assert!(solved.iter().any(|x| {
        x.id == blocking
            && x.resolution
                .as_ref()
                .is_some_and(|r| r.resolved_by.as_str() == "bob")
    }));
}

async fn conflict_on_link_blocks_revoke<B: Backend>(c: &Ctx<B>) {
    c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: c.ind("A", "x"),
        b: c.ind("B", "x"),
        basis: Basis::Statement("同じ".into()),
    }])
    .await;
    let link = amust(c.store.links(active(), None)).await[0].id;
    // 接続自身への衝突は種別を問わず止める
    let cid = amust(c.store.open_conflict(new_conflict(
        ConflictTarget::Link(link),
        ConflictKind::Other("確認待ち".into()),
    )))
    .await;
    let id = amust(c.store.propose(
        &c.alice,
        vec![Candidate::RevokeIdentity {
            link,
            basis: Basis::Statement("違った".into()),
        }],
    ))
    .await;
    ais_err(c.store.confirm(id, &c.approver()), &Error::OpenConflict).await;
    amust(c.store.resolve_conflict(
        cid,
        &c.approver(),
        Resolution {
            basis: Basis::Statement("確認した".into()),
        },
    ))
    .await;
    amust(c.store.confirm(id, &c.approver())).await;
    assert!(amust(c.store.links(active(), None)).await.is_empty());
    // 同じ衝突を 2 回解けない
    ais_err(
        c.store.resolve_conflict(
            cid,
            &c.approver(),
            Resolution {
                basis: Basis::Statement("もう一度".into()),
            },
        ),
        &Error::ConflictState(cid),
    )
    .await;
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

    fn assess(&self, c: &crate::backend::Conflict) -> PolicyOutcome {
        match self.0 {
            PolicyKind::Auto => PolicyOutcome::AutoResolve(Resolution {
                basis: Basis::Statement("方針で閉じる".into()),
            }),
            PolicyKind::Propose => PolicyOutcome::Propose(c.candidates.clone()),
        }
    }
}

async fn with_policy<B: Backend + 'static>(make: &impl Fn() -> B, k: PolicyKind) -> Ctx<B> {
    Ctx::new(Store::with_backend(make()).with_policy(Box::new(Fixed(k)))).await
}

/// 同一性の衝突を方針が黙って閉じることはできない。他の種別は閉じてよく、誰が閉じたかが残る。
async fn conflict_policy_rules<B: Backend + 'static>(make: &(impl Fn() -> B + Sync)) {
    let c = with_policy(make, PolicyKind::Auto).await;
    let a = c.ind("A", "x");
    match c
        .store
        .open_conflict(new_conflict(
            ConflictTarget::Individual(a.clone()),
            ConflictKind::Identity,
        ))
        .await
    {
        Err(Error::PolicyViolation(id)) => {
            // 衝突はキューに残り、接続の確定も止まる
            let open = amust(c.store.conflicts(ConflictStatus::Open)).await;
            assert!(open.iter().any(|x| x.id == id));
            let claim = amust(c.store.propose(
                &c.alice,
                vec![Candidate::ClaimIdentity {
                    a: a.clone(),
                    b: c.ind("B", "x"),
                    basis: Basis::Statement("同じ".into()),
                }],
            ))
            .await;
            ais_err(c.store.confirm(claim, &c.approver()), &Error::OpenConflict).await;
        }
        other => panic!("PolicyViolation を期待したが {other:?}"),
    }
    // 他の種別は方針が閉じてよい。解いた主体は方針の id
    let id = amust(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(a),
        ConflictKind::TypeMismatch,
    )))
    .await;
    let solved = amust(c.store.conflicts(ConflictStatus::Resolved)).await;
    let r = solved
        .iter()
        .find(|x| x.id == id)
        .and_then(|x| x.resolution.clone());
    assert_eq!(
        r.map(|r| r.resolved_by.as_str().to_string()),
        Some("policy:fixed".to_string())
    );
    // 確定層は変わらない
    assert_eq!(amust(c.store.version()).await, VersionNo(0));
}

/// 衝突は、結び付けた提案の確定と同じ単位で閉じ、却下・取り下げでは結び付けが外れて Open のまま残る。
async fn conflict_follows_its_proposal<B: Backend + 'static>(make: &(impl Fn() -> B + Sync)) {
    let c = with_policy(make, PolicyKind::Propose).await;
    let a = c.ind("A", "tanaka");
    async fn nc<B: Backend>(c: &Ctx<B>, a: &IndividualId) -> NewConflict {
        let fact = c.fact(a, "name", "田中", "p.1").await;
        NewConflict {
            target: ConflictTarget::Individual(a.clone()),
            kind: ConflictKind::SourceContradiction,
            candidates: vec![Candidate::AddFact(fact)],
            basis: vec![Basis::Statement("2 つの記録が食い違う".into())],
        }
    }
    // 方針の提案が却下されると、結び付けが外れて衝突は Open のまま残る
    let cid = amust(c.store.open_conflict(nc(&c, &a).await)).await;
    let open = amust(c.store.conflicts(ConflictStatus::Open)).await;
    let pid = open
        .iter()
        .find(|x| x.id == cid)
        .and_then(|x| x.pending_proposal)
        .unwrap_or_else(|| panic!("提案が結び付いていない"));
    amust(
        c.store
            .reject(pid, &c.approver(), Basis::Statement("採らない".into())),
    )
    .await;
    let open = amust(c.store.conflicts(ConflictStatus::Open)).await;
    let x = open
        .iter()
        .find(|x| x.id == cid)
        .unwrap_or_else(|| panic!("衝突が消えた"));
    assert_eq!(x.pending_proposal, None);
    assert_eq!(c.all_facts(None).await, 0);
    // 提案者は方針（エージェント）なので、人は承認でき、確定と同時に衝突が閉じる
    let cid2 = amust(c.store.open_conflict(nc(&c, &a).await)).await;
    let pid2 = amust(c.store.conflicts(ConflictStatus::Open))
        .await
        .iter()
        .find(|x| x.id == cid2)
        .and_then(|x| x.pending_proposal)
        .unwrap_or_else(|| panic!("提案が結び付いていない"));
    let ch = amust(c.store.confirm(pid2, &c.approver())).await;
    assert_eq!(ch.proposed_by.as_str(), "policy:fixed");
    let solved = amust(c.store.conflicts(ConflictStatus::Resolved)).await;
    let r = solved
        .iter()
        .find(|x| x.id == cid2)
        .and_then(|x| x.resolution.clone())
        .unwrap_or_else(|| panic!("衝突が閉じていない"));
    assert_eq!(r.resolved_by.as_str(), "bob");
    assert_eq!(
        r.proposed_by.as_ref().map(|a| a.as_str()),
        Some("policy:fixed")
    );
    assert_eq!(c.all_facts(None).await, 1);
}

async fn proposal_transitions_are_exclusive<B: Backend>(c: &Ctx<B>) {
    let a = c.ind("A", "x");
    let p = async |c: &Ctx<B>, v: &str| {
        let f = c.fact(&a, "name", v, "p.1").await;
        amust(c.store.propose(&c.alice, vec![Candidate::AddFact(f)])).await
    };
    // 提案者だけが取り下げられる
    let id = p(c, "1").await;
    ais_err(c.store.withdraw(id, &c.bob), &Error::NotProposer).await;
    amust(c.store.withdraw(id, &c.alice)).await;
    // 取り下げた提案は確定できず、再び遷移もしない
    ais_err(
        c.store.confirm(id, &c.approver()),
        &Error::ProposalNotOpen(id),
    )
    .await;
    ais_err(c.store.withdraw(id, &c.alice), &Error::ProposalNotOpen(id)).await;
    // 却下した提案は確定できない
    let id2 = p(c, "2").await;
    amust(
        c.store
            .reject(id2, &c.approver(), Basis::Statement("採らない".into())),
    )
    .await;
    ais_err(
        c.store.confirm(id2, &c.approver()),
        &Error::ProposalNotOpen(id2),
    )
    .await;
    assert_eq!(c.all_facts(None).await, 0);
    assert_eq!(amust(c.store.version()).await, VersionNo(0));
    // 採番は重ならない
    let id3 = p(c, "3").await;
    assert!(id3 > id2 && id2 > id);
    // 存在しない提案
    match c.store.confirm(ProposalId(9999), &c.approver()).await {
        Err(Error::NotFound(_)) => {}
        other => panic!("NotFound を期待したが {other:?}"),
    }
}

/// `Backend` の契約を `Store` の外から直接確かめる（契約 2・3・8・9）。
async fn apply_contracts<B: Backend>(c: &Ctx<B>) {
    let a = c.ind("A", "x");
    let id = amust(c.store.propose(
        &c.alice,
        vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1").await)],
    ))
    .await;
    let fact = c.fact(&a, "name", "田中", "p.1").await;
    let cs = || ChangeSet {
        proposal: id,
        proposed_by: aid("alice"),
        decided_by: aid("bob"),
        at: 0,
        kinds: vec![ChangeKind::Facts],
        add_facts: vec![fact.clone()],
        retract_facts: vec![],
        claims: vec![],
        revokes: vec![],
        splits: vec![],
        type_splits: vec![],
        resolve_conflicts: vec![],
        guards: vec![],
    };
    // 契約 3: expected が違えば何も書かず Stale
    assert_eq!(
        c.store.backend().apply(cs(), VersionNo(5)).await.err(),
        Some(BackendError::Stale {
            expected: VersionNo(5),
            actual: VersionNo(0)
        })
    );
    assert_eq!(c.all_facts(None).await, 0);
    assert_eq!(amust(c.store.version()).await, VersionNo(0));
    // 契約 9: 前提が破れていれば何も書かず OpenConflict
    amust(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(a.clone()),
        ConflictKind::Identity,
    )))
    .await;
    let mut guarded = cs();
    guarded.guards.push(crate::backend::ConflictGuard {
        target: ConflictTarget::Individual(a.clone()),
        kind: None,
    });
    assert_eq!(
        c.store.backend().apply(guarded, VersionNo(0)).await.err(),
        Some(BackendError::OpenConflict(ConflictTarget::Individual(
            a.clone()
        )))
    );
    assert_eq!(c.all_facts(None).await, 0);
    // 契約 1: 途中で失敗したら何も残らない（2 件目が重複 → 1 件目も書かれない）
    let mut dup = cs();
    dup.add_facts.push(c.fact(&a, "name", "田中", "p.1").await);
    assert_eq!(
        c.store.backend().apply(dup, VersionNo(0)).await.err(),
        Some(BackendError::AlreadyConfirmed)
    );
    assert_eq!(c.all_facts(None).await, 0);
    assert_eq!(amust(c.store.proposals(ProposalState::Open)).await.len(), 1);
    // 契約 2: 成功で版がちょうど 1 つ進む
    let applied = must(c.store.backend().apply(cs(), VersionNo(0)).await);
    assert_eq!(applied.change.version, VersionNo(1));
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
    // 契約 8: 確定済みの提案は、同じ ChangeSet でも二度は確定できない
    assert_eq!(
        c.store.backend().apply(cs(), VersionNo(1)).await.err(),
        Some(BackendError::ProposalNotOpen(id))
    );
    // 契約 8: close_proposal は Confirmed への遷移を受けない
    assert!(
        c.store
            .backend()
            .close_proposal(
                id,
                ProposalState::Confirmed,
                crate::backend::ProposalDecision {
                    by: aid("bob"),
                    reason: None,
                    at: 0,
                }
            )
            .await
            .is_err()
    );
}

/// 取り消しの提案に結び付いた衝突は、その提案の確定を止めない（契約 9）。結び付いていない別の衝突は止める。
async fn apply_closing_conflict_does_not_block<B: Backend + 'static>(
    make: &(impl Fn() -> B + Sync),
) {
    let c = with_policy(make, PolicyKind::Propose).await;
    c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: c.ind("A", "x"),
        b: c.ind("B", "x"),
        basis: Basis::Statement("同じ".into()),
    }])
    .await;
    let link = amust(c.store.links(active(), None)).await[0].id;
    let revoke = || Candidate::RevokeIdentity {
        link,
        basis: Basis::Statement("違った".into()),
    };
    let nc = |kind: &str| NewConflict {
        target: ConflictTarget::Link(link),
        kind: ConflictKind::Other(kind.into()),
        candidates: vec![revoke()],
        basis: vec![Basis::Statement("検算で見つかった".into())],
    };
    async fn pending<B: Backend>(c: &Ctx<B>, id: ConflictId) -> ProposalId {
        amust(c.store.conflicts(ConflictStatus::Open))
            .await
            .iter()
            .find(|x| x.id == id)
            .and_then(|x| x.pending_proposal)
            .unwrap_or_else(|| panic!("提案が結び付いていない"))
    }
    let mine = amust(c.store.open_conflict(nc("この提案で閉じる"))).await;
    let mine_p = pending(&c, mine).await;
    let other = amust(c.store.open_conflict(nc("別の衝突"))).await;
    let other_p = pending(&c, other).await;
    // 別の衝突が開いている間は、自分の衝突を閉じる提案でも止まる（何も書かない）
    ais_err(c.store.confirm(mine_p, &c.approver()), &Error::OpenConflict).await;
    assert_eq!(amust(c.store.links(active(), None)).await.len(), 1);
    // 別の衝突の提案を却下して結び付けを外し、手で閉じる
    amust(
        c.store
            .reject(other_p, &c.approver(), Basis::Statement("採らない".into())),
    )
    .await;
    amust(c.store.resolve_conflict(
        other,
        &c.approver(),
        Resolution {
            basis: Basis::Statement("確認した".into()),
        },
    ))
    .await;
    // 開いているのが自分の衝突だけなら、確定は通り、同じ単位で衝突が閉じる
    amust(c.store.confirm(mine_p, &c.approver())).await;
    assert!(amust(c.store.links(active(), None)).await.is_empty());
    assert!(
        amust(c.store.conflicts(ConflictStatus::Open))
            .await
            .is_empty()
    );
}

/// 別のストアが発行した `Source`（このストアに登録の無い記録を指す）は、`apply` が拒む（規範の核 第 3 項）。
/// 事実の出典と、接続・取り消しの根拠の `Basis::Source` の 2 経路を確かめる。
async fn apply_rejects_unregistered_source<B: Backend + 'static>(make: &(impl Fn() -> B + Sync)) {
    let c = Ctx::new(Store::with_backend(make())).await;
    let other = Ctx::new(Store::with_backend(make())).await;
    amust(other.store.register_record(NewRecord {
        body: "別のストアだけの原文".as_bytes().to_vec(),
        origin: "test/other".into(),
        content_hash: "other".into(),
    }))
    .await;
    let foreign = amust(other.store.source(&rid("other"), loc("p.1"))).await;
    let a = c.ind("A", "x");
    let b = c.ind("B", "x");
    let id = amust(c.store.propose(
        &c.alice,
        vec![Candidate::AddFact(c.fact(&a, "name", "田中", "p.1").await)],
    ))
    .await;
    let base = || ChangeSet {
        proposal: id,
        proposed_by: aid("alice"),
        decided_by: aid("bob"),
        at: 0,
        kinds: vec![ChangeKind::Facts],
        add_facts: vec![],
        retract_facts: vec![],
        claims: vec![],
        revokes: vec![],
        splits: vec![],
        type_splits: vec![],
        resolve_conflicts: vec![],
        guards: vec![],
    };
    let want = Some(BackendError::UnknownRecord(rid("other")));
    // 事実の出典
    let mut by_fact = base();
    by_fact.add_facts.push(Fact::new(
        a.iri(),
        iri("urn:test:name"),
        Term::Literal(Literal::Plain("田中".into())),
        foreign.clone(),
    ));
    assert_eq!(
        c.store.backend().apply(by_fact, VersionNo(0)).await.err(),
        want
    );
    // 接続の根拠
    let mut by_claim = base();
    by_claim.kinds = vec![ChangeKind::IdentityClaim];
    by_claim.claims.push(NewLink {
        a,
        b,
        basis: Basis::Source(foreign),
    });
    assert_eq!(
        c.store.backend().apply(by_claim, VersionNo(0)).await.err(),
        want
    );
    // どちらも何も書かず、提案は Open のまま
    assert_eq!(c.all_facts(None).await, 0);
    assert!(amust(c.store.links(all_links(), None)).await.is_empty());
    assert_eq!(amust(c.store.version()).await, VersionNo(0));
    assert_eq!(amust(c.store.proposals(ProposalState::Open)).await.len(), 1);
}

/// 同じ事実を同時に確定しようとしても、有効な行は 1 つだけ（契約 7・8）。
async fn concurrent_confirms_keep_one_active_row<B: Backend + 'static>(
    make: &(impl Fn() -> B + Sync),
) {
    let c = Ctx::new(Store::with_backend(make())).await;
    let a = c.ind("A", "x");
    let mut ids: Vec<ProposalId> = Vec::new();
    for _ in 0..8 {
        let f = c.fact(&a, "name", "田中", "p.1").await;
        ids.push(amust(c.store.propose(&c.alice, vec![Candidate::AddFact(f)])).await);
    }
    let approver = c.approver();
    let results: Vec<Result<Change, Error>> = std::thread::scope(|s| {
        let hs: Vec<_> = ids
            .iter()
            .map(|id| s.spawn(|| block_on(c.store.confirm(*id, &approver))))
            .collect();
        hs.into_iter()
            .map(|h| h.join().unwrap_or_else(|_| panic!("スレッドが落ちた")))
            .collect()
    });
    let ok = results.iter().filter(|r| r.is_ok()).count();
    assert_eq!(ok, 1, "{results:?}");
    assert!(
        results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| *e == Error::AlreadyConfirmed)
    );
    assert_eq!(c.all_facts(None).await, 1);
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
}

/// 書き出しは、出典を落とさない（出典ごとのグラフに入り、版を指定すれば過去の断面が出る）。
async fn export_keeps_sources<B: Backend>(c: &Ctx<B>) {
    use crate::backend::ExportFormat;
    let a = c.ind("A", "tanaka");
    let f = c.fact(&a, "name", "田中", "p.1").await;
    c.propose_confirm(vec![Candidate::AddFact(f.clone())]).await;
    c.propose_confirm(vec![Candidate::Retract {
        key: f.key(),
        basis: c.src("r2", "p.9").await,
    }])
    .await;
    for fmt in [
        ExportFormat::NQuads,
        ExportFormat::TriG,
        ExportFormat::JsonLd,
    ] {
        let now = amust(c.store.export(fmt, None)).await;
        let past = amust(c.store.export(fmt, Some(VersionNo(1)))).await;
        let past = String::from_utf8_lossy(&past).into_owned();
        assert!(!past.is_empty());
        // 出典の記録と位置が、グラフの名前として残る
        assert!(past.contains("r1") && past.contains("p.1"), "{past}");
        assert!(past.contains("田中"), "{past}");
        // 取り下げたあとの最新には、その事実が出ない
        assert!(!String::from_utf8_lossy(&now).contains("田中"));
    }
}

/// 書き出しを標準の読み手（Oxigraph の `RdfParser`）で読み戻し、事実ごとの出典・「記録なし」の印・
/// 断定の有無を取り出す（#22 提案 1・3）。Turtle・JSON-LD（単一グラフ）には断定の三つ組を入れない。
async fn export_statements_read_back<B: Backend>(c: &Ctx<B>) {
    use crate::backend::ExportFormat;
    use oxigraph::io::{JsonLdProfileSet, RdfFormat, RdfParser};
    use oxigraph::model::{NamedNodeRef, Term as T};
    use oxigraph::store::Store as OxStore;

    const EX: &str = "urn:ontologic:export#";
    const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let a = c.ind("A", "tanaka");
    let name = c.fact(&a, "name", "田中", "p.1").await;
    let nr = Fact::new(
        a.iri(),
        iri("urn:test:assignee"),
        Term::NoRecord,
        c.src("r1", "p.2").await,
    );
    c.propose_confirm(vec![
        Candidate::AddFact(name.clone()),
        Candidate::AddFact(nr),
    ])
    .await;
    for (fmt, rf, graphs) in [
        (ExportFormat::Turtle, RdfFormat::Turtle, false),
        (
            ExportFormat::JsonLd,
            RdfFormat::JsonLd {
                profile: JsonLdProfileSet::empty(),
            },
            false,
        ),
        (ExportFormat::TriG, RdfFormat::TriG, true),
    ] {
        let bytes = amust(c.store.export(fmt, None)).await;
        let g = must(OxStore::new());
        must(g.load_from_slice(RdfParser::from_format(rf), bytes.as_slice()));
        let n = |s: &str| NamedNodeRef::new_unchecked(s).into_owned();
        let stmt = n(&format!("{RDF}Statement"));
        let rdf_type = n(&format!("{RDF}type"));
        let objs = |s: &oxigraph::model::NamedNode, p: &str| -> Vec<T> {
            g.quads_for_pattern(Some(s.into()), Some(n(p).as_ref()), None, None)
                .map(|q| must(q).object)
                .collect()
        };
        let rows: Vec<_> = g
            .quads_for_pattern(
                None,
                Some(rdf_type.as_ref()),
                Some(stmt.as_ref().into()),
                None,
            )
            .map(|q| match must(q).subject {
                oxigraph::model::NamedOrBlankNode::NamedNode(x) => x,
                other => panic!("行が名前つきでない: {other}"),
            })
            .collect();
        assert_eq!(rows.len(), 2, "{fmt:?}");
        let mut seen_no_record = false;
        for r in &rows {
            // 事実ごとに、出典の記録と位置を持つ
            let src = objs(r, &format!("{EX}source"));
            assert_eq!(src.len(), 1, "{fmt:?}");
            let T::NamedNode(src) = &src[0] else {
                panic!("出典が IRI でない")
            };
            let rec = objs(src, &format!("{EX}record"));
            assert_eq!(rec.len(), 1);
            assert!(rec[0].to_string().contains("r1"), "{fmt:?}");
            assert_eq!(objs(src, &format!("{EX}location")).len(), 1);
            assert_eq!(objs(r, &format!("{EX}introduced")).len(), 1);
            let o = objs(r, &format!("{RDF}object"));
            assert_eq!(o.len(), 1);
            if o[0].to_string() == format!("<{EX}NoRecord>") {
                seen_no_record = true;
                // 「記録なし」は専用の印で、空リテラルではない
                assert_eq!(
                    objs(&n(&format!("{EX}NoRecord")), &format!("{RDF}type")),
                    vec![T::NamedNode(n(&format!("{EX}NoRecordMarker")))]
                );
            }
        }
        assert!(seen_no_record, "{fmt:?}");
        // 断定の三つ組（主語 test:name 田中）が、グラフの無い形式には出ない
        let asserted = g
            .quads_for_pattern(None, Some(n("urn:test:name").as_ref()), None, None)
            .count();
        assert_eq!(asserted, usize::from(graphs), "{fmt:?}");
    }
}

/// 層・接続・履歴・版の書き出し（#22 提案 2・4）。提案は断定せず、接続は `owl:sameAs` にせず、
/// 履歴の入口から取り下げ済みの行と取り消した接続が読み戻せる。
#[allow(
    clippy::too_many_lines,
    reason = "書き出しの層ごとの部品を 1 か所で読めるようにする"
)]
async fn export_layers_links_history<B: Backend>(c: &Ctx<B>) {
    use crate::backend::ExportFormat;
    use oxigraph::io::{JsonLdProfileSet, RdfFormat, RdfParser};
    use oxigraph::model::{NamedNode, NamedNodeRef, Term as T};
    use oxigraph::store::Store as OxStore;

    const EX: &str = "urn:ontologic:export#";
    const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let a = c.ind("A", "tanaka");
    let b = c.ind("B", "tanaka");
    let d = c.ind("D", "tanaka");
    let name = c.fact(&a, "name", "田中", "p.1").await;
    let age = c.fact(&a, "age", "40", "p.2").await;
    c.propose_confirm(vec![
        Candidate::AddFact(name.clone()),
        Candidate::AddFact(age),
    ])
    .await; // v1
    c.propose_confirm(vec![Candidate::Retract {
        key: name.key(),
        basis: c.src("r2", "p.9").await,
    }])
    .await; // v2
    let basis = Basis::Source(c.src("r1", "p.3").await);
    c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: a.clone(),
        b: b.clone(),
        basis: basis.clone(),
    }])
    .await; // v3
    let link1 = amust(c.store.links(active(), None)).await[0].id;
    c.propose_confirm(vec![Candidate::RevokeIdentity {
        link: link1,
        basis: Basis::Statement("別人".into()),
    }])
    .await; // v4
    c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: a.clone(),
        b: d.clone(),
        basis: basis.clone(),
    }])
    .await; // v5
    // 開いた提案（確定していない）
    let open = c.fact(&a, "proposedp", "未確認", "p.4").await;
    amust(c.store.propose(
        &c.alice,
        vec![
            Candidate::AddFact(open),
            Candidate::ClaimIdentity {
                a: b.clone(),
                b: d.clone(),
                basis: Basis::Statement("同じ人".into()),
            },
        ],
    ))
    .await;

    let n = |s: &str| NamedNodeRef::new_unchecked(s).into_owned();
    let load = |bytes: &[u8], rf: RdfFormat| {
        let g = must(OxStore::new());
        must(g.load_from_slice(RdfParser::from_format(rf), bytes));
        g
    };
    let of_type = |g: &OxStore, cls: &str| -> Vec<NamedNode> {
        g.quads_for_pattern(
            None,
            Some(n(&format!("{RDF}type")).as_ref()),
            Some(n(&format!("{EX}{cls}")).as_ref().into()),
            None,
        )
        .map(|q| match must(q).subject {
            oxigraph::model::NamedOrBlankNode::NamedNode(x) => x,
            other => panic!("名前つきでない: {other}"),
        })
        .collect()
    };
    let int_of = |g: &OxStore, s: &NamedNode, p: &str| -> Vec<String> {
        g.quads_for_pattern(
            Some(s.into()),
            Some(n(&format!("{EX}{p}")).as_ref()),
            None,
            None,
        )
        .map(|q| match must(q).object {
            T::Literal(l) => l.value().to_string(),
            o => panic!("{o}"),
        })
        .collect()
    };

    for (fmt, rf, graphs) in [
        (ExportFormat::Turtle, RdfFormat::Turtle, false),
        (
            ExportFormat::JsonLd,
            RdfFormat::JsonLd {
                profile: JsonLdProfileSet::empty(),
            },
            false,
        ),
        (ExportFormat::TriG, RdfFormat::TriG, true),
        (ExportFormat::NQuads, RdfFormat::NQuads, true),
    ] {
        let now = amust(c.store.export(fmt, None)).await;
        let past = amust(c.store.export(fmt, Some(VersionNo(1)))).await;
        let hist = amust(c.store.export_history(fmt)).await;
        // どのファイルにも、同一性を導く OWL の語が無い（規範の核 第 4 項）
        for bytes in [&now, &past, &hist] {
            let t = String::from_utf8_lossy(bytes);
            assert!(
                !t.contains("sameAs") && !t.contains("FunctionalProperty"),
                "{fmt:?}"
            );
            assert!(
                !t.contains("InverseFunctional") && !t.contains("hasKey"),
                "{fmt:?}"
            );
        }

        // いまの断面
        let g = load(&now, rf);
        let confirmed = of_type(&g, "ConfirmedFact");
        assert_eq!(confirmed.len(), 1, "{fmt:?}"); // 取り下げ済みの 田中 は含めない
        assert!(confirmed[0].as_str().contains(":e:row:"));
        let proposed = of_type(&g, "ProposedFact");
        assert_eq!(proposed.len(), 1, "{fmt:?}");
        assert!(proposed[0].as_str().contains(":e:proposal:"));
        assert!(!proposed[0].as_str().contains(":e:row:"));
        assert!(!confirmed.contains(&proposed[0])); // 提案と確定は別のノード
        assert_eq!(int_of(&g, &proposed[0], "proposalState"), vec!["Open"]);
        assert_eq!(of_type(&g, "ProposedIdentityClaim").len(), 1, "{fmt:?}");
        let links = of_type(&g, "IdentityLink");
        assert_eq!(links.len(), 1, "{fmt:?}"); // 取り消した接続は含めない
        assert!(int_of(&g, &links[0], "revoked").is_empty());
        // 提案の段階の主張は接続にならない（接続は確定した 1 本だけ）
        let doc = n("urn:ontologic:e:export");
        assert_eq!(int_of(&g, &doc, "asOfVersion"), vec!["5"], "{fmt:?}");
        // 提案の事実は断定の三つ組に出ない。確定した事実は、グラフのある形式にだけ出る
        let asserted = |g: &OxStore, p: &str| {
            g.quads_for_pattern(None, Some(n(p).as_ref()), None, None)
                .count()
        };
        assert_eq!(asserted(&g, "urn:test:proposedp"), 0, "{fmt:?}");
        assert_eq!(asserted(&g, "urn:test:age"), usize::from(graphs), "{fmt:?}");
        if graphs {
            // 層は名前つきグラフにも分かれる
            let in_layer = |cls: &str, layer: &str| {
                let node = of_type(&g, cls).remove(0);
                g.quads_for_pattern(
                    Some((&node).into()),
                    None,
                    None,
                    Some(n(&format!("urn:ontologic:layer:{layer}")).as_ref().into()),
                )
                .count()
                    > 0
            };
            assert!(in_layer("ConfirmedFact", "confirmed"));
            assert!(in_layer("ProposedFact", "proposed"));
        }

        // 往復: 行の値が、保存した値と同じに読み戻せる
        let stored = amust(c.store.facts(&FactQuery::default(), None)).await;
        assert_eq!(stored.len(), 1);
        let row = &confirmed[0];
        assert_eq!(
            int_of(&g, row, "introduced"),
            vec![stored[0].introduced.0.to_string()]
        );
        assert_eq!(
            int_of(&g, row, "change"),
            vec![stored[0].change.0.to_string()]
        );
        assert!(int_of(&g, row, "retracted").is_empty());

        // 版を指定した書き出しは、確定層だけで、版が書かれる
        let gp = load(&past, rf);
        assert_eq!(int_of(&gp, &doc, "asOfVersion"), vec!["1"], "{fmt:?}");
        assert_eq!(of_type(&gp, "ConfirmedFact").len(), 2, "{fmt:?}");
        assert!(of_type(&gp, "ProposedFact").is_empty());
        assert!(of_type(&gp, "ProposedIdentityClaim").is_empty());
        // 版 1 より後の取り下げ（版 2）は書かない
        for r in of_type(&gp, "ConfirmedFact") {
            assert!(int_of(&gp, &r, "retracted").is_empty(), "{fmt:?}");
        }
        // 版 3 の断面: 版 4 の取り消しは書かない
        let g3 = load(&amust(c.store.export(fmt, Some(VersionNo(3)))).await, rf);
        let links3 = of_type(&g3, "IdentityLink");
        assert_eq!(links3.len(), 1, "{fmt:?}");
        assert!(int_of(&g3, &links3[0], "revoked").is_empty(), "{fmt:?}");
        // まだ無い版はエラー
        assert!(
            c.store.export(fmt, Some(VersionNo(6))).await.is_err(),
            "{fmt:?}"
        );

        // 履歴: 取り下げ済みの行と取り消した接続が読み戻せる。提案は含まず、どの行も断定しない
        let gh = load(&hist, rf);
        let rows = of_type(&gh, "ConfirmedFact");
        assert_eq!(rows.len(), 2, "{fmt:?}");
        let retracted: Vec<_> = rows
            .iter()
            .filter(|r| !int_of(&gh, r, "retracted").is_empty())
            .collect();
        assert_eq!(retracted.len(), 1, "{fmt:?}");
        assert_eq!(int_of(&gh, retracted[0], "retracted"), vec!["2"]);
        assert_eq!(of_type(&gh, "IdentityLink").len(), 2, "{fmt:?}");
        let revoked = of_type(&gh, "IdentityLink")
            .into_iter()
            .filter(|l| !int_of(&gh, l, "revoked").is_empty())
            .count();
        assert_eq!(revoked, 1, "{fmt:?}");
        assert!(of_type(&gh, "ProposedFact").is_empty());
        assert_eq!(asserted(&gh, "urn:test:name"), 0, "{fmt:?}");
        assert_eq!(asserted(&gh, "urn:test:age"), 0, "{fmt:?}");
        assert_eq!(int_of(&gh, &doc, "includesHistory"), vec!["true"]);
        assert_eq!(int_of(&gh, &doc, "asOfVersion"), vec!["5"], "{fmt:?}");
    }
}

/// `ChangeType` の提案の `add` が複数あるとき、事実ごとに別のノードで書き出す（混ざると別々の事実が 1 つの主張になる）。
async fn export_type_change_facts_are_separate_nodes<B: Backend>(c: &Ctx<B>) {
    use crate::backend::ExportFormat;
    use oxigraph::io::{RdfFormat, RdfParser};
    use oxigraph::model::{NamedNodeRef, Term as T};
    use oxigraph::store::Store as OxStore;

    const EX: &str = "urn:ontologic:export#";
    const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let t = tid("Task");
    let mk = |v: &str, s| {
        Fact::new(
            t.iri(),
            iri("urn:test:property"),
            Term::Literal(Literal::Plain(v.into())),
            s,
        )
    };
    let f0 = mk("old", c.src("r1", "p.0").await);
    c.propose_confirm(vec![Candidate::ChangeType(TypeChange {
        type_id: t.clone(),
        add: vec![f0.clone()],
        retract: vec![],
        basis: c.src("r1", "p.0").await,
    })])
    .await;
    let f1 = mk("assignee", c.src("r1", "p.1").await);
    let f2 = mk("owner", c.src("r2", "p.2").await);
    amust(c.store.propose(
        &c.alice,
        vec![Candidate::ChangeType(TypeChange {
            type_id: t,
            add: vec![f1, f2],
            retract: vec![f0.key()],
            basis: c.src("r1", "p.1").await,
        })],
    ))
    .await;
    let bytes = amust(c.store.export(ExportFormat::Turtle, None)).await;
    let g = must(OxStore::new());
    must(g.load_from_slice(RdfParser::from_format(RdfFormat::Turtle), bytes.as_slice()));
    let n = |s: String| NamedNodeRef::new_unchecked(&s).into_owned();
    let nodes: Vec<_> = g
        .quads_for_pattern(
            None,
            Some(n(format!("{RDF}type")).as_ref()),
            Some(n(format!("{EX}ProposedFact")).as_ref().into()),
            None,
        )
        .map(|q| must(q).subject)
        .collect();
    assert_eq!(nodes.len(), 2);
    for node in nodes {
        // 各ノードの目的語は 1 つだけ
        let objs: Vec<T> = g
            .quads_for_pattern(
                Some(node.as_ref()),
                Some(n(format!("{RDF}object")).as_ref()),
                None,
                None,
            )
            .map(|q| must(q).object)
            .collect();
        assert_eq!(objs.len(), 1, "{node}");
    }
    // c:{k} は ProposedTypeChange の型を持つ
    let tc = g
        .quads_for_pattern(
            None,
            Some(n(format!("{RDF}type")).as_ref()),
            Some(n(format!("{EX}ProposedTypeChange")).as_ref().into()),
            None,
        )
        .count();
    assert_eq!(tc, 1);
    // 取り下げ側の r:{j} にも proposedBy・proposalState がある
    let rs: Vec<_> = g
        .quads_for_pattern(
            None,
            Some(n(format!("{RDF}type")).as_ref()),
            Some(n(format!("{EX}ProposedRetraction")).as_ref().into()),
            None,
        )
        .map(|q| must(q).subject)
        .collect();
    assert_eq!(rs.len(), 1);
    for p in ["proposedBy", "proposalState"] {
        let c = g
            .quads_for_pattern(
                Some(rs[0].as_ref()),
                Some(n(format!("{EX}{p}")).as_ref()),
                None,
                None,
            )
            .count();
        assert_eq!(c, 1, "{p}");
    }
}

// ---- 分解（#21。契約 10） ----

fn obj_fact(c_src: Source, s: &IndividualId, p: &str, o: &IndividualId) -> Fact {
    Fact::new(
        s.iri(),
        iri(format!("urn:test:{p}")),
        Term::Iri(o.iri()),
        c_src,
    )
}

fn stmt(s: &str) -> Basis {
    must(Basis::statement(s))
}

/// 混ざった個体を割る。出典の規則で振り分け、決まらない行は `ambiguous`、当たらない行は `unassigned`。
/// 目的語の位置の事実と自己参照の行は部分の IRI に置き換わり、前の版の断面は変わらない。
async fn split_routes_facts_by_source<B: Backend>(c: &Ctx<B>) {
    let x = c.ind("A", "tanaka");
    let (p1, p2) = (c.ind("A", "tanaka-1"), c.ind("A", "tanaka-2"));
    let y = c.ind("A", "yamada");
    let n1 = c.fact(&x, "name", "田中", "p.1").await; // r1
    let n2 = c.fact(&x, "age", "40", "p.2").await; // r1
    let m1 = Fact::new(
        x.iri(),
        iri("urn:test:name"),
        Term::Literal(Literal::Plain("田中 B".into())),
        c.src("r2", "p.1").await,
    );
    let m2 = Fact::new(
        x.iri(),
        iri("urn:test:age"),
        Term::Literal(Literal::Plain("41".into())),
        c.src("r2", "p.2").await,
    );
    let obj = obj_fact(c.src("r2", "p.3").await, &y, "boss", &x); // 目的語の位置
    let selfref = obj_fact(c.src("r2", "p.4").await, &x, "knows", &x); // 自己参照
    let facts = [&n1, &n2, &m1, &m2, &obj, &selfref];
    c.propose_confirm(
        facts
            .iter()
            .map(|f| Candidate::AddFact((*f).clone()))
            .collect(),
    )
    .await; // v1
    let before = amust(
        c.store
            .export(crate::backend::ExportFormat::NQuads, Some(VersionNo(1))),
    )
    .await;

    // 規則: r1 全体 → p1、r2 の p.3 → p2、r2 全体 → p2 と p1（r2 の p.3 は両方に当たる）
    let plan = amust(c.store.plan_split(
        &x,
        vec![
            SplitRule {
                part: p1.clone(),
                source: SourceSelector::Record(rid("r1")),
            },
            SplitRule {
                part: p2.clone(),
                source: SourceSelector::Record(rid("r2")),
            },
            SplitRule {
                part: p1.clone(),
                source: SourceSelector::Location(rid("r2"), loc("p.3")),
            },
        ],
    ))
    .await;
    // r2 の p.3 は p1・p2 の両方に当たる → ambiguous。黙って選ばない
    assert_eq!(plan.ambiguous.len(), 1);
    assert_eq!(plan.ambiguous[0].0, obj.key());
    assert_eq!(plan.ambiguous[0].1.len(), 2);
    assert!(plan.unassigned.is_empty());
    let part_of = |id: &IndividualId| {
        plan.spec_parts
            .iter()
            .find(|p| p.id == *id)
            .map(|p| p.facts.clone())
            .unwrap_or_default()
    };
    assert_eq!(part_of(&p1), vec![n1.key(), n2.key()]);
    // 人が決めて（目的語の行は p2 へ）SplitSpec を作る。ambiguous が残るうちは提案が作れない形ではないが、
    // 振り分けなかった行は SplitIncomplete で拒まれる（次の試験）
    let spec = SplitSpec {
        individual: x.clone(),
        parts: vec![
            SplitPart {
                id: p1.clone(),
                facts: vec![n1.key(), n2.key()],
            },
            SplitPart {
                id: p2.clone(),
                facts: vec![m1.key(), m2.key(), obj.key(), selfref.key()],
            },
        ],
        basis: stmt("A部の田中と B部の田中が混ざっていた"),
    };
    let ch = c.propose_confirm(vec![Candidate::Split(spec)]).await; // v2
    assert_eq!(ch.version, VersionNo(2));
    assert_eq!(ch.kinds, vec![ChangeKind::Split]);

    // 版 2: 元の個体には何も付かず、部分に出典・目的語つきで移っている
    let now = |s: IndividualId| async move {
        let q = FactQuery {
            subject: Some(s.iri()),
            predicate: None,
        };
        amust(c.store.facts(&q, None)).await
    };
    assert!(now(x.clone()).await.is_empty());
    let r1: Vec<_> = now(p1.clone()).await.into_iter().map(|r| r.fact).collect();
    assert_eq!(r1.len(), 2);
    assert!(r1.iter().all(|f| f.source().record() == &rid("r1")));
    let r2 = now(p2.clone()).await;
    assert_eq!(r2.len(), 3); // name, age, 自己参照
    assert!(r2.iter().all(|r| r.introduced == VersionNo(2)));
    assert!(r2.iter().all(|r| r.fact.source().record() == &rid("r2")));
    // 自己参照は、両方の位置が同じ部分になる
    let sr = r2
        .iter()
        .find(|r| r.fact.predicate() == &iri("urn:test:knows"))
        .map(|r| r.fact.clone())
        .unwrap_or_else(|| panic!("自己参照の行が無い"));
    assert_eq!(sr.subject(), &p2.iri());
    assert_eq!(sr.object(), &Term::Iri(p2.iri()));
    // 目的語の位置: y → boss → p2
    let by = now(y.clone()).await;
    assert_eq!(by.len(), 1);
    assert_eq!(by[0].fact.object(), &Term::Iri(p2.iri()));
    assert_eq!(by[0].fact.source().location(), &loc("p.3"));

    // 分解の前の版は書き換わらない
    let after = amust(
        c.store
            .export(crate::backend::ExportFormat::NQuads, Some(VersionNo(1))),
    )
    .await;
    assert_eq!(before, after);
    let old = amust(c.store.facts(
        &FactQuery {
            subject: Some(x.iri()),
            predicate: None,
        },
        Some(VersionNo(1)),
    ))
    .await;
    assert_eq!(old.len(), 5); // 主語の位置 4 行 + 自己参照
    assert_eq!(c.all_facts(Some(VersionNo(1))).await, 6);

    // 系譜: splits() と export_history の両方から読める
    let recs = amust(c.store.splits(None)).await;
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0].individual, x);
    assert_eq!(recs[0].version, VersionNo(2));
    assert_eq!(recs[0].proposed_by, aid("alice"));
    assert_eq!(recs[0].decided_by, aid("bob"));
    assert_eq!(recs[0].parts, vec![(p1.clone(), 2), (p2.clone(), 4)]);
    assert!(matches!(recs[0].basis, Basis::Statement(_)));
    assert!(amust(c.store.splits(Some(VersionNo(2)))).await.is_empty());
    let hist = amust(c.store.export_history(crate::backend::ExportFormat::NQuads)).await;
    let hist = String::from_utf8_lossy(&hist);
    assert!(hist.contains("urn:ontologic:export#Split>"), "{hist}");
    // 系譜は 1 件の Split と、部分 2 つの SplitPart で書かれる
    assert_eq!(hist.matches("urn:ontologic:export#Split>").count(), 1);
    assert_eq!(hist.matches("urn:ontologic:export#SplitPart>").count(), 2);
    assert!(!hist.contains("sameAs"));
    // 系譜は事実にならない（ConfirmedFact の行は、この試験で確定した事実の行だけ。取り下げ済みも履歴に残る。数は実測）
    assert_eq!(
        hist.matches("urn:ontologic:export#ConfirmedFact").count(),
        13
    );
}

/// 拒否: 形の誤り、振り分け漏れ、既存の個体への流し込み、提案者＝承認者、開いた衝突。どれも何も書かない。
#[allow(
    clippy::too_many_lines,
    reason = "拒否の種類ごとの試験を 1 か所で読めるようにする"
)]
async fn split_rejections<B: Backend>(c: &Ctx<B>) {
    let x = c.ind("A", "tanaka");
    let (p1, p2, other) = (c.ind("A", "t1"), c.ind("A", "t2"), c.ind("A", "other"));
    let f1 = c.fact(&x, "name", "田中", "p.1").await;
    let f2 = c.fact(&x, "age", "40", "p.2").await;
    let f3 = c.fact(&x, "role", "PM", "p.3").await;
    let o1 = c.fact(&other, "name", "別人", "p.5").await;
    c.propose_confirm(vec![
        Candidate::AddFact(f1.clone()),
        Candidate::AddFact(f2.clone()),
        Candidate::AddFact(f3.clone()),
        Candidate::AddFact(o1.clone()),
    ])
    .await; // v1
    let split = |parts: Vec<SplitPart>, basis: Basis| {
        Candidate::Split(SplitSpec {
            individual: x.clone(),
            parts,
            basis,
        })
    };
    let part = |id: &IndividualId, facts: Vec<&Fact>| SplitPart {
        id: id.clone(),
        facts: facts.into_iter().map(Fact::key).collect(),
    };
    let b = || stmt("混ざっている");
    let shape = |cand: Candidate| async {
        let r = c.store.propose(&c.alice, vec![cand]).await;
        assert!(matches!(r, Err(Error::InvalidInput(_))), "{r:?}");
    };

    // 形の誤り（propose で拒む）
    shape(split(vec![part(&p1, vec![&f1, &f2])], b())).await; // 部分が 1 つ
    shape(split(vec![part(&p1, vec![&f1]), part(&p1, vec![&f2])], b())).await; // 個体の重複
    shape(split(
        vec![part(&p1, vec![&f1]), part(&p2, vec![&f1, &f2])],
        b(),
    ))
    .await; // FactKey の重複
    shape(split(vec![part(&p1, vec![&f1]), part(&p2, vec![&o1])], b())).await; // 元の個体に付いていない事実
    shape(split(vec![part(&p1, vec![&f1]), part(&p2, vec![])], b())).await; // 空の部分
    ais_err(
        c.store.propose(
            &c.alice,
            vec![split(
                vec![part(&p1, vec![&f1]), part(&p2, vec![&f2])],
                Basis::Statement(" ".into()),
            )],
        ),
        &Error::EmptyBasis,
    )
    .await;

    // 振り分け漏れ: f3 が元の個体に残る → SplitIncomplete。何も書かれない
    let id = amust(c.store.propose(
        &c.alice,
        vec![split(vec![part(&p1, vec![&f1]), part(&p2, vec![&f2])], b())],
    ))
    .await;
    ais_err(
        c.store.confirm(id, &c.approver()),
        &Error::SplitIncomplete(vec![f3.key()]),
    )
    .await;
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
    assert_eq!(c.all_facts(None).await, 4);
    assert_eq!(amust(c.store.proposals(ProposalState::Open)).await.len(), 1);

    // 提案のあとで事実が増えた: 振り分けた時点では揃っていても、確定のときに漏れとして拒む
    let ok = amust(c.store.propose(
        &c.alice,
        vec![split(
            vec![part(&p1, vec![&f1, &f3]), part(&p2, vec![&f2])],
            b(),
        )],
    ))
    .await;
    let f4 = c.fact(&x, "email", "t@example.com", "p.4").await;
    c.propose_confirm(vec![Candidate::AddFact(f4.clone())])
        .await; // v2
    ais_err(
        c.store.confirm(ok, &c.approver()),
        &Error::SplitIncomplete(vec![f4.key()]),
    )
    .await;
    assert_eq!(c.all_facts(None).await, 5);

    // 既存の個体への流し込み（黙った統合）は拒む。取り下げ済みの事実しか無い個体でも同じ
    let id = amust(c.store.propose(
        &c.alice,
        vec![split(
            vec![part(&p1, vec![&f1, &f3, &f4]), part(&other, vec![&f2])],
            b(),
        )],
    ))
    .await;
    ais_err(
        c.store.confirm(id, &c.approver()),
        &Error::PartExists(other.clone()),
    )
    .await;
    c.propose_confirm(vec![Candidate::Retract {
        key: o1.key(),
        basis: c.src("r2", "p.9").await,
    }])
    .await; // v3
    let id2 = amust(c.store.propose(
        &c.alice,
        vec![split(
            vec![part(&p1, vec![&f1, &f3, &f4]), part(&other, vec![&f2])],
            b(),
        )],
    ))
    .await;
    ais_err(
        c.store.confirm(id2, &c.approver()),
        &Error::PartExists(other.clone()),
    )
    .await;
    assert_eq!(amust(c.store.version()).await, VersionNo(3));

    // 提案者と承認者が同じ
    let good = || {
        split(
            vec![part(&p1, vec![&f1, &f3, &f4]), part(&p2, vec![&f2])],
            b(),
        )
    };
    let by_bob = amust(c.store.propose(&c.bob, vec![good()])).await;
    ais_err(c.store.confirm(by_bob, &c.approver()), &Error::SelfApproval).await;

    // 開いた衝突（種別を問わない）
    amust(c.store.open_conflict(new_conflict(
        ConflictTarget::Individual(x.clone()),
        ConflictKind::SourceContradiction,
    )))
    .await;
    let blocked = amust(c.store.propose(&c.alice, vec![good()])).await;
    ais_err(
        c.store.confirm(blocked, &c.approver()),
        &Error::OpenConflict,
    )
    .await;
    assert_eq!(amust(c.store.version()).await, VersionNo(3));
    assert!(amust(c.store.splits(None)).await.is_empty());
}

/// 元の個体を部分として残す: 残す行は取り下げない。接続は同じ提案で取り消すまで拒む（残す場合も）。
/// 分解した後は、元の個体が主語・目的語の `AddFact` と、元の個体を指す `ClaimIdentity` を拒む（残した場合を除く）。
#[allow(
    clippy::too_many_lines,
    reason = "拒否の種類ごとの試験を 1 か所で読めるようにする"
)]
async fn split_keeps_original_and_guards_later_writes<B: Backend>(c: &Ctx<B>) {
    // 1. 元の個体を残す
    let x = c.ind("A", "tanaka");
    let (p1, z) = (c.ind("A", "t1"), c.ind("B", "tanaka"));
    let f1 = c.fact(&x, "name", "田中", "p.1").await;
    let f2 = c.fact(&x, "age", "40", "p.2").await;
    let f3 = c.fact(&x, "role", "PM", "p.3").await;
    c.propose_confirm(vec![
        Candidate::AddFact(f1.clone()),
        Candidate::AddFact(f2.clone()),
        Candidate::AddFact(f3.clone()),
    ])
    .await; // v1
    c.propose_confirm(vec![Candidate::ClaimIdentity {
        a: x.clone(),
        b: z.clone(),
        basis: stmt("議事録に同一人物とある"),
    }])
    .await; // v2
    let link_id = amust(c.store.links(active(), None)).await[0].id;
    let split = || {
        Candidate::Split(SplitSpec {
            individual: x.clone(),
            parts: vec![
                SplitPart {
                    id: x.clone(),
                    facts: vec![f1.key()],
                },
                SplitPart {
                    id: p1.clone(),
                    facts: vec![f2.key(), f3.key()],
                },
            ],
            basis: stmt("役職の行が別人のものだった"),
        })
    };
    // 残す場合にも、有効な接続があれば拒む
    let id = amust(c.store.propose(&c.alice, vec![split()])).await;
    ais_err(
        c.store.confirm(id, &c.approver()),
        &Error::SplitHasLinks(vec![link_id]),
    )
    .await;
    assert_eq!(amust(c.store.version()).await, VersionNo(2));
    // 同じ提案で取り消して、同じ根拠で付け直すのは拒む（部分として残す元の個体にも、新しい部分にも）
    for part in [x.clone(), p1.clone()] {
        let id = amust(c.store.propose(
            &c.alice,
            vec![
                split(),
                Candidate::RevokeIdentity {
                    link: link_id,
                    basis: stmt("分解するので元の根拠は当たらない"),
                },
                Candidate::ClaimIdentity {
                    a: z.clone(),
                    b: part.clone(),
                    basis: stmt("議事録に同一人物とある"),
                },
            ],
        ))
        .await;
        ais_err(
            c.store.confirm(id, &c.approver()),
            &Error::SplitReusedBasis {
                link: link_id,
                part,
            },
        )
        .await;
    }
    assert_eq!(amust(c.store.version()).await, VersionNo(2));
    // 同じ提案で取り消して、新しい根拠で付け直せば通る（取り消しと付け直しが同じ版に入る）
    c.propose_confirm(vec![
        split(),
        Candidate::RevokeIdentity {
            link: link_id,
            basis: stmt("分解するので元の根拠は当たらない"),
        },
        Candidate::ClaimIdentity {
            a: z.clone(),
            b: x.clone(),
            basis: stmt("分解後の記録で改めて同一と確認"),
        },
    ])
    .await; // v3
    assert_eq!(amust(c.store.links(active(), None)).await.len(), 1);
    let link_id = amust(c.store.links(active(), None)).await[0].id;
    c.propose_confirm(vec![Candidate::RevokeIdentity {
        link: link_id,
        basis: stmt("改めて取り消す"),
    }])
    .await; // v4
    let kept = amust(c.store.facts(
        &FactQuery {
            subject: Some(x.iri()),
            predicate: None,
        },
        None,
    ))
    .await;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].introduced, VersionNo(1));
    assert_eq!(kept[0].retracted, None);
    assert_eq!(amust(c.store.links(active(), None)).await.len(), 0); // v4 で取り消した
    let recs = amust(c.store.splits(None)).await;
    assert_eq!(recs[0].parts, vec![(x.clone(), 1), (p1.clone(), 2)]);
    // 残した個体への書き込みと、後の提案での付け直しは通る（同じ根拠でも、後の提案は新しい根拠として扱う）
    c.propose_confirm(vec![
        Candidate::AddFact(c.fact(&x, "email", "t@example.com", "p.4").await),
        Candidate::ClaimIdentity {
            a: x.clone(),
            b: z.clone(),
            basis: stmt("議事録に同一人物とある"),
        },
    ])
    .await; // v5

    // 2. 全部を新しい個体へ移す: 元の個体への書き込みを、部分の IRI つきで拒む
    let w = c.ind("A", "suzuki");
    let (q1, q2, y, v) = (
        c.ind("A", "s1"),
        c.ind("A", "s2"),
        c.ind("A", "boss"),
        c.ind("A", "v"),
    );
    let g1 = c.fact(&w, "name", "鈴木", "p.1").await;
    let g2 = c.fact(&w, "age", "30", "p.2").await;
    let up = obj_fact(c.src("r2", "p.3").await, &y, "boss", &w);
    c.propose_confirm(vec![
        Candidate::AddFact(g1.clone()),
        Candidate::AddFact(g2.clone()),
        Candidate::AddFact(up.clone()),
    ])
    .await; // v6
    c.propose_confirm(vec![Candidate::Split(SplitSpec {
        individual: w.clone(),
        parts: vec![
            SplitPart {
                id: q1.clone(),
                facts: vec![g1.key()],
            },
            SplitPart {
                id: q2.clone(),
                facts: vec![g2.key(), up.key()],
            },
        ],
        basis: stmt("同姓の別人が混ざっていた"),
    })])
    .await; // v7
    let want = Error::SplitIndividual {
        individual: w.clone(),
        parts: vec![q1.clone(), q2.clone()],
    };
    for cand in [
        Candidate::AddFact(c.fact(&w, "email", "s@example.com", "p.4").await), // 主語の位置
        Candidate::AddFact(obj_fact(c.src("r1", "p.6").await, &v, "boss", &w)), // 目的語の位置
        Candidate::ChangeType(TypeChange {
            // 型の定義の add も、分解された個体を目的語にしたものは拒む（型の事実の主語は型の IRI）
            type_id: tid("urn:test:type:ref"),
            add: vec![Fact::new(
                tid("urn:test:type:ref").iri(),
                iri("urn:test:refersTo"),
                Term::Iri(w.iri()),
                c.src("r1", "p.7").await,
            )],
            retract: vec![],
            basis: c.src("r1", "p.7").await,
        }),
        Candidate::ClaimIdentity {
            a: w.clone(),
            b: v.clone(),
            basis: stmt("同一人物"),
        },
        Candidate::ClaimIdentity {
            a: v.clone(),
            b: w.clone(),
            basis: stmt("同一人物"),
        },
    ] {
        let id = amust(c.store.propose(&c.alice, vec![cand])).await;
        ais_err(c.store.confirm(id, &c.approver()), &want).await;
    }
    assert_eq!(amust(c.store.version()).await, VersionNo(7));
    // 部分の個体には、通常どおり書ける
    c.propose_confirm(vec![Candidate::AddFact(
        c.fact(&q1, "email", "s@example.com", "p.4").await,
    )])
    .await;
}

/// 契約 10: 分解の確かめは `apply` の中で原子的に行い、破れていれば何も書かない。`Store` を通さずに確かめる。
async fn split_is_atomic_at_apply<B: Backend>(c: &Ctx<B>) {
    let x = c.ind("A", "tanaka");
    let (p1, p2) = (c.ind("A", "t1"), c.ind("A", "t2"));
    let f1 = c.fact(&x, "name", "田中", "p.1").await;
    let f2 = c.fact(&x, "age", "40", "p.2").await;
    c.propose_confirm(vec![
        Candidate::AddFact(f1.clone()),
        Candidate::AddFact(f2.clone()),
    ])
    .await; // v1
    let id = amust(c.store.propose(
        &c.alice,
        vec![Candidate::AddFact(c.fact(&p1, "name", "田", "p.1").await)],
    ))
    .await;
    let spec = SplitSpec {
        individual: x.clone(),
        parts: vec![
            SplitPart {
                id: p1.clone(),
                facts: vec![f1.key()],
            },
            SplitPart {
                id: p2.clone(),
                facts: vec![f2.key()],
            },
        ],
        basis: stmt("混ざっていた"),
    };
    let moved = |f: &Fact, to: &IndividualId| {
        Fact::new(
            to.iri(),
            f.predicate().clone(),
            f.object().clone(),
            f.source().clone(),
        )
    };
    let cs = |retract: Vec<&Fact>, adds: Vec<Fact>| ChangeSet {
        proposal: id,
        proposed_by: aid("alice"),
        decided_by: aid("bob"),
        at: 0,
        kinds: vec![ChangeKind::Split],
        add_facts: adds,
        retract_facts: retract
            .into_iter()
            .map(|f| crate::backend::RetractFact {
                key: f.key(),
                basis: f.source().clone(),
            })
            .collect(),
        claims: vec![],
        revokes: vec![],
        splits: vec![spec.clone()],
        type_splits: vec![],
        resolve_conflicts: vec![],
        guards: vec![],
    };
    // f2 を取り下げていない: 元の個体に有効な行が残る → SplitIncomplete。1 件目の取り下げも書かれない
    let err = c
        .store
        .backend()
        .apply(cs(vec![&f1], vec![moved(&f1, &p1)]), VersionNo(1))
        .await
        .err();
    assert_eq!(err, Some(BackendError::SplitIncomplete(vec![f2.key()])));
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
    assert_eq!(c.all_facts(None).await, 2);
    // 途中まで書かれていない: x の行は f1・f2 のまま有効で、p1 に行は無い
    let live = |who: IndividualId| async move {
        amust(c.store.facts(
            &FactQuery {
                subject: Some(who.iri()),
                predicate: None,
            },
            None,
        ))
        .await
    };
    let xs = live(x.clone()).await;
    assert_eq!(xs.len(), 2);
    assert!(xs.iter().all(|r| r.retracted.is_none()));
    assert!(live(p1.clone()).await.is_empty());
    assert!(amust(c.store.splits(None)).await.is_empty());
    assert_eq!(amust(c.store.proposals(ProposalState::Open)).await.len(), 1);
    // 部分が新しくない
    let seen = amust(c.store.propose(
        &c.alice,
        vec![Candidate::AddFact(c.fact(&p2, "name", "既存", "p.8").await)],
    ))
    .await;
    c.store
        .confirm(seen, &c.approver())
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        c.store
            .backend()
            .apply(
                cs(vec![&f1, &f2], vec![moved(&f1, &p1), moved(&f2, &p2)]),
                VersionNo(2)
            )
            .await
            .err(),
        Some(BackendError::PartExists(p2.clone()))
    );
    assert_eq!(c.all_facts(None).await, 3);
    assert_eq!(amust(c.store.version()).await, VersionNo(2)); // 版も変わっていない
    assert_eq!(live(x.clone()).await.len(), 2);
    assert!(live(p1.clone()).await.is_empty());
    assert!(amust(c.store.splits(None)).await.is_empty());
    // 揃っていれば、1 つの版で取り下げ・足し直し・系譜が一緒に入る
    let spec2 = SplitSpec {
        parts: vec![
            spec.parts[0].clone(),
            SplitPart {
                id: c.ind("A", "t3"),
                facts: vec![f2.key()],
            },
        ],
        ..spec.clone()
    };
    let mut ok = cs(
        vec![&f1, &f2],
        vec![moved(&f1, &p1), moved(&f2, &c.ind("A", "t3"))],
    );
    ok.splits = vec![spec2];
    let applied = must(c.store.backend().apply(ok, VersionNo(2)).await);
    assert_eq!(applied.change.version, VersionNo(3));
    assert_eq!(amust(c.store.splits(None)).await.len(), 1);
    assert_eq!(c.all_facts(None).await, 3);
}

/// 同じ提案の中の候補どうし: 元の個体を残さない分解と、その個体を指す ClaimIdentity は一緒に通さない。
/// 分解どうしが同じ部分・同じ元の個体を使う形も拒む（個体が黙って一つにまとまるため）。
async fn split_candidates_in_one_proposal<B: Backend>(c: &Ctx<B>) {
    let (x, y, z) = (c.ind("A", "tx"), c.ind("A", "ty"), c.ind("A", "tz"));
    let (p1, p2, p3) = (c.ind("A", "p1"), c.ind("A", "p2"), c.ind("A", "p3"));
    let fa = c.fact(&x, "name", "x1", "p.1").await;
    let fb = c.fact(&x, "age", "x2", "p.2").await;
    let fc = c.fact(&y, "name", "y1", "p.3").await;
    let fd = c.fact(&y, "age", "y2", "p.4").await;
    c.propose_confirm(vec![
        Candidate::AddFact(fa.clone()),
        Candidate::AddFact(fb.clone()),
        Candidate::AddFact(fc.clone()),
        Candidate::AddFact(fd.clone()),
    ])
    .await; // v1
    let part = |id: &IndividualId, f: &Fact| SplitPart {
        id: id.clone(),
        facts: vec![f.key()],
    };
    let split = |who: &IndividualId, parts: Vec<SplitPart>| {
        Candidate::Split(SplitSpec {
            individual: who.clone(),
            parts,
            basis: stmt("混ざっている"),
        })
    };
    // (a) 同じ提案の ClaimIdentity が、分解される個体を指す（どちらの向きも）→ SplitIndividual、部分の IRI つき
    let want = Error::SplitIndividual {
        individual: x.clone(),
        parts: vec![p1.clone(), p2.clone()],
    };
    for (a, b) in [(x.clone(), z.clone()), (p1.clone(), x.clone())] {
        let id = amust(c.store.propose(
            &c.alice,
            vec![
                split(&x, vec![part(&p1, &fa), part(&p2, &fb)]),
                Candidate::ClaimIdentity {
                    a,
                    b,
                    basis: stmt("同一人物"),
                },
            ],
        ))
        .await;
        ais_err(c.store.confirm(id, &c.approver()), &want).await;
    }
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
    assert!(amust(c.store.splits(None)).await.is_empty());
    // (b) 分解どうしが同じ部分を使う / 同じ元の個体を 2 回 / 部分が別の分解の元の個体
    let bad = [
        vec![
            split(&x, vec![part(&p1, &fa), part(&p2, &fb)]),
            split(&y, vec![part(&p1, &fc), part(&p3, &fd)]),
        ],
        vec![
            split(&x, vec![part(&p1, &fa), part(&p2, &fb)]),
            split(&x, vec![part(&p1, &fa), part(&p3, &fb)]),
        ],
        vec![
            split(&x, vec![part(&y, &fa), part(&p2, &fb)]),
            split(&y, vec![part(&p1, &fc), part(&p3, &fd)]),
        ],
    ];
    for cands in bad {
        let r = c.store.propose(&c.alice, cands).await;
        assert!(matches!(r, Err(Error::InvalidInput(_))), "{r:?}");
    }
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
    // 重ならない分解は、1 つの提案に並べて通る
    c.propose_confirm(vec![
        split(&x, vec![part(&p1, &fa), part(&p2, &fb)]),
        split(
            &y,
            vec![part(&c.ind("A", "q1"), &fc), part(&c.ind("A", "q2"), &fd)],
        ),
    ])
    .await;
    assert_eq!(amust(c.store.splits(None)).await.len(), 2);
}

/// 部分の個体は、主語の位置に出たことが無くても、目的語の位置・接続の端に出たことがあれば新しくない。
async fn split_part_seen_only_as_object_or_link_end<B: Backend>(c: &Ctx<B>) {
    let x = c.ind("A", "tanaka");
    let (as_obj, as_end, free, boss, z) = (
        c.ind("A", "o1"),
        c.ind("A", "e1"),
        c.ind("A", "free"),
        c.ind("A", "boss"),
        c.ind("B", "tanaka"),
    );
    let f1 = c.fact(&x, "name", "田中", "p.1").await;
    let f2 = c.fact(&x, "age", "40", "p.2").await;
    // as_obj は目的語の位置にだけ出る。as_end は接続の端にだけ出る
    c.propose_confirm(vec![
        Candidate::AddFact(f1.clone()),
        Candidate::AddFact(f2.clone()),
        Candidate::AddFact(obj_fact(c.src("r1", "p.6").await, &boss, "boss", &as_obj)),
        Candidate::ClaimIdentity {
            a: as_end.clone(),
            b: z,
            basis: stmt("同一人物"),
        },
    ])
    .await; // v1
    for seen in [&as_obj, &as_end] {
        let id = amust(c.store.propose(
            &c.alice,
            vec![Candidate::Split(SplitSpec {
                individual: x.clone(),
                parts: vec![
                    SplitPart {
                        id: seen.clone(),
                        facts: vec![f1.key()],
                    },
                    SplitPart {
                        id: free.clone(),
                        facts: vec![f2.key()],
                    },
                ],
                basis: stmt("混ざっていた"),
            })],
        ))
        .await;
        ais_err(
            c.store.confirm(id, &c.approver()),
            &Error::PartExists(seen.clone()),
        )
        .await;
    }
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
    assert!(amust(c.store.splits(None)).await.is_empty());
}

// ---- 型の分解（#225。契約 10） ----

const TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const CLASS: &str = "http://www.w3.org/2000/01/rdf-schema#Class";
const SUBCLASS: &str = "http://www.w3.org/2000/01/rdf-schema#subClassOf";
const DOMAIN: &str = "http://www.w3.org/2000/01/rdf-schema#domain";
const RANGE: &str = "http://www.w3.org/2000/01/rdf-schema#range";

fn iri_fact(src: &Source, subject: &Iri, predicate: &str, object: &Iri) -> Fact {
    Fact::new(
        subject.clone(),
        iri(predicate),
        Term::Iri(object.clone()),
        src.clone(),
    )
}

fn type_split_spec(ty: &Iri, parts: [(&Iri, &[&Fact]); 2]) -> TypeSplitSpec {
    TypeSplitSpec {
        ty: ty.clone(),
        parts: parts
            .into_iter()
            .map(|(id, facts)| TypeSplitPart {
                id: id.clone(),
                facts: facts.iter().map(|f| f.key()).collect(),
            })
            .collect(),
        basis: stmt("定義を記録ごとに分ける"),
    }
}

async fn type_split_moves_rows_and_preserves_versions<B: Backend>(c: &Ctx<B>) {
    use crate::backend::ExportFormat::NQuads;
    use crate::{Side, TypeVerdict};

    let ty = tid("mixed-class").iri();
    let a = tid("class-a").iri();
    let b = tid("class-b").iri();
    let src_a = c.src("r1", "定義").await;
    let src_b = c.src("r2", "定義").await;
    let x = c.ind("sample", "x").iri();
    let y = c.ind("sample", "untyped").iri();
    let child = iri("urn:test:child-class");
    let pred = "urn:test:relation";
    let def_a = iri_fact(&src_a, &ty, TYPE, &iri(CLASS));
    let def_b = iri_fact(&src_b, &ty, SUBCLASS, &ty);
    let typing = iri_fact(&src_b, &x, TYPE, &ty);
    let subclass = iri_fact(&src_b, &child, SUBCLASS, &ty);
    let domain = iri_fact(&src_a, &iri(pred), DOMAIN, &ty);
    let range = iri_fact(&src_b, &iri(pred), RANGE, &ty);
    let unrelated_ref = iri_fact(&c.src("r2", "索引").await, &x, "urn:test:ref", &ty);
    let relation = iri_fact(&src_a, &x, pred, &x);
    let unknown = iri_fact(&src_a, &y, pred, &x);
    c.propose_confirm(
        [
            &def_a,
            &def_b,
            &typing,
            &subclass,
            &domain,
            &range,
            &unrelated_ref,
            &relation,
            &unknown,
        ]
        .into_iter()
        .cloned()
        .map(Candidate::AddFact)
        .collect(),
    )
    .await;
    let old = Some(VersionNo(1));
    let before = amust(c.store.export(NQuads, old)).await;
    let before_report = amust(c.store.type_report(old)).await;
    assert_eq!(
        (
            before_report.passed,
            before_report.mismatched,
            before_report.unknown
        ),
        (3, 0, 1)
    );

    let rule_a = TypeSplitRule {
        part: a.clone(),
        source: SourceSelector::Record(rid("r1")),
    };
    let rule_b = TypeSplitRule {
        part: b.clone(),
        source: SourceSelector::Record(rid("r2")),
    };
    let overlap = TypeSplitRule {
        part: a.clone(),
        source: SourceSelector::Location(rid("r2"), loc("索引")),
    };
    let unassigned = amust(c.store.plan_split_type(&ty, vec![rule_a.clone()])).await;
    assert_eq!(unassigned.unassigned.len(), 5);
    let ambiguous = amust(
        c.store
            .plan_split_type(&ty, vec![rule_a.clone(), rule_b.clone(), overlap]),
    )
    .await;
    assert_eq!(
        ambiguous.ambiguous,
        vec![(unrelated_ref.key(), vec![b.clone(), a.clone()])]
    );
    let plan = amust(c.store.plan_split_type(&ty, vec![rule_a, rule_b])).await;
    assert!(plan.unassigned.is_empty());
    assert!(plan.ambiguous.is_empty());
    assert_eq!(
        plan.moved,
        TypeRowCounts {
            definitions: 2,
            typings: 1,
            subclasses: 1,
            domains: 1,
            ranges: 1,
            other: 1,
        }
    );
    assert_eq!(amust(c.store.version()).await, VersionNo(1));
    let spec = TypeSplitSpec {
        ty: ty.clone(),
        parts: plan.spec_parts,
        basis: Basis::Source(src_a.clone()),
    };
    let change = c
        .propose_confirm(vec![Candidate::SplitType(spec.clone())])
        .await;
    assert_eq!(change.kinds, vec![ChangeKind::SplitType]);
    assert_eq!(change.version, VersionNo(2));

    let rows = amust(c.store.facts(&FactQuery::default(), None)).await;
    let expected = [
        iri_fact(&src_a, &a, TYPE, &iri(CLASS)),
        iri_fact(&src_b, &b, SUBCLASS, &b),
        iri_fact(&src_b, &x, TYPE, &b),
        iri_fact(&src_b, &child, SUBCLASS, &b),
        iri_fact(&src_a, &iri(pred), DOMAIN, &a),
        iri_fact(&src_b, &iri(pred), RANGE, &b),
        iri_fact(unrelated_ref.source(), &x, "urn:test:ref", &b),
    ];
    assert_eq!(rows.len(), 9);
    for fact in expected {
        assert!(
            rows.iter()
                .any(|row| row.fact == fact && row.introduced == VersionNo(2)),
            "{fact:?}"
        );
    }
    assert_eq!(amust(c.store.export(NQuads, old)).await, before);
    let old_definitions = amust(c.store.facts(
        &FactQuery {
            subject: Some(ty.clone()),
            predicate: None,
        },
        old,
    ))
    .await;
    assert_eq!(old_definitions.len(), 2);
    for fact in [&def_a, &def_b] {
        assert!(old_definitions.iter().any(|row| &row.fact == fact));
    }
    assert_eq!(amust(c.store.type_report(old)).await, before_report);
    let now = amust(c.store.type_report(None)).await;
    assert_eq!((now.passed, now.mismatched, now.unknown), (2, 1, 1));
    assert!(now.issues.iter().any(|i| i.fact == relation
        && i.side == Side::Domain
        && i.expected == a
        && i.verdict
            == TypeVerdict::Mismatch {
                actual: vec![b.clone()]
            }));
    assert!(
        now.issues
            .iter()
            .any(|i| i.fact == unknown && i.verdict == TypeVerdict::Unknown)
    );
    assert_eq!(amust(c.store.open_type_issues()).await.len(), 2);

    let history = amust(c.store.type_splits(old)).await;
    assert_eq!(history.len(), 1);
    let record = &history[0];
    assert_eq!(record.ty, ty);
    assert_eq!(record.version, VersionNo(2));
    assert_eq!(record.change, change.id);
    assert_eq!(record.parts, vec![(a.clone(), 2), (b.clone(), 5)]);
    assert_eq!(record.basis, spec.basis);
    assert_eq!(
        (&record.proposed_by, &record.decided_by),
        (&aid("alice"), &aid("bob"))
    );
    assert!(
        amust(c.store.type_splits(Some(change.version)))
            .await
            .is_empty()
    );
    let history = amust(c.store.export_history(NQuads)).await;
    let history = String::from_utf8_lossy(&history);
    assert_eq!(
        history.matches("urn:ontologic:export#TypeSplit>").count(),
        1
    );
    assert_eq!(
        history
            .matches("urn:ontologic:export#TypeSplitPart>")
            .count(),
        2
    );

    let type_iri = "<urn:ontologic:export#typeIri>";
    let part_predicate = "<urn:ontologic:export#part>";
    let lineage: Vec<_> = history
        .lines()
        .filter_map(|line| {
            let mut terms = line.split_whitespace();
            Some((terms.next()?, terms.next()?, terms.next()?))
        })
        .collect();
    let original = format!("<{}>", ty.as_str());
    let split = lineage
        .iter()
        .find(|(_, predicate, object)| *predicate == type_iri && *object == original)
        .map(|(subject, _, _)| *subject)
        .unwrap_or_else(|| panic!("元の型の IRI が分解の履歴に無い"));
    for part in [&a, &b] {
        let part_iri = format!("<{}>", part.as_str());
        assert!(lineage.iter().any(|(subject, predicate, object)| {
            *subject == split
                && *predicate == part_predicate
                && lineage.contains(&(*object, type_iri, part_iri.as_str()))
        }));
    }

    let retired = Error::SplitType {
        ty: ty.clone(),
        parts: vec![a, b],
    };
    for candidate in [
        Candidate::AddFact(def_a.clone()),
        Candidate::AddFact(typing),
        Candidate::ChangeType(TypeChange {
            type_id: tid("mixed-class"),
            add: vec![def_a],
            retract: vec![],
            basis: src_a,
        }),
    ] {
        let id = amust(c.store.propose(&c.alice, vec![candidate])).await;
        ais_err(c.store.confirm(id, &c.approver()), &retired).await;
    }
    assert_eq!(amust(c.store.version()).await, VersionNo(2));
}

async fn type_split_rejects_invalid_or_incomplete_changes<B: Backend>(c: &Ctx<B>) {
    use crate::backend::{ExportFormat::NQuads, ResolutionRecord, RetractFact};

    let ty = iri("urn:test:class");
    let left = iri("urn:test:left");
    let right = iri("urn:test:right");
    let src = c.src("r1", "定義").await;
    let f1 = iri_fact(&src, &ty, TYPE, &iri(CLASS));
    let f2 = iri_fact(&src, &ty, SUBCLASS, &ty);
    let f3 = iri_fact(&src, &iri("urn:test:object"), TYPE, &ty);
    let used = iri("urn:test:used-predicate");
    let old_predicate = iri_fact(
        &src,
        &iri("urn:test:subject"),
        used.as_str(),
        &iri("urn:test:object"),
    );
    c.propose_confirm(
        [&f1, &f2, &f3, &old_predicate]
            .into_iter()
            .cloned()
            .map(Candidate::AddFact)
            .collect(),
    )
    .await;
    c.propose_confirm(vec![Candidate::Retract {
        key: old_predicate.key(),
        basis: src.clone(),
    }])
    .await;
    let initial = amust(c.store.export_history(NQuads)).await;
    let before = amust(c.store.version()).await;
    let spec = type_split_spec(&ty, [(&left, &[&f1]), (&right, &[&f2, &f3])]);
    let incomplete = type_split_spec(&ty, [(&left, &[&f1]), (&right, &[&f2])]);
    let add_uses_type = iri_fact(
        &src,
        &iri("urn:test:subject"),
        ty.as_str(),
        &iri("urn:test:object"),
    );

    for (candidates, error) in [
        (
            vec![Candidate::SplitType(incomplete)],
            Error::SplitIncomplete(vec![f3.key()]),
        ),
        (
            vec![Candidate::SplitType(type_split_spec(
                &ty,
                [(&left, &[&f1]), (&used, &[&f2, &f3])],
            ))],
            Error::TypePartExists(used.clone()),
        ),
        (
            vec![
                Candidate::SplitType(spec.clone()),
                Candidate::AddFact(iri_fact(&src, f3.subject(), right.as_str(), &left)),
            ],
            Error::TypePartExists(right.clone()),
        ),
        (
            vec![
                Candidate::SplitType(spec.clone()),
                Candidate::AddFact(f3.clone()),
            ],
            Error::SplitType {
                ty: ty.clone(),
                parts: vec![left.clone(), right.clone()],
            },
        ),
    ] {
        let id = amust(c.store.propose(&c.alice, candidates)).await;
        ais_err(c.store.confirm(id, &c.approver()), &error).await;
    }
    let id = amust(c.store.propose(
        &c.alice,
        vec![
            Candidate::SplitType(spec.clone()),
            Candidate::AddFact(add_uses_type),
        ],
    ))
    .await;
    assert!(matches!(
        c.store.confirm(id, &c.approver()).await,
        Err(Error::InvalidInput(_))
    ));
    for invalid in [
        type_split_spec(&ty, [(&left, &[&f1]), (&right, &[&f1, &f3])]),
        type_split_spec(&ty, [(&left, &[&f1]), (&right, &[])]),
        type_split_spec(&ty, [(&left, &[&f1]), (&iri("relative"), &[&f2, &f3])]),
        type_split_spec(&ty, [(&left, &[&f1]), (&iri(CLASS), &[&f2, &f3])]),
        type_split_spec(
            &ty,
            [(&left, &[&f1]), (&c.ind("sample", "id").iri(), &[&f2, &f3])],
        ),
        type_split_spec(
            &tid("class").iri(),
            [(&left, &[&f1]), (&right, &[&f2, &f3])],
        ),
    ] {
        assert!(matches!(
            c.store
                .propose(&c.alice, vec![Candidate::SplitType(invalid)])
                .await,
            Err(Error::InvalidInput(_))
        ));
    }
    let bob_id = amust(
        c.store
            .propose(&c.bob, vec![Candidate::SplitType(spec.clone())]),
    )
    .await;
    ais_err(c.store.confirm(bob_id, &c.approver()), &Error::SelfApproval).await;
    let mut no_basis = spec.clone();
    no_basis.basis = Basis::Statement(String::new());
    ais_err(
        c.store
            .propose(&c.alice, vec![Candidate::SplitType(no_basis)]),
        &Error::EmptyBasis,
    )
    .await;

    let id = amust(
        c.store
            .propose(&c.alice, vec![Candidate::SplitType(spec.clone())]),
    )
    .await;
    let mut cs = ChangeSet {
        proposal: id,
        proposed_by: aid("alice"),
        decided_by: aid("bob"),
        at: 0,
        kinds: vec![ChangeKind::SplitType],
        add_facts: vec![iri_fact(&src, &left, TYPE, &iri(CLASS))],
        retract_facts: vec![RetractFact {
            key: f1.key(),
            basis: src.clone(),
        }],
        claims: vec![],
        revokes: vec![],
        splits: vec![],
        type_splits: vec![spec.clone()],
        resolve_conflicts: vec![],
        guards: vec![],
    };
    let err = c.store.backend().apply(cs.clone(), before).await.err();
    assert!(
        matches!(err, Some(BackendError::SplitIncomplete(keys)) if keys.len() == 2 && keys.contains(&f2.key()) && keys.contains(&f3.key()))
    );
    cs.retract_facts = [&f1, &f2, &f3]
        .into_iter()
        .map(|fact| RetractFact {
            key: fact.key(),
            basis: src.clone(),
        })
        .collect();
    cs.add_facts.clear();
    assert!(matches!(
        c.store.backend().apply(cs.clone(), before).await,
        Err(BackendError::SplitIncomplete(keys)) if keys.len() == 3
    ));

    let wrong_source = c.src("r2", "別の出典").await;
    cs.add_facts = vec![
        iri_fact(&wrong_source, &left, TYPE, &iri(CLASS)),
        iri_fact(&src, &right, SUBCLASS, &right),
        iri_fact(&src, f3.subject(), TYPE, &right),
    ];
    assert!(matches!(
        c.store.backend().apply(cs.clone(), before).await,
        Err(BackendError::SplitIncomplete(keys)) if keys == vec![f1.key()]
    ));
    cs.add_facts[0] = iri_fact(&src, &left, TYPE, &iri(CLASS));
    let mut duplicate = cs.clone();
    duplicate.type_splits[0].parts[0].facts.push(f2.key());
    assert!(matches!(
        c.store.backend().apply(duplicate, before).await,
        Err(BackendError::InvalidTypeSplit)
    ));
    assert_eq!(amust(c.store.version()).await, before);
    assert_eq!(amust(c.store.export_history(NQuads)).await, initial);

    let mut relative = cs.clone();
    relative.type_splits[0].parts[0].id = iri("relative");
    relative.add_facts[0] = iri_fact(&src, &iri("relative"), TYPE, &iri(CLASS));
    assert!(matches!(
        c.store.backend().apply(relative, before).await,
        Err(BackendError::InvalidTypeSplit)
    ));
    assert_eq!(amust(c.store.export_history(NQuads)).await, initial);
    assert_eq!(amust(c.store.version()).await, before);
    assert!(amust(c.store.type_splits(None)).await.is_empty());

    assert_eq!(
        amust(c.store.backend().proposal(id))
            .await
            .map(|proposal| proposal.state),
        Some(ProposalState::Open)
    );

    let conflict = amust(c.store.open_conflict(NewConflict {
        target: ConflictTarget::Type(ty.clone()),
        kind: ConflictKind::Other("定義を確認中".into()),
        candidates: vec![Candidate::SplitType(spec)],
        basis: vec![stmt("確認中")],
    }))
    .await;
    let open = amust(c.store.conflicts(ConflictStatus::Open)).await;
    let with_conflict = amust(c.store.export_history(NQuads)).await;
    let linked = open
        .iter()
        .find(|item| item.id == conflict)
        .and_then(|item| item.pending_proposal)
        .unwrap_or_else(|| panic!("提案が結び付いていない"));
    ais_err(c.store.confirm(linked, &c.approver()), &Error::OpenConflict).await;
    cs.proposal = linked;
    cs.resolve_conflicts.push((
        conflict,
        ResolutionRecord {
            resolved_by: aid("bob"),
            proposed_by: amust(c.store.backend().proposal(linked))
                .await
                .map(|proposal| proposal.proposed_by),
            basis: stmt("提案の確定"),
            at: 0,
        },
    ));
    assert!(matches!(
        c.store.backend().apply(cs, before).await,
        Err(BackendError::OpenConflict(ConflictTarget::Type(target))) if target == ty
    ));
    assert_eq!(amust(c.store.conflicts(ConflictStatus::Open)).await, open);
    assert_eq!(
        amust(c.store.backend().proposal(linked))
            .await
            .map(|proposal| proposal.state),
        Some(ProposalState::Open)
    );
    assert_eq!(amust(c.store.version()).await, before);
    assert_eq!(amust(c.store.export_history(NQuads)).await, with_conflict);
}

async fn type_split_rejects_shared_rows<B: Backend>(c: &Ctx<B>) {
    use crate::backend::ExportFormat::NQuads;
    let ty = iri("urn:test:class");
    let supertype = iri("urn:test:parent");
    let original = c.ind("sample", "x");
    let a = c.ind("sample", "x-a");
    let b = c.ind("sample", "x-b");
    let src = c.src("r1", "定義").await;
    let shared_ind = iri_fact(&src, &original.iri(), TYPE, &ty);
    let shared_type = iri_fact(&src, &ty, SUBCLASS, &supertype);
    let parent_definition = iri_fact(&src, &supertype, TYPE, &iri(CLASS));
    let other = c.fact(&original, "name", "記述", "記録").await;
    c.propose_confirm(
        [&shared_ind, &shared_type, &parent_definition, &other]
            .into_iter()
            .cloned()
            .map(Candidate::AddFact)
            .collect(),
    )
    .await;
    let before = amust(c.store.export_history(NQuads)).await;

    let class_split = Candidate::SplitType(type_split_spec(
        &ty,
        [
            (&iri("urn:test:a"), &[&shared_ind]),
            (&iri("urn:test:b"), &[&shared_type]),
        ],
    ));
    let parent_split = Candidate::SplitType(type_split_spec(
        &supertype,
        [
            (&iri("urn:test:c"), &[&shared_type]),
            (&iri("urn:test:d"), &[&parent_definition]),
        ],
    ));
    let individual_split = Candidate::Split(SplitSpec {
        individual: original,
        parts: vec![
            SplitPart {
                id: a,
                facts: vec![shared_ind.key()],
            },
            SplitPart {
                id: b,
                facts: vec![other.key()],
            },
        ],
        basis: stmt("二つの個体を別々に記録する"),
    });
    for other_split in [parent_split, individual_split] {
        assert!(matches!(
            c.store
                .propose(&c.alice, vec![class_split.clone(), other_split])
                .await,
            Err(Error::InvalidInput(_))
        ));
        assert_eq!(amust(c.store.version()).await, VersionNo(1));
        assert!(
            amust(c.store.proposals(ProposalState::Open))
                .await
                .is_empty()
        );
        assert!(amust(c.store.type_splits(None)).await.is_empty());
        assert!(amust(c.store.splits(None)).await.is_empty());
        assert_eq!(amust(c.store.export_history(NQuads)).await, before);
    }
}

async fn type_split_can_keep_original<B: Backend>(c: &Ctx<B>) {
    let ty = iri("urn:test:kept");
    let src = c.src("r1", "定義").await;
    let definition = iri_fact(&src, &ty, TYPE, &iri(CLASS));
    let typing = iri_fact(&src, &iri("urn:test:example"), TYPE, &ty);
    let predicate_row = iri_fact(
        &src,
        &iri("urn:test:subject"),
        ty.as_str(),
        &iri("urn:test:object"),
    );
    c.propose_confirm(
        [&definition, &typing, &predicate_row]
            .into_iter()
            .cloned()
            .map(Candidate::AddFact)
            .collect(),
    )
    .await;
    assert!(matches!(
        c.store.plan_split_type(&ty, vec![]).await,
        Err(Error::InvalidInput(_))
    ));
    c.propose_confirm(vec![Candidate::Retract {
        key: predicate_row.key(),
        basis: src.clone(),
    }])
    .await;
    let other = iri("urn:test:other-class");
    let spec = type_split_spec(&ty, [(&ty, &[&definition]), (&other, &[&typing])]);
    let new_typing = iri_fact(&src, &iri("urn:test:second-example"), TYPE, &ty);
    c.propose_confirm(vec![
        Candidate::SplitType(spec),
        Candidate::AddFact(new_typing.clone()),
    ])
    .await;
    let later_typing = iri_fact(&src, &iri("urn:test:third-example"), TYPE, &ty);
    c.propose_confirm(vec![Candidate::AddFact(later_typing.clone())])
        .await;
    let rows = amust(c.store.facts(
        &FactQuery {
            subject: Some(ty),
            predicate: None,
        },
        None,
    ))
    .await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].fact, definition);
    assert_eq!(rows[0].introduced, VersionNo(1));

    let moved_typing = iri_fact(&src, typing.subject(), TYPE, &other);
    let rows = amust(c.store.facts(
        &FactQuery {
            subject: None,
            predicate: Some(iri(TYPE)),
        },
        None,
    ))
    .await;
    assert_eq!(rows.len(), 4);
    for (fact, version) in [(new_typing, 3), (moved_typing, 3), (later_typing, 4)] {
        assert!(
            rows.iter()
                .any(|row| row.fact == fact && row.introduced == VersionNo(version))
        );
    }
}
