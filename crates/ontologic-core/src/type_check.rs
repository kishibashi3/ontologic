//! 型の適合の検算（#12 の段 3）。
//!
//! 述語の定義域・値域は、語彙の事実として確定層にある（`rdfs:domain`・`rdfs:range`。決定の記録 0019・0021）。
//! 個体の型は `rdf:type` の事実、クラスの上下は `rdfs:subClassOf` の事実で読む。確定層だけを読み、事実は変えない。
//! 打ち切り・サンプリングは入れない（決定の記録 0033）。型の判断は決定の記録 0036。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::backend::{
    Backend, ConflictKind, ConflictStatus, ConflictTarget, FactQuery, NewConflict,
};
use crate::model::{
    Basis, Candidate, ConflictId, Fact, FactKey, IndividualId, Iri, Literal, Term, VersionNo,
};
use crate::verify::{subject_rep, term_key};
use crate::view::IdentityView;
use crate::{Error, Store};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const RDFS_DOMAIN: &str = "http://www.w3.org/2000/01/rdf-schema#domain";
const RDFS_RANGE: &str = "http://www.w3.org/2000/01/rdf-schema#range";
const RDFS_SUBCLASS: &str = "http://www.w3.org/2000/01/rdf-schema#subClassOf";
const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const RDFS_LITERAL: &str = "http://www.w3.org/2000/01/rdf-schema#Literal";
const RDF_LANG_STRING: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#langString";

/// どちらの宣言に照らしたか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    /// 主語が述語の定義域（`rdfs:domain`）の型であること。
    Domain,
    /// 目的語が述語の値域（`rdfs:range`）の型であること。
    Range,
}

/// 型の適合の結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeVerdict {
    /// 既知の型のどれも、期待する型でない。
    Mismatch { actual: Vec<Iri> },
    /// 確定層に型の事実（`rdf:type`）が無く、確かめられない（不適合とは別。合格でもない）。
    Unknown,
}

/// 型の適合の検算で見つかったもの。`fact` が、述語の宣言（`expected`）に照らしてどうか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeIssue {
    pub fact: Fact,
    pub side: Side,
    pub expected: Iri,
    pub verdict: TypeVerdict,
}

/// 型の適合の検算の件数。`unknown` は不適合にも合格にも数えない（確かめられなかった件数）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypeReport {
    /// 照合した件数（述語の宣言ごと・側ごとに、事実 1 件で 1 件）。
    pub checked: usize,
    /// 期待の型に合った件数。
    pub passed: usize,
    /// 期待の型と違った件数。
    pub mismatched: usize,
    /// 型の事実が無く、確かめられなかった件数。
    pub unknown: usize,
    /// `mismatched` と `unknown` の中身。
    pub issues: Vec<TypeIssue>,
}

struct Schema {
    domain: BTreeMap<Iri, BTreeSet<Iri>>,
    range: BTreeMap<Iri, BTreeSet<Iri>>,
    supers: BTreeMap<Iri, BTreeSet<Iri>>,
}

impl Schema {
    /// クラス `c` の上位（自分を含む。推移的）。
    fn ancestors(&self, c: &Iri) -> BTreeSet<Iri> {
        let mut out = BTreeSet::new();
        let mut stack = vec![c.clone()];
        while let Some(x) = stack.pop() {
            if !out.insert(x.clone()) {
                continue;
            }
            if let Some(s) = self.supers.get(&x) {
                stack.extend(s.iter().cloned());
            }
        }
        out
    }
}

impl TypeReport {
    fn record(&mut self, f: &Fact, side: Side, expected: &Iri, v: Option<TypeVerdict>) {
        self.checked += 1;
        match v {
            None => self.passed += 1,
            Some(v) => {
                match v {
                    TypeVerdict::Mismatch { .. } => self.mismatched += 1,
                    TypeVerdict::Unknown => self.unknown += 1,
                }
                self.issues.push(TypeIssue {
                    fact: f.clone(),
                    side,
                    expected: expected.clone(),
                    verdict: v,
                });
            }
        }
    }
}

fn is_literal_range(i: &Iri) -> bool {
    matches!(i.as_str(), RDFS_LITERAL | RDF_LANG_STRING)
}

fn is_xsd(i: &Iri) -> bool {
    i.as_str().starts_with(XSD)
}

impl<B: Backend> Store<B> {
    /// 型の適合を検算する（読み取りだけ）。
    ///
    /// 述語 P に定義域 D があれば、P を使う事実の主語は型 D（または D の下位）でなければならない。値域 R があれば、
    /// 目的語は型 R（または下位）でなければならない（複数の宣言はすべて満たす）。型は `rdf:type` の事実で、人が確定した
    /// 接続でつながった個体の型は合わせる（名前の一致では寄せない）。型の事実が無い個体は `Unknown`（不適合ではなく、
    /// 確かめられない）。値域が `xsd:` のデータ型のときは、リテラルの型を見る（言語タグなし・型なしは `xsd:string`）。値域がクラスで目的語が
    /// リテラルなら `Mismatch`。`NoRecord`（記録なしと確かめた）は見ない。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn check_types(&self, at: Option<VersionNo>) -> Result<Vec<TypeIssue>, Error> {
        Ok(self.type_report(at).await?.issues)
    }

    /// `check_types` と同じ照合で、件数（合格・不適合・確かめられなかった）も返す。`Unknown` は合格にも不適合にも数えない。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn type_report(&self, at: Option<VersionNo>) -> Result<TypeReport, Error> {
        let pred = |s: &str| -> Result<FactQuery, Error> {
            Ok(FactQuery {
                subject: None,
                predicate: Some(Iri::new(s)?),
            })
        };
        let mut schema = Schema {
            domain: BTreeMap::new(),
            range: BTreeMap::new(),
            supers: BTreeMap::new(),
        };
        for (q, which) in [(RDFS_DOMAIN, 0), (RDFS_RANGE, 1), (RDFS_SUBCLASS, 2)] {
            for sf in self.facts(&pred(q)?, at).await? {
                let Term::Iri(o) = sf.fact.object() else {
                    continue;
                };
                let m = match which {
                    0 => &mut schema.domain,
                    1 => &mut schema.range,
                    _ => &mut schema.supers,
                };
                m.entry(sf.fact.subject().clone())
                    .or_default()
                    .insert(o.clone());
            }
        }
        if schema.domain.is_empty() && schema.range.is_empty() {
            return Ok(TypeReport::default());
        }
        let view = self.identity_view(at).await?;
        // 主語の代表 → 型（上位を含む）
        let mut types: BTreeMap<Iri, BTreeSet<Iri>> = BTreeMap::new();
        for sf in self.facts(&pred(RDF_TYPE)?, at).await? {
            if let Term::Iri(c) = sf.fact.object() {
                let e = types
                    .entry(subject_rep(sf.fact.subject(), &view))
                    .or_default();
                e.extend(schema.ancestors(c));
            }
        }
        let mut preds: BTreeSet<Iri> = schema.domain.keys().cloned().collect();
        preds.extend(schema.range.keys().cloned());
        let mut rep = TypeReport::default();
        for p in preds {
            for sf in self
                .facts(
                    &FactQuery {
                        subject: None,
                        predicate: Some(p.clone()),
                    },
                    at,
                )
                .await?
            {
                let f = sf.fact;
                for d in schema.domain.get(&p).into_iter().flatten() {
                    let have = types.get(&subject_rep(f.subject(), &view));
                    rep.record(&f, Side::Domain, d, verdict(have, d));
                }
                for r in schema.range.get(&p).into_iter().flatten() {
                    if matches!(f.object(), Term::NoRecord) {
                        continue; // 「記録なし」と確かめたものは、照合の対象にしない
                    }
                    rep.record(
                        &f,
                        Side::Range,
                        r,
                        range_verdict(f.object(), r, &types, &view),
                    );
                }
            }
        }
        Ok(rep)
    }

    /// 型の適合の結果を衝突としてキューに出す。事実は変えず、確定を止めない。最新を読む。
    ///
    /// 不適合は `TypeMismatch`、型が不明なものは `Other("型が不明")`。同じ事実（主語・述語・目的語）の、
    /// 同じ側・同じ期待の型・同じ種別の衝突が、**その出典の事実**を候補に持って `Open` ですでにあれば出さない。
    /// 別の出典から後で来た事実は、新しい衝突として出す。出典違いの同じ三つ組は 1 件の衝突にまとめ、候補は
    /// 出典違いのすべての事実の `Retract` を並べる（根拠は仮: その事実自身の出典。人が根拠を書き足して提案する）。
    ///
    /// `Resolved` の衝突は、候補の事実が**すべて確定層にまだあるとき**（取り消さずに「問題なし」と閉じたとき）だけ、
    /// その事実を受け持って出さない。候補の一部が確定層から消えているときは、残った事実を出す（#191）。限界:
    /// - 取り消さずに閉じた後に、候補の 1 件が別の理由で取り下げられると、残りが 1 回上がる
    /// - 取り下げた事実を同じ出典で足し直すと、古い `Resolved` の衝突がまた受け持ち、その事実は上がらない
    ///
    /// 確定層の事実は、`Resolved` の型の衝突の候補の（主語, 述語）ごとに読む。候補と同じ（主語, 述語）の事実の
    /// どれかの出典が読めないときは、全体が `Err` になる。語彙に述語の定義域・値域がある間は、その述語の事実を
    /// `check_types` がすでに読んでいるので、この絞った読みで新しく `Err` が増えることはない。ただし、述語の定義域・値域が
    /// 取り下げられて語彙から外れると、`check_types` はその述語の事実を読まなくなるが、`Resolved` の候補が残っていれば
    /// ここでは読む。その事実の出典が読めないときは、この場合に限って `Err` が増える。
    ///
    /// # Errors
    /// バックエンドの失敗。
    pub async fn open_type_issues(&self) -> Result<Vec<ConflictId>, Error> {
        let view = self.identity_view(None).await?;
        // すでにある衝突が受け持つ事実（出典ごと）。鍵は事実の側・期待の型・種別・三つ組と、出典。
        // Open の衝突は、候補の事実すべてを受け持つ。Resolved の衝突は、候補の事実がまだすべて確定層にあるとき
        // （人が「問題なし」と閉じたとき）だけ受け持つ。候補の一部が取り消されて閉じたときは、残った事実を
        // 受け持たない（残りは型の検算の候補に上がる。#191）。限界は doc comment に書く。
        let mut seen: BTreeSet<String> = BTreeSet::new();
        // 確定層の事実。Resolved の型の衝突の候補の（主語, 述語）ごとに、必要になったときだけ読む。
        let mut alive: HashMap<(Iri, Iri), HashSet<FactKey>> = HashMap::new();
        for st in [ConflictStatus::Open, ConflictStatus::Resolved] {
            for c in self.conflicts(st).await? {
                if !is_type_kind(&c.kind) {
                    continue;
                }
                let head = match c.basis.first() {
                    Some(Basis::Statement(s)) => s.lines().next().unwrap_or("").to_owned(),
                    _ => continue,
                };
                let keys: Vec<&FactKey> = c
                    .candidates
                    .iter()
                    .filter_map(|cand| match cand {
                        Candidate::Retract { key, .. } => Some(key),
                        _ => None,
                    })
                    .collect();
                if st == ConflictStatus::Resolved {
                    let mut retracted = false;
                    for k in &keys {
                        let at = (k.fact().subject().clone(), k.fact().predicate().clone());
                        if !alive.contains_key(&at) {
                            let query = FactQuery {
                                subject: Some(at.0.clone()),
                                predicate: Some(at.1.clone()),
                            };
                            let now = self
                                .facts(&query, None)
                                .await?
                                .into_iter()
                                .map(|r| r.fact.key())
                                .collect();
                            alive.insert(at.clone(), now);
                        }
                        if !alive[&at].contains(*k) {
                            retracted = true;
                            break;
                        }
                    }
                    if retracted {
                        continue;
                    }
                }
                for key in keys {
                    seen.insert(source_issue_key(&c.kind, &head, key.fact(), &view));
                }
            }
        }
        // 出典だけが違う同じ三つ組は 1 件の衝突にまとめる。まとめた衝突の候補は、出典違いのすべての事実の `Retract` を並べる
        // 組の添字を `BTreeMap` で引いて、まとめを O(n log k) にする（先頭から探すと O(n×k)。k は組の数）。出す順は最初に現れた順。
        let mut groups: Vec<Vec<TypeIssue>> = Vec::new();
        let mut index: BTreeMap<String, usize> = BTreeMap::new();
        for i in self.check_types(None).await? {
            let (kind, head) = describe(&i);
            let key = issue_key(&kind, &head, &i.fact, &view);
            if seen.contains(&source_issue_key(&kind, &head, &i.fact, &view)) {
                continue;
            }
            match index.get(&key) {
                Some(&at) => groups[at].push(i),
                None => {
                    index.insert(key, groups.len());
                    groups.push(vec![i]);
                }
            }
        }
        let mut out = Vec::new();
        for issues in groups {
            let i = &issues[0];
            let (kind, head) = describe(i);
            let others: String = issues[1..]
                .iter()
                .map(|o| {
                    format!(
                        "\n同じ事実の別の出典: {} {}",
                        o.fact.source().record().as_str(),
                        o.fact.source().location().as_str()
                    )
                })
                .collect();
            let candidates: Vec<Candidate> = issues
                .iter()
                .map(|o| Candidate::Retract {
                    key: o.fact.key(),
                    basis: o.fact.source().clone(),
                })
                .collect();
            let detail = match &i.verdict {
                TypeVerdict::Mismatch { actual } => format!(
                    "実際の型: {}",
                    if actual.is_empty() {
                        "（リテラル）".to_owned()
                    } else {
                        actual
                            .iter()
                            .map(Iri::as_str)
                            .collect::<Vec<_>>()
                            .join("、")
                    }
                ),
                TypeVerdict::Unknown => "型の事実（rdf:type）が確定層に無い".to_owned(),
            };
            let target = IndividualId::from_iri(i.fact.subject()).map_or_else(
                || ConflictTarget::Fact(i.fact.subject().clone()),
                ConflictTarget::Individual,
            );
            out.push(
                self.open_conflict(NewConflict {
                    target,
                    kind,
                    candidates,
                    basis: vec![Basis::statement(format!(
                        "{head}\n事実: {} {} {:?}（出典 {} {}）\n{detail}{others}",
                        i.fact.subject().as_str(),
                        i.fact.predicate().as_str(),
                        i.fact.object(),
                        i.fact.source().record().as_str(),
                        i.fact.source().location().as_str()
                    ))?],
                })
                .await?,
            );
        }
        Ok(out)
    }
}

fn is_type_kind(k: &ConflictKind) -> bool {
    matches!(k, ConflictKind::TypeMismatch)
        || matches!(k, ConflictKind::Other(s) if s == UNKNOWN_KIND)
}

const UNKNOWN_KIND: &str = "型が不明";

fn describe(i: &TypeIssue) -> (ConflictKind, String) {
    let side = match i.side {
        Side::Domain => "定義域",
        Side::Range => "値域",
    };
    let head = format!("{side} {} に照らす", i.expected.as_str());
    match i.verdict {
        TypeVerdict::Mismatch { .. } => (ConflictKind::TypeMismatch, head),
        TypeVerdict::Unknown => (ConflictKind::Other(UNKNOWN_KIND.to_owned()), head),
    }
}

/// `issue_key` に出典を足した鍵。すでにある衝突が、どの出典の事実を受け持つかを引く。
fn source_issue_key(kind: &ConflictKind, head: &str, f: &Fact, view: &IdentityView) -> String {
    format!(
        "{}|{}|{}",
        issue_key(kind, head, f, view),
        f.source().record().as_str(),
        f.source().location().as_str()
    )
}

fn issue_key(kind: &ConflictKind, head: &str, f: &Fact, view: &IdentityView) -> String {
    format!(
        "{kind:?}|{head}|{}|{}|{}",
        f.subject().as_str(),
        f.predicate().as_str(),
        term_key(f.object(), view)
    )
}

fn verdict(have: Option<&BTreeSet<Iri>>, expected: &Iri) -> Option<TypeVerdict> {
    match have {
        None => Some(TypeVerdict::Unknown),
        Some(t) if t.contains(expected) => None,
        Some(t) => Some(TypeVerdict::Mismatch {
            actual: t.iter().cloned().collect(),
        }),
    }
}

fn range_verdict(
    object: &Term,
    expected: &Iri,
    types: &BTreeMap<Iri, BTreeSet<Iri>>,
    view: &IdentityView,
) -> Option<TypeVerdict> {
    match object {
        // `NoRecord` は呼び出し側で照合の対象から外してある（ここには来ない）
        Term::NoRecord => None,
        Term::Iri(o) => {
            if is_xsd(expected) || is_literal_range(expected) {
                // IRI はデータ型の値にならない
                return Some(TypeVerdict::Mismatch { actual: Vec::new() });
            }
            verdict(types.get(&subject_rep(o, view)), expected)
        }
        Term::Literal(l) => {
            if expected.as_str() == RDFS_LITERAL {
                None // すべてのリテラルが `rdfs:Literal` の値
            } else if expected.as_str() == RDF_LANG_STRING {
                if matches!(l, Literal::Lang { .. }) {
                    None
                } else {
                    Some(TypeVerdict::Mismatch { actual: Vec::new() })
                }
            } else if is_xsd(expected) {
                let dt = match l {
                    Literal::Plain(_) | Literal::Lang { .. } => format!("{XSD}string"),
                    Literal::Typed { datatype, .. } => datatype.as_str().to_owned(),
                };
                (dt != expected.as_str()).then_some(TypeVerdict::Mismatch {
                    actual: Iri::new(dt).into_iter().collect(),
                })
            } else {
                Some(TypeVerdict::Mismatch { actual: Vec::new() })
            }
        }
    }
}
