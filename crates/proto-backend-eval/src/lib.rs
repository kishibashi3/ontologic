//! バックエンド評価（#2 の `docs/backend-eval.md` §2・§5）の試作。Oxigraph のメモリ内ストア上に、
//! 「提案→接続→確定→断面」の 1 本を書く。コアライブラリの API ではない。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use oxigraph::model::vocab::{rdf, xsd};
use oxigraph::model::{GraphName, Literal, NamedNode, NamedOrBlankNode, Quad, Term};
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
    seq: AtomicU64,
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
            seq: AtomicU64::new(0),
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

    fn next(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn put(&self, g: &NamedNode, s: &NamedNode, p: &str, o: impl Into<Term>) -> Result<(), Error> {
        let q = Quad::new(s.clone(), ont(p)?, o, GraphName::NamedNode(g.clone()));
        self.store.insert(&q).map_err(st)
    }

    fn put_meta_type(&self, s: &NamedNode, class: &str) -> Result<(), Error> {
        let q = Quad::new(
            s.clone(),
            rdf::TYPE,
            ont(class)?,
            GraphName::NamedNode(meta()?),
        );
        self.store.insert(&q).map_err(st)
    }

    fn put_meta(&self, s: &NamedNode, p: &str, o: impl Into<Term>) -> Result<(), Error> {
        self.put(&meta()?, s, p, o)
    }

    /// 管理グラフの `<s> ont:<p> ?o` の値を 1 つ読む
    fn get_meta(&self, s: &NamedNode, p: &str) -> Result<Option<Term>, Error> {
        let pn = ont(p)?;
        let m = meta()?;
        let sub: NamedOrBlankNode = s.clone().into();
        match self
            .store
            .quads_for_pattern(
                Some((&sub).into()),
                Some((&pn).into()),
                None,
                Some((&GraphName::NamedNode(m)).into()),
            )
            .next()
        {
            Some(q) => Ok(Some(q.map_err(st)?.object)),
            None => Ok(None),
        }
    }

    fn has_meta(&self, s: &NamedNode, p: &str, o: &NamedNode) -> Result<bool, Error> {
        Ok(self.get_meta(s, p)? == Some(Term::NamedNode(o.clone())))
    }

    fn set_meta(&self, s: &NamedNode, p: &str, o: impl Into<Term>) -> Result<(), Error> {
        self.update(&format!(
            "DELETE WHERE {{ GRAPH {} {{ {} {} ?o }} }}",
            meta()?,
            s,
            ont(p)?
        ))?;
        self.put_meta(s, p, o)
    }

    fn update(&self, q: &str) -> Result<(), Error> {
        self.store.update(q).map_err(st)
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

    // ---- 確定 ----

    /// 現在の版（確定のたびに 1 つ進む）。確定が無ければ 0。
    pub fn version(&self) -> Result<u64, Error> {
        let q = format!(
            "SELECT (MAX(?v) AS ?m) WHERE {{ GRAPH {} {{ ?c a <{}> ; <{}> ?v }} }}",
            meta()?,
            ont("Change")?.as_str(),
            ont("version")?.as_str()
        );
        match self.select(&q)?.first().and_then(|r| r[0].clone()) {
            Some(Term::Literal(l)) => l.value().parse().map_err(st),
            _ => Ok(0),
        }
    }

    fn new_change(&self, approver: &str) -> Result<(NamedNode, u64), Error> {
        let v = self.version()? + 1;
        let c = iri(&format!("{G}change/{v}"))?;
        self.put_meta_type(&c, "Change")?;
        self.put_meta(
            &c,
            "version",
            Literal::new_typed_literal(v.to_string(), xsd::INTEGER),
        )?;
        self.put_meta(&c, "approvedBy", self.actor(approver)?)?;
        Ok((c, v))
    }

    /// 提案層のグラフを確定層へ移す。承認者は、どのグラフの提案者とも違う主体でなければならない。
    /// 移したら版が 1 つ進む。返り値は新しい版。
    pub fn confirm(&self, graphs: &[NamedNode], approver: &str) -> Result<u64, Error> {
        let appr = iri(approver)?;
        for g in graphs {
            if !self.has_meta(g, "layer", &ont("Proposal")?)? {
                return Err(Error::NotFound);
            }
            if self.get_meta(g, "proposedBy")? == Some(Term::NamedNode(appr.clone())) {
                return Err(Error::SelfApproval);
            }
        }
        let (change, v) = self.new_change(approver)?;
        for g in graphs {
            let g2 = iri(&g.as_str().replacen("/proposal/", "/confirmed/", 1))?;
            let proposer = self.get_meta(g, "proposedBy")?.ok_or(Error::NotFound)?;
            // 事実を移す（挿入と削除を 1 つの更新で）
            self.update(&format!(
                "DELETE {{ GRAPH {g} {{ ?s ?p ?o }} }} INSERT {{ GRAPH {g2} {{ ?s ?p ?o }} }} WHERE {{ GRAPH {g} {{ ?s ?p ?o }} }}"
            ))?;
            // グラフの素性を引き継ぐ
            for k in ["record", "location"] {
                if let Some(t) = self.get_meta(g, k)? {
                    self.put_meta(&g2, k, t)?;
                }
            }
            self.put_meta(&g2, "layer", ont("Confirmed")?)?;
            self.put_meta(
                &g2,
                "introducedIn",
                Literal::new_typed_literal(v.to_string(), xsd::INTEGER),
            )?;
            self.put_meta(&g2, "proposedBy", proposer.clone())?;
            self.put_meta(&g2, "approvedBy", appr.clone())?;
            self.update(&format!(
                "DELETE WHERE {{ GRAPH {} {{ {g} ?p ?o }} }}",
                meta()?
            ))?;
            self.put_meta(&change, "to", g2)?;
            self.put_meta(&change, "proposedBy", proposer)?;
        }
        Ok(v)
    }

    /// 確定層のグラフを取り下げる（消さず、外れた版を記録する）。版が 1 つ進む。
    pub fn retract(&self, graph: &NamedNode, proposer: &str, approver: &str) -> Result<u64, Error> {
        if proposer == approver {
            return Err(Error::SelfApproval);
        }
        if !self.has_meta(graph, "layer", &ont("Confirmed")?)?
            || self.get_meta(graph, "retractedIn")?.is_some()
        {
            return Err(Error::NotFound);
        }
        let (change, v) = self.new_change(approver)?;
        self.put_meta(&change, "proposedBy", self.actor(proposer)?)?;
        self.put_meta(&change, "retracts", graph.clone())?;
        self.put_meta(
            graph,
            "retractedIn",
            Literal::new_typed_literal(v.to_string(), xsd::INTEGER),
        )?;
        Ok(v)
    }

    // ---- 接続（名寄せ） ----

    fn actor(&self, by: &str) -> Result<NamedNode, Error> {
        iri(by)
    }

    /// 同一性の主張（根拠つき）を提案する。`owl:sameAs` は使わない。根拠が空なら入らない。
    pub fn link_propose(
        &self,
        a: &str,
        b: &str,
        basis: &str,
        by: &str,
    ) -> Result<NamedNode, Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        let l = iri(&format!("{G}link/{}", self.next()))?;
        self.put_meta_type(&l, "IdentityLink")?;
        self.put_meta(&l, "a", iri(a)?)?;
        self.put_meta(&l, "b", iri(b)?)?;
        self.put_meta(&l, "basis", Literal::new_simple_literal(basis))?;
        self.put_meta(&l, "status", ont("Proposed")?)?;
        self.put_meta(&l, "proposedBy", self.actor(by)?)?;
        Ok(l)
    }

    /// 接続を確定する。提案者と同じ主体は承認できない。未解決の衝突が対象にあれば確定しない。
    pub fn link_confirm(&self, link: &NamedNode, approver: &str) -> Result<(), Error> {
        if self.get_meta(link, "proposedBy")? == Some(Term::NamedNode(iri(approver)?)) {
            return Err(Error::SelfApproval);
        }
        if self.has_meta(link, "status", &ont("Revoked")?)? {
            return Err(Error::NotFound);
        }
        if self.has_open_conflict(link)? {
            return Err(Error::OpenConflict);
        }
        self.set_meta(link, "status", ont("Confirmed")?)?;
        self.put_meta(link, "decidedBy", self.actor(approver)?)
    }

    /// 接続を取り消す。消さず、状態を `Revoked` にして、取り消しの根拠と主体を足す。
    pub fn link_revoke(&self, link: &NamedNode, by: &str, basis: &str) -> Result<(), Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        self.set_meta(link, "status", ont("Revoked")?)?;
        self.put_meta(link, "revokedBy", self.actor(by)?)?;
        self.put_meta(link, "revokeBasis", Literal::new_simple_literal(basis))
    }

    // ---- 衝突 ----

    /// 衝突（対象・種別・候補・根拠）を開く。
    pub fn conflict_open(
        &self,
        target: &NamedNode,
        kind: &str,
        candidates: &[&str],
        basis: &str,
    ) -> Result<NamedNode, Error> {
        let c = iri(&format!("{G}conflict/{}", self.next()))?;
        self.put_meta_type(&c, "Conflict")?;
        self.put_meta(&c, "target", target.clone())?;
        self.put_meta(&c, "kind", Literal::new_simple_literal(kind))?;
        for cand in candidates {
            self.put_meta(&c, "candidate", iri(cand)?)?;
        }
        self.put_meta(&c, "basis", Literal::new_simple_literal(basis))?;
        self.put_meta(&c, "status", ont("Open")?)?;
        Ok(c)
    }

    pub fn conflict_resolve(&self, c: &NamedNode, by: &str, basis: &str) -> Result<(), Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        self.set_meta(c, "status", ont("Resolved")?)?;
        self.put_meta(c, "resolvedBy", self.actor(by)?)?;
        self.put_meta(c, "resolutionBasis", Literal::new_simple_literal(basis))
    }

    fn has_open_conflict(&self, target: &NamedNode) -> Result<bool, Error> {
        let q = format!(
            "SELECT ?c WHERE {{ GRAPH {} {{ ?c <{}> {target} ; <{}> <{}> }} }}",
            meta()?,
            ont("target")?.as_str(),
            ont("status")?.as_str(),
            ont("Open")?.as_str()
        );
        Ok(!self.select(&q)?.is_empty())
    }

    /// 確定していて取り消されていない接続から、個体の代表（辞書順で最小）を引く表を作る。
    pub fn identity_map(&self) -> Result<HashMap<String, String>, Error> {
        let q = format!(
            "SELECT ?a ?b WHERE {{ GRAPH {} {{ ?l a <{}> ; <{}> ?a ; <{}> ?b ; <{}> <{}> }} }}",
            meta()?,
            ont("IdentityLink")?.as_str(),
            ont("a")?.as_str(),
            ont("b")?.as_str(),
            ont("status")?.as_str(),
            ont("Confirmed")?.as_str()
        );
        let mut parent: HashMap<String, String> = HashMap::new();
        fn find(parent: &mut HashMap<String, String>, x: &str) -> String {
            let mut r = x.to_owned();
            while let Some(p) = parent.get(&r) {
                if *p == r {
                    break;
                }
                r = p.clone();
            }
            parent.entry(r.clone()).or_insert_with(|| r.clone());
            r
        }
        for row in self.select(&q)? {
            let (Some(Term::NamedNode(a)), Some(Term::NamedNode(b))) = (&row[0], &row[1]) else {
                continue;
            };
            let (ra, rb) = (find(&mut parent, a.as_str()), find(&mut parent, b.as_str()));
            let (lo, hi) = if ra <= rb { (ra, rb) } else { (rb, ra) };
            parent.insert(hi, lo);
        }
        let keys: Vec<String> = parent.keys().cloned().collect();
        Ok(keys
            .into_iter()
            .map(|k| (k.clone(), find(&mut parent, &k)))
            .collect())
    }
}

fn o_of(o: &Obj) -> Result<Term, Error> {
    Ok(match o {
        Obj::Iri(i) => iri(i)?.into(),
        Obj::Lit(l) => Literal::new_simple_literal(*l).into(),
    })
}
