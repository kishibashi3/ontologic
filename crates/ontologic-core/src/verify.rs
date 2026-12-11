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
use crate::view::IdentityView;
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

const XSD_BOOLEAN: &str = "http://www.w3.org/2001/XMLSchema#boolean";

/// 宣言の目的語が真偽のどちらか。`"true"` / `"false"` の `Plain` か `xsd:boolean` だけを宣言として読む。
fn declared(t: &Term) -> Option<bool> {
    let v = match t {
        Term::Literal(Literal::Plain(v)) => v,
        Term::Literal(Literal::Typed { value, datatype }) if datatype.as_str() == XSD_BOOLEAN => {
            value
        }
        _ => return None,
    };
    match v.as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// 目的語の比較キー。個体を指す IRI は代表に寄せる（人が確定した接続だけ）。`Debug` の形に頼らない。
pub(crate) fn term_key(t: &Term, view: &IdentityView) -> String {
    match t {
        Term::Iri(i) => IndividualId::from_iri(i).map_or_else(
            || format!("i:{}", i.as_str()),
            |id| format!("i:{}", view.representative(&id).iri().as_str()),
        ),
        Term::Literal(Literal::Plain(v)) => format!("p:{v}"),
        Term::Literal(Literal::Lang { value, lang }) => format!("l:{lang}:{value}"),
        Term::Literal(Literal::Typed { value, datatype }) => {
            format!("t:{}:{value}", datatype.as_str())
        }
        Term::NoRecord => "n:".to_owned(),
    }
}

/// 矛盾の同一性の鍵: 述語・主語の代表・食い違う目的語の集合。出典は入れない（同じ食い違いに別の出典が
/// 増えても、同じ矛盾）。
type ContradictionKey = (Iri, Iri, BTreeSet<String>);

pub(crate) fn subject_rep(subject: &Iri, view: &IdentityView) -> Iri {
    IndividualId::from_iri(subject)
        .map_or_else(|| subject.clone(), |i| view.representative(&i).iri())
}

fn contradiction_key(facts: &[Fact], view: &IdentityView) -> Option<ContradictionKey> {
    let first = facts.first()?;
    Some((
        first.predicate().clone(),
        subject_rep(first.subject(), view),
        facts.iter().map(|f| term_key(f.object(), view)).collect(),
    ))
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
        // 有効な宣言が `"true"` と `"false"` の両方あるときは、`"false"` を優先して関数的としない（明示の取りやめ。決定の記録 0035）
        let mut truthy: BTreeSet<Iri> = BTreeSet::new();
        let mut falsy: BTreeSet<Iri> = BTreeSet::new();
        for d in decls {
            match declared(d.fact.object()) {
                Some(true) => truthy.insert(d.fact.subject().clone()),
                Some(false) => falsy.insert(d.fact.subject().clone()),
                None => false,
            };
        }
        let functional: BTreeSet<Iri> = truthy.difference(&falsy).cloned().collect();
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
                groups
                    .entry(subject_rep(r.fact.subject(), &view))
                    .or_default()
                    .push(r.fact);
            }
            for (subject, facts) in groups {
                let distinct: BTreeSet<String> =
                    facts.iter().map(|f| term_key(f.object(), &view)).collect();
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
    /// 同じ矛盾（述語・主語の代表・食い違う目的語の集合が同じ。出典は問わない）の `SourceContradiction` の衝突が、
    /// `Open` でも `Resolved` でもすでにあれば出さない。返すのは今回出した衝突の ID。候補は各事実の `Retract` で、
    /// 根拠は仮（その事実自身の出典）なので、人が選んで根拠を書き足して提案する。
    ///
    /// **この衝突は確定を止めない**（#42 の guard は同一性の衝突と接続への衝突だけ）。キューの知らせとして出す。
    /// 食い違う目的語が増えた（集合が変わった）ときは新しい衝突が出て、古い衝突は自動では閉じない。
    /// 衝突の対象は、個体なら `Individual`、個体でない主語ならその主語の IRI の `Fact`。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn open_contradictions(&self) -> Result<Vec<ConflictId>, Error> {
        let view = self.identity_view(None).await?;
        let mut seen: BTreeSet<ContradictionKey> = BTreeSet::new();
        for st in [ConflictStatus::Open, ConflictStatus::Resolved] {
            for c in self.conflicts(st).await? {
                if c.kind == ConflictKind::SourceContradiction {
                    let facts: Vec<Fact> = retracted_facts(&c.candidates);
                    seen.extend(contradiction_key(&facts, &view));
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
            if contradiction_key(&c.facts, &view).is_some_and(|k| seen.contains(&k)) {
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
                i.list_versions(true)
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

fn retracted_facts(c: &[Candidate]) -> Vec<Fact> {
    c.iter()
        .filter_map(|x| match x {
            Candidate::Retract { key, .. } => Some(key.fact().clone()),
            _ => None,
        })
        .collect()
}
