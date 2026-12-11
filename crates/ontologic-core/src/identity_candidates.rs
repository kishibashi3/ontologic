//! 名寄せの候補の生成（#12 の段 1）。
//!
//! 名前が同じことは、同一の根拠にならない（根の `CLAUDE.md` 規範の核 第 4 項）。ここが出すのは
//! 「人に確かめてもらう候補」だけで、接続は作らない。接続は `propose`（`Candidate::ClaimIdentity`）→ 人の `confirm` で
//! 根拠つきに作る。
//!
//! **取りこぼさない**（決定の記録 0033）。名前の正規化キーが同じ個体は、名前空間が同じか違うかにかかわらず、
//! すべての組を候補にする。上限・打ち切り・サンプリングは入れない。転置索引（キー → 個体）は、全組との
//! 照合と結果が同じになる絞り込みである。

use std::collections::{BTreeMap, BTreeSet};

use unicode_normalization::UnicodeNormalization;

use crate::backend::{
    Backend, ConflictKind, ConflictStatus, ConflictTarget, FactQuery, LinkFilter, NewConflict,
};
use crate::model::{Basis, Candidate, ConflictId, IndividualId, Iri, Literal, Term, VersionNo};
use crate::{Error, Store};

/// 名前として読む述語。語彙（`rdfs:label` など）は確定層の事実なので、どの述語を名前とみなすかは呼び出し側が渡す。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameOptions {
    pub name_predicates: Vec<Iri>,
}

impl Default for NameOptions {
    /// 標準語彙の `rdfs:label`（決定の記録 0019）。
    #[allow(clippy::expect_used, reason = "定数の IRI は空でない")]
    fn default() -> Self {
        Self {
            name_predicates: vec![
                Iri::new("http://www.w3.org/2000/01/rdf-schema#label").expect("定数は空でない"),
            ],
        }
    }
}

/// 2 個体が名前を共有している印。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedName {
    /// 正規化後の名前（NFKC・小文字・空白をひとつに）。
    pub key: String,
    /// a 側の元の表記。
    pub a_name: String,
    /// b 側の元の表記。
    pub b_name: String,
}

/// 名寄せの候補。同一とは言っていない。`a < b`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityCandidate {
    pub a: IndividualId,
    pub b: IndividualId,
    pub shared: Vec<SharedName>,
    /// この組をつなぐ接続が、過去に確定して取り消されたことがある（人が一度、同一でないと判断した）。
    pub previously_revoked: bool,
}

/// 名前の正規化キー。NFKC（全角・半角などを揃える）→ 小文字 → 空白の並びをひとつに。空なら `None`。
/// 候補を**増やす**側の正規化で、同じ個体と言うための根拠ではない。
#[must_use]
pub fn name_key(s: &str) -> Option<String> {
    let folded: String = s.nfkc().collect::<String>().to_lowercase();
    let key = folded.split_whitespace().collect::<Vec<_>>().join(" ");
    (!key.is_empty()).then_some(key)
}

fn literal_text(t: &Term) -> Option<&str> {
    match t {
        Term::Literal(
            Literal::Plain(v) | Literal::Lang { value: v, .. } | Literal::Typed { value: v, .. },
        ) => Some(v),
        _ => None,
    }
}

impl<B: Backend> Store<B> {
    /// 名寄せの候補を返す（読み取りだけ。衝突も接続も作らない）。
    ///
    /// 対象は、確定層の（有効な）事実のうち、`opts.name_predicates` の述語で文字列の名前を持つ個体。
    /// すでに接続でつながっている組（同じ代表）は候補にしない。結果は個体の順で決まる。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn identity_candidates(
        &self,
        opts: &NameOptions,
        at: Option<VersionNo>,
    ) -> Result<Vec<IdentityCandidate>, Error> {
        // キー → 個体 → その個体の元の表記（最初のもの）
        let mut index: BTreeMap<String, BTreeMap<IndividualId, String>> = BTreeMap::new();
        for pred in &opts.name_predicates {
            let q = FactQuery {
                subject: None,
                predicate: Some(pred.clone()),
            };
            for sf in self.facts(&q, at).await? {
                let Some(ind) = IndividualId::from_iri(sf.fact.subject()) else {
                    continue;
                };
                let Some(text) = literal_text(sf.fact.object()) else {
                    continue;
                };
                let Some(key) = name_key(text) else { continue };
                index
                    .entry(key)
                    .or_default()
                    .entry(ind)
                    .or_insert_with(|| text.to_owned());
            }
        }

        let view = self.identity_view(at).await?;
        let revoked_pairs: BTreeSet<(IndividualId, IndividualId)> = self
            .links(
                LinkFilter {
                    individual: None,
                    include_revoked: true,
                },
                at,
            )
            .await?
            .into_iter()
            .filter(|l| l.revoked.is_some())
            .map(|l| ordered(l.a, l.b))
            .collect();

        // 組は (a の番号, b の番号, キーの番号) の並びに集めて並べ替える。個体の番号は `IndividualId` の順で、
        // 組の順（a < b）と、組の中の名前の順（キーの順）は、`BTreeMap` に入れていた旧実装と同じ（#12 段 4。
        // 結果は変えず、50 万組で `BTreeMap` に複製を入れる時間を省く）。
        // 組になりうるのは、同じキーに 2 体以上いる個体だけ（それ以外は番号を付けない）。番号は `IndividualId` の順。
        let mut ids: Vec<&IndividualId> = index
            .values()
            .filter(|m| m.len() >= 2)
            .flat_map(BTreeMap::keys)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let number_of = |id: &IndividualId| -> u32 {
            ids.binary_search(&id)
                .map_or(u32::MAX, |n| u32::try_from(n).unwrap_or(u32::MAX))
        };
        // 同じ代表に寄る（接続でつながっている）かは、個体ごとに代表を 1 回だけ引いて番号にし、組の判定は番号の比べだけにする
        // （組ごとに `identity_view` を引くと、50 万組で時間の半分以上を使った。#12 段 4）。接続が 1 本も無ければ、
        // 代表は自分自身なので引かない。結果は同じ。
        let rep_of: Option<Vec<u32>> = if view.links().is_empty() {
            None
        } else {
            let mut rep_number: BTreeMap<IndividualId, u32> = BTreeMap::new();
            Some(
                ids.iter()
                    .map(|id| {
                        let next = u32::try_from(rep_number.len()).unwrap_or(u32::MAX);
                        *rep_number.entry(view.representative(id)).or_insert(next)
                    })
                    .collect(),
            )
        };
        let mut raw: Vec<(u32, u32, u32, &str, &str)> = Vec::new();
        for (k, (_, members)) in index.iter().enumerate() {
            if members.len() < 2 {
                continue;
            }
            let k = u32::try_from(k).unwrap_or(u32::MAX);
            let m: Vec<(u32, &String)> = members.iter().map(|(id, n)| (number_of(id), n)).collect();
            for i in 0..m.len() {
                for j in i + 1..m.len() {
                    let ((a, a_name), (b, b_name)) = (m[i], m[j]);
                    if rep_of
                        .as_ref()
                        .is_some_and(|r| r[a as usize] == r[b as usize])
                    {
                        continue;
                    }
                    raw.push((a, b, k, a_name.as_str(), b_name.as_str()));
                }
            }
        }
        raw.sort_unstable_by_key(|r| (r.0, r.1, r.2));
        let keys: Vec<&String> = index.keys().collect();
        let mut out: Vec<IdentityCandidate> = Vec::new();
        let mut last: Option<(u32, u32)> = None;
        for (a, b, k, a_name, b_name) in raw {
            let shared = SharedName {
                key: keys[k as usize].clone(),
                a_name: a_name.to_owned(),
                b_name: b_name.to_owned(),
            };
            if last == Some((a, b)) {
                if let Some(c) = out.last_mut() {
                    c.shared.push(shared);
                }
                continue;
            }
            last = Some((a, b));
            let (ia, ib) = (ids[a as usize].clone(), ids[b as usize].clone());
            out.push(IdentityCandidate {
                previously_revoked: !revoked_pairs.is_empty()
                    && revoked_pairs.contains(&(ia.clone(), ib.clone())),
                a: ia,
                b: ib,
                shared: vec![shared],
            });
        }
        Ok(out)
    }

    /// 名寄せの候補を、`Identity` の衝突としてキューに出す。接続は作らない。
    ///
    /// 衝突のキューは今の状態に対する操作なので、版は取らず、常に最新を読む。
    ///
    /// すでに同じ組の `Identity` の衝突がある（`Open`・`Resolved` を問わない）組は出さない。解かれた衝突を
    /// 黙って開き直さないためで、開き直すかは人の判断（`reassess` ではなく新しい根拠での提案）。
    /// 返すのは、今回出した衝突の ID。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn open_identity_candidates(
        &self,
        opts: &NameOptions,
    ) -> Result<Vec<ConflictId>, Error> {
        let mut seen: BTreeSet<(IndividualId, IndividualId)> = BTreeSet::new();
        for st in [ConflictStatus::Open, ConflictStatus::Resolved] {
            for c in self.conflicts(st).await? {
                if c.kind != ConflictKind::Identity {
                    continue;
                }
                for cand in &c.candidates {
                    if let Candidate::ClaimIdentity { a, b, .. } = cand {
                        seen.insert(ordered(a.clone(), b.clone()));
                    }
                }
            }
        }
        let mut out = Vec::new();
        for c in self.identity_candidates(opts, None).await? {
            if seen.contains(&(c.a.clone(), c.b.clone())) {
                continue;
            }
            let names = c
                .shared
                .iter()
                .map(|s| format!("「{}」と「{}」", s.a_name, s.b_name))
                .collect::<Vec<_>>()
                .join("、");
            let mut basis = vec![Basis::statement(format!(
                "名前が一致する（{names}）。名前の一致は同一の根拠ではなく、確かめるための候補"
            ))?];
            if c.previously_revoked {
                basis.push(Basis::statement(
                    "この組をつなぐ接続は、過去に確定して取り消されている",
                )?);
            }
            out.push(
                self.open_conflict(NewConflict {
                    target: ConflictTarget::Individual(c.a.clone()),
                    kind: ConflictKind::Identity,
                    candidates: vec![Candidate::ClaimIdentity {
                        a: c.a,
                        b: c.b,
                        // 仮の根拠。この候補を人が書き換えずに確定すると、名前の一致だけを根拠にした接続になる。
                        // 衝突の候補をそのまま提案に写す入口は、いまの core には無い（人が根拠を書いて `propose` する）。
                        basis: Basis::statement(
                            "名寄せの候補（名前の一致）。確認者が同一とする根拠を書き足す",
                        )?,
                    }],
                    basis,
                })
                .await?,
            );
        }
        Ok(out)
    }
}

fn ordered(a: IndividualId, b: IndividualId) -> (IndividualId, IndividualId) {
    if a <= b { (a, b) } else { (b, a) }
}
