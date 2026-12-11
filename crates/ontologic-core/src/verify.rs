//! 検算（#12 の段 2）: 関数的な述語の矛盾と、出典の確かめ。
//!
//! 検算は**読み取りと衝突の出力だけ**で、事実も接続も変えない。結果を変える近似（打ち切り・サンプリング）は入れない
//! （決定の記録 0033）。
//!
//! 「関数的」の宣言は、語彙の事実として確定層に置く（決定の記録 0035）。述語 `P` が関数的とは、確定層に
//! `(P, FUNCTIONAL, "true")` の事実が有効であること。`owl:FunctionalProperty` は使わない（0019）。

use std::collections::{BTreeMap, BTreeSet};

use crate::backend::{
    Backend, ConflictKind, ConflictStatus, ConflictTarget, FactQuery, NewConflict, RawTerm,
};
use crate::model::{
    Basis, Candidate, ConflictId, Fact, FactKey, IndividualId, Iri, Literal, Location, RecordId,
    Source, Term, VersionNo,
};
use crate::records::RecordIndex;
use crate::{Error, Store};

/// 述語が関数的である印の述語。語彙の事実 `(P, FUNCTIONAL, "true")` で宣言する。
pub const FUNCTIONAL: &str = "urn:ontologic:vocab:functional";

/// 同じ個体の同じ関数的な述語に、食い違う目的語が同時に有効である。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contradiction {
    pub predicate: Iri,
    /// 個体の代表（接続でつながった個体は同じ代表）。個体でない主語は、その主語。
    pub subject: Iri,
    /// 食い違う事実（同時に有効なもの）。2 件以上。
    pub facts: Vec<Fact>,
}

fn is_true(t: &Term) -> bool {
    matches!(t, Term::Literal(Literal::Plain(v) | Literal::Typed { value: v, .. }) if v == "true")
}

fn target_of(subject: &Iri) -> ConflictTarget {
    IndividualId::from_iri(subject).map_or_else(
        || ConflictTarget::Fact(subject.clone()),
        ConflictTarget::Individual,
    )
}

impl<B: Backend> Store<B> {
    /// 関数的と宣言された述語の矛盾を返す（読み取りだけ）。
    ///
    /// 照合するのは、`at` で同時に有効な事実どうしだけ（取り消し・置き換え済みの事実は数えない）。同じ個体かどうかは、
    /// 人が確定した接続（`identity_view`）だけで決める。名前の一致では寄せない。関数的と宣言されていない述語は、
    /// 目的語が複数あっても矛盾にしない。目的語は `Term` の等しさで比べる（`"田中"` と `"田中"@ja` は別の値）。
    /// `NoRecord`（記録なしと確かめた）と値は食い違う。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn check_contradictions(
        &self,
        at: Option<VersionNo>,
    ) -> Result<Vec<Contradiction>, Error> {
        let marker = Iri::new(FUNCTIONAL)?;
        let decls = self
            .facts(
                &FactQuery {
                    subject: None,
                    predicate: Some(marker),
                },
                at,
            )
            .await?;
        let functional: BTreeSet<Iri> = decls
            .into_iter()
            .filter(|d| is_true(d.fact.object()))
            .map(|d| d.fact.subject().clone())
            .collect();
        if functional.is_empty() {
            return Ok(Vec::new());
        }
        let view = self.identity_view(at).await?;
        let mut out = Vec::new();
        for pred in functional {
            let rows = self
                .facts(
                    &FactQuery {
                        subject: None,
                        predicate: Some(pred.clone()),
                    },
                    at,
                )
                .await?;
            // 代表（個体でなければ主語そのもの）→ 事実
            let mut groups: BTreeMap<Iri, Vec<Fact>> = BTreeMap::new();
            for r in rows {
                let key = IndividualId::from_iri(r.fact.subject()).map_or_else(
                    || r.fact.subject().clone(),
                    |i| view.representative(&i).iri(),
                );
                groups.entry(key).or_default().push(r.fact);
            }
            for (subject, facts) in groups {
                let distinct: BTreeSet<String> =
                    facts.iter().map(|f| format!("{:?}", f.object())).collect();
                if distinct.len() > 1 {
                    out.push(Contradiction {
                        predicate: pred.clone(),
                        subject,
                        facts,
                    });
                }
            }
        }
        Ok(out)
    }

    /// 矛盾を `SourceContradiction` の衝突としてキューに出す。事実は変えない。最新の確定層を読む。
    ///
    /// 同じ事実の組（`Retract` の候補の集合）の `SourceContradiction` の衝突が、`Open` でも `Resolved` でもすでに
    /// あれば出さない。返すのは今回出した衝突の ID。候補は各事実の `Retract` で、根拠は仮（その事実自身の出典）。
    /// 人が選んで根拠を書き足し、`resolve_conflict` のあとで提案する（衝突が開いている間は対象の確定が止まる）。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn open_contradictions(&self) -> Result<Vec<ConflictId>, Error> {
        let mut seen: BTreeSet<Vec<String>> = BTreeSet::new();
        for st in [ConflictStatus::Open, ConflictStatus::Resolved] {
            for c in self.conflicts(st).await? {
                if c.kind == ConflictKind::SourceContradiction {
                    seen.insert(retract_keys(&c.candidates));
                }
            }
        }
        let mut out = Vec::new();
        for c in self.check_contradictions(None).await? {
            let cands: Vec<Candidate> = c
                .facts
                .iter()
                .map(|f| Candidate::Retract {
                    key: f.key(),
                    basis: f.source().clone(),
                })
                .collect();
            let key = retract_keys(&cands);
            if seen.contains(&key) {
                continue;
            }
            let lines = c
                .facts
                .iter()
                .map(|f| {
                    format!(
                        "{:?}（出典 {} {}）",
                        f.object(),
                        f.source().record().as_str(),
                        f.source().location().as_str()
                    )
                })
                .collect::<Vec<_>>()
                .join(" と ");
            out.push(
                self.open_conflict(NewConflict {
                    target: target_of(&c.subject),
                    kind: ConflictKind::SourceContradiction,
                    candidates: cands,
                    basis: vec![Basis::statement(format!(
                        "関数的な述語 {} の目的語が食い違う: {lines}",
                        c.predicate.as_str()
                    ))?],
                })
                .await?,
            );
        }
        Ok(out)
    }

    /// 出典を確かめる（読み取りだけ）。確定層の有効な事実すべてについて:
    /// (i) 出典の記録が登録済みか、(ii) `index` を渡したときだけ、出典の位置が索引にあるか。
    ///
    /// `index` が無い、または記録が索引に無いときの (ii) は「確かめていない」で、合格には数えない
    /// （`SourceReport::location_unchecked`）。
    ///
    /// # Errors
    /// バックエンドの失敗、索引を読めないとき。
    pub async fn check_sources(
        &self,
        index: Option<&RecordIndex>,
        at: Option<VersionNo>,
    ) -> Result<SourceReport, Error> {
        let rows = self.backend().facts(&FactQuery::default(), at).await?;
        let indexed: Option<BTreeSet<RecordId>> = match index {
            Some(i) => Some(
                i.list()
                    .map_err(|e| Error::InvalidInput(format!("索引を読めない: {e:?}")))?
                    .into_iter()
                    .map(|r| r.id)
                    .collect(),
            ),
            None => None,
        };
        let mut rep = SourceReport::default();
        let mut known: BTreeMap<RecordId, bool> = BTreeMap::new();
        for r in rows {
            rep.checked += 1;
            let rec = r.source.record.clone();
            let registered = if let Some(v) = known.get(&rec) {
                *v
            } else {
                let v = self.backend().record(&rec).await?.is_some();
                known.insert(rec.clone(), v);
                v
            };
            let object = match &r.object {
                RawTerm::Iri(i) => Term::Iri(i.clone()),
                RawTerm::Plain(v) => Term::Literal(Literal::Plain(v.clone())),
                RawTerm::Lang { value, lang } => Term::Literal(Literal::Lang {
                    value: value.clone(),
                    lang: lang.clone(),
                }),
                RawTerm::Typed { value, datatype } => Term::Literal(Literal::Typed {
                    value: value.clone(),
                    datatype: datatype.clone(),
                }),
                RawTerm::NoRecord => Term::NoRecord,
            };
            let loc = Location::new(r.source.location.clone())?;
            let source = Source::issue(rec.clone(), loc);
            let key = Fact::new(
                r.subject.clone(),
                r.predicate.clone(),
                object,
                source.clone(),
            )
            .key();
            if !registered {
                rep.missing_records.push((key, rec));
                continue;
            }
            match (index, &indexed) {
                (Some(ix), Some(ids)) if ids.contains(&rec) => {
                    let text = ix
                        .text_at(&source)
                        .map_err(|e| Error::InvalidInput(format!("索引を読めない: {e:?}")))?;
                    if text.is_empty() {
                        rep.missing_locations.push(key);
                    } else {
                        rep.location_verified += 1;
                    }
                }
                _ => rep.location_unchecked += 1,
            }
        }
        Ok(rep)
    }
}

/// 出典の確かめの結果。`location_unchecked` は合格ではない（確かめていない）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceReport {
    /// 見た事実の数。
    pub checked: usize,
    /// (i) 出典の記録が登録されていない事実。
    pub missing_records: Vec<(FactKey, RecordId)>,
    /// (ii) 記録は索引にあるが、位置が索引に無い事実。
    pub missing_locations: Vec<FactKey>,
    /// (ii) 位置が索引にあると確かめた事実の数。
    pub location_verified: usize,
    /// (ii) 確かめていない事実の数（索引を渡していない、または記録が索引に無い）。
    pub location_unchecked: usize,
}

fn retract_keys(c: &[Candidate]) -> Vec<String> {
    let mut v: Vec<String> = c
        .iter()
        .filter_map(|x| match x {
            Candidate::Retract { key, .. } => Some(format!("{:?}", key.fact())),
            _ => None,
        })
        .collect();
    v.sort();
    v
}
