//! バックエンド評価（#2 の `docs/backend-eval.md` §2・§5）の試作。Oxigraph のメモリ内ストア上に、
//! 「提案→接続→確定→断面」の 1 本を書く。コアライブラリの API ではない。

pub mod mapping;
pub mod sqlite;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use oxigraph::io::RdfFormat;
use oxigraph::model::vocab::{rdf, xsd};
use oxigraph::model::{GraphName, Literal, NamedNode, NamedOrBlankNode, Quad, Term};
use oxigraph::sparql::{QueryResults, SparqlEvaluator};
use oxigraph::store::Store;

pub const ONT: &str = "https://ontologic.example/ont#";
pub const G: &str = "https://ontologic.example/g/";
/// 同一性の衝突の種別（`ont:kind`）。接続の確定を止める個体の衝突は、この種別だけ（設計書 §2.6）。
/// 属性の食い違いは、時点と出典が付けば履歴であり、衝突にしない。
pub const IDENTITY_KIND: &str = "同一性";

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
    /// 空の入力（確定するグラフが 1 つも無い）
    Empty,
    /// 同じ個体どうしの接続
    SelfLink,
    /// 同じ名前のグラフが既にある（提案のグラフは、既存のグラフに足さない）
    Exists,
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
    pub assignee: Assignee,
}

/// 断面の担当者。「記録なし」（欠落を確かめた）と「担当の事実が無い」は別に出す。
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Assignee {
    /// 担当者の代表（名寄せ後）
    Is(String),
    /// `ont:NoRecord`。記録を探したが担当の記録が無いと確かめた
    NoRecord,
    /// 担当の三つ組が確定層に無い（確かめてもいない）
    Unstated,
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
    /// 試作の入口。メモリ内ストアの生成に失敗したら `Error::Store` を返す。
    pub fn try_new() -> Result<Self, Error> {
        // `ont:NoRecord` は記録ではなく、目的語に置く値（設計書 §2.2）。記録としては登録しない。
        Ok(Proto {
            store: Store::new().map_err(st)?,
            seq: AtomicU64::new(0),
        })
    }

    /// 試作と試験の補助。メモリ内ストアの生成は失敗しない（失敗するのは永続化のときだけ）ので、
    /// 失敗したら `panic!` する。失敗を扱いたいときは `try_new` を使う。
    pub fn new() -> Self {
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

    /// 管理グラフの `<s> ont:<p> ?o` の値をすべて読む
    fn get_meta_all(&self, s: &NamedNode, p: &str) -> Result<Vec<Term>, Error> {
        let pn = ont(p)?;
        let m = GraphName::NamedNode(meta()?);
        let sub: NamedOrBlankNode = s.clone().into();
        self.store
            .quads_for_pattern(
                Some((&sub).into()),
                Some((&pn).into()),
                None,
                Some((&m).into()),
            )
            .map(|q| q.map(|q| q.object).map_err(st))
            .collect()
    }

    /// `s` が `class` の型で、状態が `states` のどれかのときだけ true
    fn is_in(&self, s: &NamedNode, class: &str, states: &[&str]) -> Result<bool, Error> {
        let typed = Quad::new(
            s.clone(),
            rdf::TYPE,
            ont(class)?,
            GraphName::NamedNode(meta()?),
        );
        if !self.store.contains(&typed).map_err(st)? {
            return Ok(false);
        }
        for state in states {
            if self.has_meta(s, "status", &ont(state)?)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 提案者（複数あり得る）の誰かが `who` なら true
    fn proposed_by_any(&self, s: &NamedNode, who: &NamedNode) -> Result<bool, Error> {
        Ok(self
            .get_meta_all(s, "proposedBy")?
            .contains(&Term::NamedNode(who.clone())))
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
        if record == format!("{ONT}NoRecord") {
            return Err(Error::NoSource);
        }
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
        let by = iri(by)?;
        let g = iri(&format!(
            "{G}proposal/{}@{}/{}",
            local(src.record),
            local(src.location),
            self.next()
        ))?;
        // 提案ごとに一意の名前。既存のグラフには足さない
        if !self.get_meta_all(&g, "layer")?.is_empty() {
            return Err(Error::Exists);
        }
        // 何かを書く前に、全事実を検証する
        let gn = GraphName::NamedNode(g.clone());
        let quads = facts
            .iter()
            .map(|f| Ok(Quad::new(iri(f.s)?, iri(f.p)?, o_of(&f.o)?, gn.clone())))
            .collect::<Result<Vec<_>, Error>>()?;
        self.put_meta(&g, "layer", ont("Proposal")?)?;
        self.put_meta(&g, "record", rec)?;
        self.put_meta(&g, "location", Literal::new_simple_literal(src.location))?;
        self.put_meta(&g, "proposedBy", by)?;
        for q in &quads {
            self.store.insert(q).map_err(st)?;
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
        // 確定の時刻（Unix 秒）。試作では日時の書式を持たない
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.put_meta(
            &c,
            "at",
            Literal::new_typed_literal(at.to_string(), xsd::INTEGER),
        )?;
        Ok((c, v))
    }

    /// 提案層のグラフを確定層へ移す。承認者は、どのグラフの提案者とも違う主体でなければならない。
    /// 移したら版が 1 つ進む。返り値は新しい版。
    pub fn confirm(&self, graphs: &[NamedNode], approver: &str) -> Result<u64, Error> {
        let appr = iri(approver)?;
        // 同じグラフの重複は 1 つにする
        let mut gs: Vec<&NamedNode> = Vec::new();
        for g in graphs {
            if !gs.contains(&g) {
                gs.push(g);
            }
        }
        if gs.is_empty() {
            return Err(Error::Empty);
        }
        // 何かを書く前に、全部を検査する（途中で失敗して版だけ進むことを防ぐ）
        for g in &gs {
            if !self.has_meta(g, "layer", &ont("Proposal")?)? {
                return Err(Error::NotFound);
            }
            let proposers = self.get_meta_all(g, "proposedBy")?;
            if proposers.is_empty() {
                return Err(Error::NotFound);
            }
            if proposers.contains(&Term::NamedNode(appr.clone())) {
                return Err(Error::SelfApproval);
            }
        }
        let (change, v) = self.new_change(approver)?;
        for g in gs {
            let proposers = self.get_meta_all(g, "proposedBy")?;
            let rec = self.get_meta(g, "record")?;
            let loc = self.get_meta(g, "location")?;
            // 確定のたびに新しいグラフを作る: {G}confirmed/{記録}@{位置}/{Change の版}
            let mut g2 = iri(&format!(
                "{G}confirmed/{}@{}/{v}",
                rec.as_ref().map_or_else(String::new, local_of),
                loc.as_ref().map_or_else(String::new, local_of),
            ))?;
            let mut n = 1;
            while !self.get_meta_all(&g2, "layer")?.is_empty() {
                g2 = iri(&format!("{}-{n}", g2.as_str()))?;
                n += 1;
            }
            // 事実を移す（挿入と削除を 1 つの更新で）
            self.update(&format!(
                "DELETE {{ GRAPH {g} {{ ?s ?p ?o }} }} INSERT {{ GRAPH {g2} {{ ?s ?p ?o }} }} WHERE {{ GRAPH {g} {{ ?s ?p ?o }} }}"
            ))?;
            // グラフの素性を引き継ぐ
            for (k, t) in [("record", rec), ("location", loc)] {
                if let Some(t) = t {
                    self.put_meta(&g2, k, t)?;
                }
            }
            self.put_meta(&g2, "layer", ont("Confirmed")?)?;
            self.put_meta(
                &g2,
                "introducedIn",
                Literal::new_typed_literal(v.to_string(), xsd::INTEGER),
            )?;
            self.put_meta(&g2, "approvedBy", appr.clone())?;
            self.put_meta(&g2, "confirmedFrom", g.clone())?;
            for pr in proposers {
                self.put_meta(&g2, "proposedBy", pr.clone())?;
                self.put_meta(&change, "proposedBy", pr)?;
            }
            // 提案グラフの素性は消さない（どこから来たかを辿れるように）。層だけ「移した」に変える
            self.set_meta(g, "layer", ont("Moved")?)?;
            self.put_meta(&change, "from", g.clone())?;
            self.put_meta(&change, "to", g2)?;
        }
        Ok(v)
    }

    /// 確定層のグラフを取り下げる（消さず、外れた版を記録する）。版が 1 つ進む。
    pub fn retract(&self, graph: &NamedNode, proposer: &str, approver: &str) -> Result<u64, Error> {
        let (proposer, approver) = (iri(proposer)?, iri(approver)?);
        if proposer == approver {
            return Err(Error::SelfApproval);
        }
        if !self.has_meta(graph, "layer", &ont("Confirmed")?)?
            || self.get_meta(graph, "retractedIn")?.is_some()
        {
            return Err(Error::NotFound);
        }
        let (change, v) = self.new_change(approver.as_str())?;
        self.put_meta(&change, "proposedBy", proposer)?;
        self.put_meta(&change, "retracts", graph.clone())?;
        self.put_meta(
            graph,
            "retractedIn",
            Literal::new_typed_literal(v.to_string(), xsd::INTEGER),
        )?;
        Ok(v)
    }

    // ---- 断面 ----

    /// 課題の一覧を、描画のたびに確定層から生成する。保存しない。
    /// `version` を指すと、その版の時点の断面になる（`None` は現在の版）。
    /// 個体は、確定していて取り消されていない接続の代表に寄せる。
    pub fn section_issues(&self, version: Option<u64>) -> Result<Vec<IssueRow>, Error> {
        let n = match version {
            Some(v) => v,
            None => self.version()?,
        };
        let q = format!(
            "SELECT ?i ?t ?a WHERE {{
               GRAPH {m} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v . OPTIONAL {{ ?g <{retr}> ?r }}
                           FILTER(?v <= {n} && (!BOUND(?r) || ?r > {n})) }}
               GRAPH ?g {{ ?i a <{issue}> ; <{title}> ?t . OPTIONAL {{ ?i <{asg}> ?a }} }}
             }}",
            m = meta()?,
            layer = ont("layer")?.as_str(),
            conf = ont("Confirmed")?.as_str(),
            intro = ont("introducedIn")?.as_str(),
            retr = ont("retractedIn")?.as_str(),
            issue = ont("Issue")?.as_str(),
            title = ont("title")?.as_str(),
            asg = ont("assignee")?.as_str(),
        );
        self.rows_from(&q, Some(n))
    }

    /// 断面の SELECT（`?i ?t ?a` の順）を実行し、名寄せの代表に寄せた行にする。
    /// `at` は名寄せ（接続）を見る版。
    pub(crate) fn rows_from(&self, q: &str, at: Option<u64>) -> Result<Vec<IssueRow>, Error> {
        let ids = self.identity_map_at(at)?;
        let canon = |t: &Term| -> Option<String> {
            match t {
                Term::NamedNode(n) => Some(
                    ids.get(n.as_str())
                        .cloned()
                        .unwrap_or_else(|| n.as_str().to_owned()),
                ),
                _ => None,
            }
        };
        let no_record = ont("NoRecord")?.as_str().to_owned();
        let mut rows: Vec<IssueRow> = Vec::new();
        for r in self.select(q)? {
            let (Some(i), Some(Term::Literal(t))) = (&r[0], &r[1]) else {
                continue;
            };
            let Some(issue) = canon(i) else { continue };
            let assignee = match r[2].as_ref() {
                None => Assignee::Unstated,
                Some(Term::NamedNode(a)) if a.as_str() == no_record => Assignee::NoRecord,
                Some(a) => canon(a).map_or(Assignee::Unstated, Assignee::Is),
            };
            rows.push(IssueRow {
                issue,
                title: t.value().to_owned(),
                assignee,
            });
        }
        rows.sort_by(|a, b| a.issue.cmp(&b.issue).then(a.title.cmp(&b.title)));
        rows.dedup();
        Ok(rows)
    }

    /// 版 `version`（`None` は現在）の時点で効いている確定層を、N-Quads に書き出す。
    /// 取り下げ済み・まだ確定していないグラフは含めない。グラフの素性（`g:meta` の記録・位置・
    /// 版の窓・提案者・承認者）も一緒に出す。
    pub fn export_confirmed_nquads(&self, version: Option<u64>) -> Result<Vec<u8>, Error> {
        let n = match version {
            Some(v) => v,
            None => self.version()?,
        };
        let q = format!(
            "SELECT ?g WHERE {{ GRAPH {m} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v . OPTIONAL {{ ?g <{retr}> ?r }}
                           FILTER(?v <= {n} && (!BOUND(?r) || ?r > {n})) }} }}",
            m = meta()?,
            layer = ont("layer")?.as_str(),
            conf = ont("Confirmed")?.as_str(),
            intro = ont("introducedIn")?.as_str(),
            retr = ont("retractedIn")?.as_str(),
        );
        let tmp = Store::new().map_err(st)?;
        for r in self.select(&q)? {
            let Some(Term::NamedNode(g)) = &r[0] else {
                continue;
            };
            let gn = GraphName::NamedNode(g.clone());
            for quad in self
                .store
                .quads_for_pattern(None, None, None, Some((&gn).into()))
            {
                tmp.insert(&quad.map_err(st)?).map_err(st)?;
            }
            let mg = GraphName::NamedNode(meta()?);
            let subj: NamedOrBlankNode = g.clone().into();
            for quad in
                self.store
                    .quads_for_pattern(Some((&subj).into()), None, None, Some((&mg).into()))
            {
                tmp.insert(&quad.map_err(st)?).map_err(st)?;
            }
        }
        let mut out = Vec::new();
        tmp.dump_to_writer(RdfFormat::NQuads, &mut out)
            .map_err(st)?;
        Ok(out)
    }

    /// 提案グラフから確定した先のグラフ（`confirm` が作った、版つきの名前）を返す。
    pub fn confirmed_graphs(&self, proposal: &NamedNode) -> Result<Vec<NamedNode>, Error> {
        let q = format!(
            "SELECT ?g WHERE {{ GRAPH {} {{ ?g <{}> {proposal} }} }}",
            meta()?,
            ont("confirmedFrom")?.as_str()
        );
        Ok(self
            .select(&q)?
            .into_iter()
            .filter_map(|r| match r.first() {
                Some(Some(Term::NamedNode(n))) => Some(n.clone()),
                _ => None,
            })
            .collect())
    }

    /// 速さの測定用。確定層に、およそ `individuals × 4` 件の事実を一括で入れる（版 1）。
    /// 個体の 1% は課題（担当者つき）。1,000 個体ごとに 1 グラフ。
    pub fn load_bulk_confirmed(&self, individuals: usize) -> Result<(), Error> {
        self.load_bulk_confirmed_with(individuals, 1000)
    }

    /// `load_bulk_confirmed` の、1 グラフあたりの個体数を変えられる版。
    /// 「記録＋位置」をグラフ名にする写し方では、位置ごとにグラフができる。
    /// 位置あたりの個体が少ないほどグラフは増える（#38 の M-A の誤りの候補の測定用）。
    pub fn load_bulk_confirmed_with(
        &self,
        individuals: usize,
        per_graph: usize,
    ) -> Result<(), Error> {
        let (v, ty, name, note) = (
            Literal::new_typed_literal("1", xsd::INTEGER),
            ont("Issue")?,
            ont("title")?,
            ont("note")?,
        );
        let (person, asg, rel) = (ont("Person")?, ont("assignee")?, ont("related")?);
        let mut quads: Vec<Quad> = Vec::with_capacity(individuals * 4 + 1000);
        let m = meta()?;
        self.put_meta_type(&iri(&format!("{G}change/1"))?, "Change")?;
        self.put_meta(&iri(&format!("{G}change/1"))?, "version", v.clone())?;
        let mut cur: Option<(usize, NamedNode)> = None;
        for i in 0..individuals {
            let gi = i / per_graph;
            if cur.as_ref().map(|c| c.0) != Some(gi) {
                let g = iri(&format!("{G}confirmed/bulk{gi}"))?;
                for (p, o) in [
                    ("layer", Term::from(ont("Confirmed")?)),
                    ("introducedIn", v.clone().into()),
                ] {
                    quads.push(Quad::new(
                        g.clone(),
                        ont(p)?,
                        o,
                        GraphName::NamedNode(m.clone()),
                    ));
                }
                cur = Some((gi, g));
            }
            let Some((_, g)) = &cur else { continue };
            let gn = GraphName::NamedNode(g.clone());
            let s = iri(&format!("https://ontologic.example/ex#n{i}"))?;
            let is_issue = i % 100 == 0;
            let class = if is_issue { ty.clone() } else { person.clone() };
            quads.push(Quad::new(s.clone(), rdf::TYPE, class, gn.clone()));
            quads.push(Quad::new(
                s.clone(),
                name.clone(),
                Literal::new_simple_literal(format!("項目 {i}")),
                gn.clone(),
            ));
            quads.push(Quad::new(
                s.clone(),
                note.clone(),
                Literal::new_simple_literal(format!("メモ {i}")),
                gn.clone(),
            ));
            let other = iri(&format!(
                "https://ontologic.example/ex#n{}",
                (i + 1) % individuals
            ))?;
            let p = if is_issue { asg.clone() } else { rel.clone() };
            quads.push(Quad::new(s, p, other, gn));
        }
        let mut loader = self.store.bulk_loader();
        loader.load_quads(quads).map_err(st)?;
        loader.commit().map_err(st)
    }

    /// 写し方の直しの測定用（M-A'）。グラフは「層×記録」の粒度（`per_record` 個体ごとに 1 つ）にとどめ、
    /// 位置は個体ごとに `g:meta` の `<個体> ont:at <位置>` と `<位置> ont:location "…"` で持つ。
    /// 位置は `per_position` 個体ごとに 1 つ。グラフ数は位置の細かさに依存しない。
    pub fn load_bulk_confirmed_positioned(
        &self,
        individuals: usize,
        per_record: usize,
        per_position: usize,
    ) -> Result<(), Error> {
        self.load_bulk_confirmed_with(individuals, per_record)?;
        let m = GraphName::NamedNode(meta()?);
        let (at, loc) = (ont("at")?, ont("location")?);
        let mut quads: Vec<Quad> = Vec::with_capacity(individuals + individuals / per_position + 1);
        for i in 0..individuals {
            let pos = iri(&format!("{G}pos/{}", i / per_position))?;
            if i % per_position == 0 {
                quads.push(Quad::new(
                    pos.clone(),
                    loc.clone(),
                    Literal::new_simple_literal(format!("L{}", i / per_position)),
                    m.clone(),
                ));
            }
            quads.push(Quad::new(
                iri(&format!("https://ontologic.example/ex#n{i}"))?,
                at.clone(),
                pos,
                m.clone(),
            ));
        }
        let mut loader = self.store.bulk_loader();
        loader.load_quads(quads).map_err(st)?;
        loader.commit().map_err(st)
    }

    /// 断面に出典の位置を添えた版（課題ごとに位置を 1 つ引く）。
    pub fn section_issues_with_position(&self) -> Result<usize, Error> {
        let n = self.version()?;
        let q = format!(
            "SELECT ?i ?t ?l WHERE {{
               GRAPH {m} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v . FILTER(?v <= {n}) }}
               GRAPH ?g {{ ?i a <{issue}> ; <{title}> ?t }}
               GRAPH {m} {{ ?i <{at}> ?p . ?p <{loc}> ?l }}
             }}",
            m = meta()?,
            layer = ont("layer")?.as_str(),
            conf = ont("Confirmed")?.as_str(),
            intro = ont("introducedIn")?.as_str(),
            issue = ont("Issue")?.as_str(),
            title = ont("title")?.as_str(),
            at = ont("at")?.as_str(),
            loc = ont("location")?.as_str(),
        );
        Ok(self.select(&q)?.len())
    }

    /// 速さの測定用。確定済みの接続を `links` 本、一括で入れる。
    /// 接続は個体 `n{k*step+1}` と `n{k*step+2}` の組（`step` = 個体数 / `links` 以下）。
    pub fn load_bulk_links(&self, individuals: usize, links: usize) -> Result<(), Error> {
        let m = meta()?;
        let (cls, a, b, status, conf) = (
            ont("IdentityLink")?,
            ont("a")?,
            ont("b")?,
            ont("status")?,
            ont("Confirmed")?,
        );
        let step = (individuals / links.max(1)).max(3);
        let mut quads = Vec::with_capacity(links * 5);
        for k in 0..links {
            let l = iri(&format!("{G}link/bulk{k}"))?;
            let n = |d: usize| {
                iri(&format!(
                    "https://ontologic.example/ex#n{}",
                    (k * step + d) % individuals
                ))
            };
            let gn = GraphName::NamedNode(m.clone());
            quads.push(Quad::new(l.clone(), rdf::TYPE, cls.clone(), gn.clone()));
            quads.push(Quad::new(l.clone(), a.clone(), n(1)?, gn.clone()));
            quads.push(Quad::new(l.clone(), b.clone(), n(2)?, gn.clone()));
            quads.push(Quad::new(
                l.clone(),
                status.clone(),
                conf.clone(),
                gn.clone(),
            ));
            quads.push(Quad::new(
                l,
                ont("introducedIn")?,
                Literal::new_typed_literal("1", xsd::INTEGER),
                gn,
            ));
        }
        let mut loader = self.store.bulk_loader();
        loader.load_quads(quads).map_err(st)?;
        loader.commit().map_err(st)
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
        if a == b {
            return Err(Error::SelfLink);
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

    /// 接続を確定する。接続で、`Proposed` のものだけが対象（それ以外は `NotFound`）。
    /// 提案者と同じ主体は承認できない。その接続自身を対象にした未解決の衝突、または接続がつなぐ個体を
    /// 対象にした未解決の「同一性」の衝突があれば確定しない（個体の属性の衝突では止まらない）。
    /// 確定は設計書 §2.4 の Change を通り、版が 1 つ進む。返り値は新しい版。
    pub fn link_confirm(&self, link: &NamedNode, approver: &str) -> Result<u64, Error> {
        let appr = iri(approver)?;
        if !self.is_in(link, "IdentityLink", &["Proposed"])? {
            return Err(Error::NotFound);
        }
        if self.proposed_by_any(link, &appr)? {
            return Err(Error::SelfApproval);
        }
        // 止めるのは、(1) その接続自身を対象にした衝突（種別を問わない）と、
        // (2) 接続がつなぐ個体を対象にした衝突のうち、同一性の種別のもの（設計書 §2.6）。
        if self.has_open_conflict(link, None)? {
            return Err(Error::OpenConflict);
        }
        for end in ["a", "b"] {
            for t in self.get_meta_all(link, end)? {
                if let Term::NamedNode(n) = t
                    && self.has_open_conflict(&n, Some(IDENTITY_KIND))?
                {
                    return Err(Error::OpenConflict);
                }
            }
        }
        let (change, v) = self.new_change(approver)?;
        for pr in self.get_meta_all(link, "proposedBy")? {
            self.put_meta(&change, "proposedBy", pr)?;
        }
        self.put_meta(&change, "confirms", link.clone())?;
        self.set_meta(link, "status", ont("Confirmed")?)?;
        self.put_meta(link, "decidedBy", appr)?;
        self.put_meta(
            link,
            "introducedIn",
            Literal::new_typed_literal(v.to_string(), xsd::INTEGER),
        )?;
        Ok(v)
    }

    /// 接続を取り消す。`Proposed` か `Confirmed` の接続だけが対象。消さず、状態を `Revoked` にして、
    /// 取り消しの根拠と主体を足す。確定していた接続の取り消しは Change を通り、版が 1 つ進んで
    /// `retractedIn` に残る（過去の版の断面は変わらない）。`by` が承認者になる。
    /// 返り値は取り消し後の版（提案中の接続の取り消しは版を進めない）。
    pub fn link_revoke(&self, link: &NamedNode, by: &str, basis: &str) -> Result<u64, Error> {
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
        let by = self.actor(by)?;
        if !self.is_in(link, "IdentityLink", &["Proposed", "Confirmed"])? {
            return Err(Error::NotFound);
        }
        let was_confirmed = self.is_in(link, "IdentityLink", &["Confirmed"])?;
        let v = if was_confirmed {
            let (change, v) = self.new_change(by.as_str())?;
            self.put_meta(&change, "retracts", link.clone())?;
            self.put_meta(
                link,
                "retractedIn",
                Literal::new_typed_literal(v.to_string(), xsd::INTEGER),
            )?;
            v
        } else {
            self.version()?
        };
        self.set_meta(link, "status", ont("Revoked")?)?;
        self.put_meta(link, "revokedBy", by)?;
        self.put_meta(link, "revokeBasis", Literal::new_simple_literal(basis))?;
        Ok(v)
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
        if basis.is_empty() {
            return Err(Error::NoSource);
        }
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
        let by = self.actor(by)?;
        if !self.is_in(c, "Conflict", &["Open"])? {
            return Err(Error::NotFound);
        }
        self.set_meta(c, "status", ont("Resolved")?)?;
        self.put_meta(c, "resolvedBy", by)?;
        self.put_meta(c, "resolutionBasis", Literal::new_simple_literal(basis))
    }

    /// `target` を対象にした `Open` の衝突があるか。`kind` を渡すと、その種別のものだけを数える。
    fn has_open_conflict(&self, target: &NamedNode, kind: Option<&str>) -> Result<bool, Error> {
        let kind_pat = match kind {
            Some(k) => format!(
                " ; <{}> \"{}\"",
                ont("kind")?.as_str(),
                k.replace('\\', "\\\\").replace('"', "\\\"")
            ),
            None => String::new(),
        };
        let q = format!(
            "SELECT ?c WHERE {{ GRAPH {} {{ ?c <{}> {target} ; <{}> <{}>{kind_pat} }} }}",
            meta()?,
            ont("target")?.as_str(),
            ont("status")?.as_str(),
            ont("Open")?.as_str()
        );
        Ok(!self.select(&q)?.is_empty())
    }

    /// 現在の版で効いている接続から、個体の代表（辞書順で最小）を引く表を作る。
    pub fn identity_map(&self) -> Result<HashMap<String, String>, Error> {
        self.identity_map_at(None)
    }

    /// 版 `version`（`None` は現在）の時点で効いている接続（`introducedIn ≤ N < retractedIn`）だけから、
    /// 個体の代表（辞書順で最小）を引く表を作る。
    pub fn identity_map_at(&self, version: Option<u64>) -> Result<HashMap<String, String>, Error> {
        let n = match version {
            Some(v) => v,
            None => self.version()?,
        };
        let q = format!(
            "SELECT ?a ?b WHERE {{ GRAPH {m} {{ ?l a <{cls}> ; <{a}> ?a ; <{b}> ?b ; <{intro}> ?v .
                 OPTIONAL {{ ?l <{retr}> ?r }}
                 FILTER(?v <= {n} && (!BOUND(?r) || ?r > {n})) }} }}",
            m = meta()?,
            cls = ont("IdentityLink")?.as_str(),
            a = ont("a")?.as_str(),
            b = ont("b")?.as_str(),
            intro = ont("introducedIn")?.as_str(),
            retr = ont("retractedIn")?.as_str(),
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

/// メタに入っている IRI 項から `local()` を取る
fn local_of(t: &Term) -> String {
    match t {
        Term::NamedNode(n) => local(n.as_str()),
        Term::Literal(l) => local(l.value()),
        _ => String::new(),
    }
}

fn o_of(o: &Obj) -> Result<Term, Error> {
    Ok(match o {
        Obj::Iri(i) => iri(i)?.into(),
        Obj::Lit(l) => Literal::new_simple_literal(*l).into(),
    })
}
