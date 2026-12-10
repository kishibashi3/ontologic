//! バックエンド評価（#2 の `docs/backend-eval.md` §2・§5）の試作。Oxigraph のメモリ内ストア上に、
//! 「提案→接続→確定→断面」の 1 本を書く。コアライブラリの API ではない。

use oxigraph::model::vocab::rdf;
use oxigraph::model::{GraphName, Literal, NamedNode, Quad, Term};
use oxigraph::sparql::{QueryResults, SparqlEvaluator};
use oxigraph::store::Store;

pub const ONT: &str = "https://ontologic.example/ont#";
pub const G: &str = "https://ontologic.example/g/";

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// 出典（記録と位置）または根拠が無い、または記録が未登録
    NoSource,
    /// 提案者と承認者が同じ
    SelfApproval,
    /// 未解決の衝突が残っている
    OpenConflict,
    /// 対象が無い、または状態が合わない
    NotFound,
    Store(String),
}

fn st<E: std::fmt::Display>(e: E) -> Error {
    Error::Store(e.to_string())
}

pub enum Obj<'a> {
    Iri(&'a str),
    Lit(&'a str),
}

pub struct Fact<'a> {
    pub s: &'a str,
    pub p: &'a str,
    pub o: Obj<'a>,
}

/// 出典。記録と、その中の位置。
pub struct Source<'a> {
    pub record: &'a str,
    pub location: &'a str,
}

/// 断面の 1 行（課題）。個体は名寄せの結果の代表に寄せる。
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct IssueRow {
    pub issue: String,
    pub title: String,
    /// 担当者の代表。`ont:NoRecord` のときは `None`（断面では「記録なし」と出す）
    pub assignee: Option<String>,
}

pub struct Proto {
    store: Store,
}

fn ont(local: &str) -> Result<NamedNode, Error> {
    NamedNode::new(format!("{ONT}{local}")).map_err(st)
}

fn iri(s: &str) -> Result<NamedNode, Error> {
    NamedNode::new(s).map_err(st)
}

fn meta() -> Result<NamedNode, Error> {
    NamedNode::new(format!("{G}meta")).map_err(st)
}

fn local(s: &str) -> String {
    let tail = s.rsplit(['/', '#']).next().unwrap_or(s);
    tail.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

impl Default for Proto {
    fn default() -> Self {
        Self::new()
    }
}

impl Proto {
    /// 試作の入口。構築の失敗は試作では致命なので、メモリ内ストアの失敗は `Store` の中身を返さず空で起こさない。
    pub fn try_new() -> Result<Self, Error> {
        let p = Proto {
            store: Store::new().map_err(st)?,
        };
        // 「記録なし」を、明示の記録として最初から登録する
        p.add_record(&format!("{ONT}NoRecord"))?;
        Ok(p)
    }

    pub fn new() -> Self {
        // メモリ内ストアの生成は失敗しない（失敗するのは永続化のときだけ）。
        match Self::try_new() {
            Ok(p) => p,
            Err(e) => panic!("メモリ内ストアの生成に失敗: {e:?}"),
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    fn put(&self, g: &NamedNode, s: &NamedNode, p: &str, o: impl Into<Term>) -> Result<(), Error> {
        let q = Quad::new(s.clone(), ont(p)?, o, GraphName::NamedNode(g.clone()));
        self.store.insert(&q).map_err(st)
    }

    fn put_meta(&self, s: &NamedNode, p: &str, o: impl Into<Term>) -> Result<(), Error> {
        self.put(&meta()?, s, p, o)
    }

    /// SELECT を実行し、各行を変数の順に並べて返す
    pub fn select(&self, q: &str) -> Result<Vec<Vec<Option<Term>>>, Error> {
        let prepared = SparqlEvaluator::new().parse_query(q).map_err(st)?;
        match prepared.on_store(&self.store).execute().map_err(st)? {
            QueryResults::Solutions(sols) => {
                let vars: Vec<String> = sols
                    .variables()
                    .iter()
                    .map(|v| v.as_str().to_owned())
                    .collect();
                let mut rows = Vec::new();
                for s in sols {
                    let s = s.map_err(st)?;
                    rows.push(vars.iter().map(|v| s.get(v.as_str()).cloned()).collect());
                }
                Ok(rows)
            }
            _ => Err(Error::Store("SELECT でない".into())),
        }
    }

    // ---- 提案 ----

    pub fn add_record(&self, record: &str) -> Result<(), Error> {
        let q = Quad::new(
            iri(record)?,
            rdf::TYPE,
            ont("Record")?,
            GraphName::NamedNode(meta()?),
        );
        self.store.insert(&q).map_err(st)
    }

    /// 提案層に事実を入れる。出典（登録済みの記録と位置）が無ければ入らない。
    pub fn propose(&self, src: &Source, by: &str, facts: &[Fact]) -> Result<NamedNode, Error> {
        if src.record.is_empty() || src.location.is_empty() {
            return Err(Error::NoSource);
        }
        let rec = iri(src.record)?;
        let is_rec = Quad::new(
            rec.clone(),
            rdf::TYPE,
            ont("Record")?,
            GraphName::NamedNode(meta()?),
        );
        if !self.store.contains(&is_rec).map_err(st)? {
            return Err(Error::NoSource);
        }
        let g = iri(&format!(
            "{G}proposal/{}@{}",
            local(src.record),
            local(src.location)
        ))?;
        self.put_meta(&g, "layer", ont("Proposal")?)?;
        self.put_meta(&g, "record", rec)?;
        self.put_meta(&g, "location", Literal::new_simple_literal(src.location))?;
        self.put_meta(&g, "proposedBy", iri(by)?)?;
        for f in facts {
            let q = Quad::new(
                iri(f.s)?,
                iri(f.p)?,
                o_of(&f.o)?,
                GraphName::NamedNode(g.clone()),
            );
            self.store.insert(&q).map_err(st)?;
        }
        Ok(g)
    }
}

fn o_of(o: &Obj) -> Result<Term, Error> {
    Ok(match o {
        Obj::Iri(i) => iri(i)?.into(),
        Obj::Lit(l) => Literal::new_simple_literal(*l).into(),
    })
}
