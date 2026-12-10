//! 出典の写し方 3 案の比較（#3 の (a)）。同じデータ・同じ件数を、案ごとの形で入れて測る。
//!
//! - `A`（#38 の M-A）: グラフ＝層×記録×位置（確定の版は `g:meta` の `introducedIn`）。位置は `g:meta` のグラフの素性
//! - `Meta`: グラフ＝層×記録（1,000 個体ごと）。位置は個体ごとに `g:meta`（個体単位の近似。事実ごとの位置は持てない）
//! - `Star`: グラフ＝層×記録。位置は事実ごとの RDF 1.2 の reifier（`?r rdf:reifies <<( s p o )>> ; ont:at ?pos`）。版はグラフ単位
//! - `StarVer`: `Star` に、事実ごとの版（reifier の `ont:introducedIn`）を足した形。グラフ単位の版は持たない
//!
//! 個体は 4 事実（型・名前・メモ・関係または担当）。個体の 1% が課題。位置は `pos_facts` 事実ごとに 1 つ。

use super::*;
use oxigraph::model::{BlankNode, Triple};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mapping {
    A,
    Meta,
    Star,
    StarVer,
}

impl Mapping {
    pub fn name(self) -> &'static str {
        match self {
            Mapping::A => "案1 M-A",
            Mapping::Meta => "案2 g:meta",
            Mapping::Star => "案3 reifier(位置)",
            Mapping::StarVer => "案3 reifier(位置+版)",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub individuals: usize,
    /// 1 つの位置に属する事実の数（40 = 10 個体、4 = 1 個体、1 = 事実ごと）
    pub pos_facts: usize,
    /// 1 つの記録に属する個体の数
    pub per_record: usize,
}

impl Shape {
    /// 版 2 に入る個体の下限（記録の境に揃える）。それ未満は版 1
    fn v2_from(&self) -> usize {
        (self.individuals * 9 / 10 / self.per_record) * self.per_record
    }
    fn ver(&self, i: usize) -> u64 {
        if i >= self.v2_from() { 2 } else { 1 }
    }
}

fn ex(i: usize) -> Result<NamedNode, Error> {
    iri(&format!("https://ontologic.example/ex#n{i}"))
}

fn ver_lit(v: u64) -> Term {
    Literal::new_typed_literal(v.to_string(), xsd::INTEGER).into()
}

/// 共通の `g:meta`（版 1・2 の Change と、断面の版の読み取りに要るもの）
fn change_quads(out: &mut Vec<Quad>) -> Result<(), Error> {
    let m = GraphName::NamedNode(meta()?);
    for v in [1u64, 2] {
        let c = iri(&format!("{G}change/{v}"))?;
        out.push(Quad::new(c.clone(), rdf::TYPE, ont("Change")?, m.clone()));
        out.push(Quad::new(c, ont("version")?, ver_lit(v), m.clone()));
    }
    Ok(())
}

/// 事実 `4*i + k`（k: 0 型・1 名前・2 メモ・3 関係／担当）
fn fact(i: usize, k: usize, n: usize) -> Result<(NamedNode, NamedNode, Term), Error> {
    let s = ex(i)?;
    let is_issue = i.is_multiple_of(100);
    Ok(match k {
        0 => (
            s,
            rdf::TYPE.into_owned(),
            ont(if is_issue { "Issue" } else { "Person" })?.into(),
        ),
        1 => (
            s,
            ont("title")?,
            Literal::new_simple_literal(format!("項目 {i}")).into(),
        ),
        2 => (
            s,
            ont("note")?,
            Literal::new_simple_literal(format!("メモ {i}")).into(),
        ),
        _ => (
            s,
            ont(if is_issue { "assignee" } else { "related" })?,
            ex((i + 1) % n)?.into(),
        ),
    })
}

/// 案ごとの形で一括投入する（1 トランザクション）。
pub fn load(p: &Proto, m: Mapping, sh: &Shape) -> Result<(), Error> {
    let n = sh.individuals;
    let gm = GraphName::NamedNode(meta()?);
    let mut q: Vec<Quad> = Vec::with_capacity(n * 8);
    change_quads(&mut q)?;
    let (layer, conf, intro, rec_p, loc_p, at_p) = (
        ont("layer")?,
        ont("Confirmed")?,
        ont("introducedIn")?,
        ont("record")?,
        ont("location")?,
        ont("at")?,
    );
    let mut cur_g: Option<(usize, NamedNode)> = None;
    let mut last_pos: Option<usize> = None;
    for i in 0..n {
        let r = i / sh.per_record;
        let v = sh.ver(i);
        for k in 0..4 {
            let f = 4 * i + k;
            let pos = f / sh.pos_facts;
            let (s, pr, o) = fact(i, k, n)?;
            // グラフの切り替え
            let key = match m {
                Mapping::A => pos,
                _ => r,
            };
            if cur_g.as_ref().map(|c| c.0) != Some(key) {
                let g = match m {
                    Mapping::A => iri(&format!("{G}confirmed/r{r}@p{pos}"))?,
                    _ => iri(&format!("{G}confirmed/r{r}"))?,
                };
                let rec = iri(&format!("https://ontologic.example/ex#rec{r}"))?;
                q.push(Quad::new(
                    g.clone(),
                    layer.clone(),
                    conf.clone(),
                    gm.clone(),
                ));
                q.push(Quad::new(g.clone(), rec_p.clone(), rec, gm.clone()));
                if m != Mapping::StarVer {
                    q.push(Quad::new(g.clone(), intro.clone(), ver_lit(v), gm.clone()));
                }
                if m == Mapping::A {
                    q.push(Quad::new(
                        g.clone(),
                        loc_p.clone(),
                        Literal::new_simple_literal(format!("L{pos}")),
                        gm.clone(),
                    ));
                }
                cur_g = Some((key, g));
            }
            let Some((_, g)) = &cur_g else { continue };
            let gn = GraphName::NamedNode(g.clone());
            q.push(Quad::new(s.clone(), pr.clone(), o.clone(), gn.clone()));
            // 位置
            match m {
                Mapping::A => {}
                Mapping::Meta => {
                    if k == 0 {
                        // 個体ごとに 1 つ（個体の最初の事実の位置）
                        let pn = iri(&format!("{G}pos/{pos}"))?;
                        if last_pos != Some(pos) {
                            q.push(Quad::new(
                                pn.clone(),
                                loc_p.clone(),
                                Literal::new_simple_literal(format!("L{pos}")),
                                gm.clone(),
                            ));
                            last_pos = Some(pos);
                        }
                        q.push(Quad::new(s.clone(), at_p.clone(), pn, gm.clone()));
                    }
                }
                Mapping::Star | Mapping::StarVer => {
                    let pn = iri(&format!("{G}pos/{pos}"))?;
                    if last_pos != Some(pos) {
                        q.push(Quad::new(
                            pn.clone(),
                            loc_p.clone(),
                            Literal::new_simple_literal(format!("L{pos}")),
                            gm.clone(),
                        ));
                        last_pos = Some(pos);
                    }
                    let rf = BlankNode::new_from_unique_id(f as u128);
                    q.push(Quad::new(
                        rf.clone(),
                        rdf::REIFIES,
                        Term::Triple(Box::new(Triple::new(s, pr, o))),
                        gn.clone(),
                    ));
                    q.push(Quad::new(rf.clone(), at_p.clone(), pn, gn.clone()));
                    if m == Mapping::StarVer {
                        q.push(Quad::new(rf, intro.clone(), ver_lit(v), gn));
                    }
                }
            }
        }
    }
    let mut loader = p.store.bulk_loader();
    loader.load_quads(q).map_err(st)?;
    loader.commit().map_err(st)
}

fn prefix_vars() -> Result<(String, String, String, String, String, String), Error> {
    Ok((
        meta()?.to_string(),
        ont("layer")?.as_str().to_owned(),
        ont("Confirmed")?.as_str().to_owned(),
        ont("introducedIn")?.as_str().to_owned(),
        ont("Issue")?.as_str().to_owned(),
        ont("title")?.as_str().to_owned(),
    ))
}

/// 断面（課題の一覧、名寄せ解決込み）。`version` は版指定。
pub fn section(p: &Proto, m: Mapping, version: u64) -> Result<Vec<IssueRow>, Error> {
    let (mg, layer, conf, intro, issue, title) = prefix_vars()?;
    let asg = ont("assignee")?;
    let q = if m == Mapping::StarVer {
        let (reifies, ty) = (rdf::REIFIES.as_str(), rdf::TYPE.as_str());
        format!(
            "SELECT ?i ?t ?a WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> }}
               GRAPH ?g {{ ?i <{ty}> <{issue}> ; <{title}> ?t .
                  ?r1 <{reifies}> <<( ?i <{ty}> <{issue}> )>> ; <{intro}> ?v1 .
                  ?r2 <{reifies}> <<( ?i <{title}> ?t )>> ; <{intro}> ?v2 .
                  FILTER(?v1 <= {version} && ?v2 <= {version})
                  OPTIONAL {{ ?i <{asg}> ?a . ?r3 <{reifies}> <<( ?i <{asg}> ?a )>> ; <{intro}> ?v3 . FILTER(?v3 <= {version}) }} }}
             }}",
            asg = asg.as_str()
        )
    } else if m == Mapping::A {
        // 案1 は位置ごとにグラフが分かれる。型・題・担当は別のグラフに入りうるので、個体で結合する
        format!(
            "SELECT ?i ?t ?a WHERE {{
               GRAPH {mg} {{ ?g1 <{layer}> <{conf}> ; <{intro}> ?v1 . FILTER(?v1 <= {version}) }}
               GRAPH ?g1 {{ ?i a <{issue}> }}
               GRAPH {mg} {{ ?g2 <{layer}> <{conf}> ; <{intro}> ?v2 . FILTER(?v2 <= {version}) }}
               GRAPH ?g2 {{ ?i <{title}> ?t }}
               OPTIONAL {{
                 GRAPH {mg} {{ ?g3 <{layer}> <{conf}> ; <{intro}> ?v3 . FILTER(?v3 <= {version}) }}
                 GRAPH ?g3 {{ ?i <{asg}> ?a }} }}
             }}",
            asg = asg.as_str()
        )
    } else {
        format!(
            "SELECT ?i ?t ?a WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v . FILTER(?v <= {version}) }}
               GRAPH ?g {{ ?i a <{issue}> ; <{title}> ?t . OPTIONAL {{ ?i <{asg}> ?a }} }}
             }}",
            asg = asg.as_str()
        )
    };
    p.rows_from(&q, Some(version))
}

/// 断面に、課題ごとの出典の位置（名前の事実の位置）を添えた行数。
pub fn section_with_position(p: &Proto, m: Mapping, version: u64) -> Result<usize, Error> {
    let (mg, layer, conf, intro, issue, title) = prefix_vars()?;
    let (at, loc) = (ont("at")?, ont("location")?);
    let (reifies, ty) = (rdf::REIFIES.as_str(), rdf::TYPE.as_str());
    let q = match m {
        Mapping::A => format!(
            "SELECT ?i ?t ?l WHERE {{
               GRAPH {mg} {{ ?g1 <{layer}> <{conf}> ; <{intro}> ?v1 . FILTER(?v1 <= {version}) }}
               GRAPH ?g1 {{ ?i <{ty}> <{issue}> }}
               GRAPH {mg} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v ; <{loc}> ?l . FILTER(?v <= {version}) }}
               GRAPH ?g {{ ?i <{title}> ?t }}
             }}",
            loc = loc.as_str()
        ),
        Mapping::Meta => format!(
            "SELECT ?i ?t ?l WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v . FILTER(?v <= {version}) }}
               GRAPH ?g {{ ?i <{ty}> <{issue}> ; <{title}> ?t }}
               GRAPH {mg} {{ ?i <{at}> ?p . ?p <{loc}> ?l }}
             }}",
            at = at.as_str(),
            loc = loc.as_str()
        ),
        Mapping::Star => format!(
            "SELECT ?i ?t ?l WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v . FILTER(?v <= {version}) }}
               GRAPH ?g {{ ?i <{ty}> <{issue}> ; <{title}> ?t .
                           ?r <{reifies}> <<( ?i <{title}> ?t )>> ; <{at}> ?p }}
               GRAPH {mg} {{ ?p <{loc}> ?l }}
             }}",
            at = at.as_str(),
            loc = loc.as_str()
        ),
        Mapping::StarVer => format!(
            "SELECT ?i ?t ?l WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> }}
               GRAPH ?g {{ ?i <{ty}> <{issue}> ; <{title}> ?t .
                           ?r <{reifies}> <<( ?i <{title}> ?t )>> ; <{at}> ?p ; <{intro}> ?v . FILTER(?v <= {version}) }}
               GRAPH {mg} {{ ?p <{loc}> ?l }}
             }}",
            at = at.as_str(),
            loc = loc.as_str()
        ),
    };
    Ok(p.select(&q)?.len())
}

// ---------------------------------------------------------------------------
// 少数の事実での判定（事実ごとの位置・版、1 事実の取り消し）。速さではなく表せるかを見る。
// ---------------------------------------------------------------------------

/// 判定用の事実（目的語は文字列のリテラル）
#[derive(Debug, PartialEq, Eq, Clone, PartialOrd, Ord)]
pub struct Row {
    pub s: String,
    pub p: String,
    pub o: String,
    /// 位置。持てない・曖昧な案では複数行に分かれる（同じ事実が別の位置で重複して出る）
    pub pos: Option<String>,
}

fn nn(s: &str) -> Result<NamedNode, Error> {
    iri(&format!("{G}x/{s}"))
}

fn qd(s: NamedNode, p: NamedNode, o: impl Into<Term>, g: &NamedNode) -> Quad {
    Quad::new(s, p, o, GraphName::NamedNode(g.clone()))
}

fn gm() -> Result<GraphName, Error> {
    Ok(GraphName::NamedNode(meta()?))
}

/// 確定層に事実 1 つ（`s p "o"`）を、記録 `rec`・位置 `pos`・版 `ver` で入れる。
pub fn cap_add(
    pr: &Proto,
    m: Mapping,
    (s, p, o): (&str, &str, &str),
    rec: &str,
    pos: &str,
    ver: u64,
) -> Result<(), Error> {
    let (layer, conf, intro, recp, locp, at) = (
        ont("layer")?,
        ont("Confirmed")?,
        ont("introducedIn")?,
        ont("record")?,
        ont("location")?,
        ont("at")?,
    );
    let mg = gm()?;
    let (sn, pn, on) = (nn(s)?, nn(p)?, Literal::new_simple_literal(o));
    let posn = iri(&format!("{G}pos/{pos}"))?;
    let ins = |q: Quad| pr.store.insert(&q).map(|_| ()).map_err(st);
    match m {
        Mapping::A => {
            let g = iri(&format!("{G}confirmed/{rec}@{pos}#v{ver}"))?;
            ins(Quad::new(g.clone(), layer, conf, mg.clone()))?;
            ins(Quad::new(g.clone(), intro, ver_lit(ver), mg.clone()))?;
            ins(Quad::new(g.clone(), recp, nn(rec)?, mg.clone()))?;
            ins(Quad::new(
                g.clone(),
                locp,
                Literal::new_simple_literal(pos),
                mg,
            ))?;
            ins(qd(sn, pn, on, &g))
        }
        Mapping::Meta => {
            let g = iri(&format!("{G}confirmed/{rec}#v{ver}"))?;
            ins(Quad::new(g.clone(), layer, conf, mg.clone()))?;
            ins(Quad::new(g.clone(), intro, ver_lit(ver), mg.clone()))?;
            ins(Quad::new(g.clone(), recp, nn(rec)?, mg.clone()))?;
            ins(Quad::new(
                posn.clone(),
                locp,
                Literal::new_simple_literal(pos),
                mg.clone(),
            ))?;
            ins(Quad::new(sn.clone(), at, posn, mg))?;
            ins(qd(sn, pn, on, &g))
        }
        Mapping::Star => {
            // 3a: 版はグラフ単位（一括投入と同じ形）。reifier は位置だけ持つ
            let g = iri(&format!("{G}confirmed/{rec}#v{ver}"))?;
            ins(Quad::new(g.clone(), layer, conf, mg.clone()))?;
            ins(Quad::new(g.clone(), intro, ver_lit(ver), mg.clone()))?;
            ins(Quad::new(g.clone(), recp, nn(rec)?, mg.clone()))?;
            ins(Quad::new(
                posn.clone(),
                locp,
                Literal::new_simple_literal(pos),
                mg,
            ))?;
            let rf = iri(&format!("{G}fact/{s}-{p}-{o}"))?;
            ins(qd(sn.clone(), pn.clone(), on.clone(), &g))?;
            ins(qd(
                rf.clone(),
                rdf::REIFIES.into_owned(),
                Term::Triple(Box::new(Triple::new(sn, pn, on))),
                &g,
            ))?;
            ins(qd(rf, at, posn, &g))
        }
        Mapping::StarVer => {
            // 3b: 版は reifier ごと
            let g = iri(&format!("{G}confirmed/{rec}"))?;
            ins(Quad::new(g.clone(), layer, conf, mg.clone()))?;
            ins(Quad::new(
                posn.clone(),
                locp,
                Literal::new_simple_literal(pos),
                mg,
            ))?;
            let rf = iri(&format!("{G}fact/{s}-{p}-{o}"))?;
            ins(qd(sn.clone(), pn.clone(), on.clone(), &g))?;
            ins(qd(
                rf.clone(),
                rdf::REIFIES.into_owned(),
                Term::Triple(Box::new(Triple::new(sn, pn, on))),
                &g,
            ))?;
            ins(qd(rf.clone(), at, posn, &g))?;
            ins(qd(rf, intro, ver_lit(ver), &g))
        }
    }
}

/// 版 `n` で見える事実を、位置つきで返す。`Meta` は個体単位の位置（`at`）を引く。
pub fn cap_facts_at(pr: &Proto, m: Mapping, n: u64) -> Result<Vec<Row>, Error> {
    let (mg, layer, conf, intro, _, _) = prefix_vars()?;
    let (retr, at, loc) = (
        ont("retractedIn")?.as_str().to_owned(),
        ont("at")?,
        ont("location")?,
    );
    let (at, loc) = (at.as_str(), loc.as_str());
    let reifies = rdf::REIFIES.as_str();
    let win = format!("FILTER(?v <= {n} && (!BOUND(?r) || ?r > {n}))");
    let q = match m {
        Mapping::A => format!(
            "SELECT ?s ?p ?o ?l WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v ; <{loc}> ?l . OPTIONAL {{ ?g <{retr}> ?r }} {win} }}
               GRAPH ?g {{ ?s ?p ?o }} }}"
        ),
        Mapping::Meta => format!(
            "SELECT ?s ?p ?o ?l WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v . OPTIONAL {{ ?g <{retr}> ?r }} {win} }}
               GRAPH ?g {{ ?s ?p ?o }}
               OPTIONAL {{ GRAPH {mg} {{ ?s <{at}> ?pp . ?pp <{loc}> ?l }} }} }}"
        ),
        Mapping::Star => format!(
            "SELECT ?s ?p ?o ?l WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> ; <{intro}> ?v . OPTIONAL {{ ?g <{retr}> ?r }} {win} }}
               GRAPH ?g {{ ?rf <{reifies}> <<( ?s ?p ?o )>> ; <{at}> ?pp }}
               GRAPH {mg} {{ ?pp <{loc}> ?l }} }}"
        ),
        Mapping::StarVer => format!(
            "SELECT ?s ?p ?o ?l WHERE {{
               GRAPH {mg} {{ ?g <{layer}> <{conf}> }}
               GRAPH ?g {{ ?rf <{reifies}> <<( ?s ?p ?o )>> ; <{at}> ?pp ; <{intro}> ?v . OPTIONAL {{ ?rf <{retr}> ?r }} {win} }}
               GRAPH {mg} {{ ?pp <{loc}> ?l }} }}"
        ),
    };
    let strip = |t: &Option<Term>| -> String {
        match t {
            Some(Term::NamedNode(x)) => x.as_str().rsplit('/').next().unwrap_or("").to_owned(),
            Some(Term::Literal(l)) => l.value().to_owned(),
            _ => String::new(),
        }
    };
    let mut rows: Vec<Row> = pr
        .select(&q)?
        .iter()
        .map(|r| Row {
            s: strip(&r[0]),
            p: strip(&r[1]),
            o: strip(&r[2]),
            pos: r[3].as_ref().map(|_| strip(&r[3])),
        })
        .collect();
    rows.sort();
    Ok(rows)
}

/// 1 事実を版 `ver` で取り消す（消さない）。書いた・消した三つ組（クアッド）の数を返す。
pub fn cap_retract(
    pr: &Proto,
    m: Mapping,
    (s, p, o): (&str, &str, &str),
    ver: u64,
) -> Result<usize, Error> {
    let (layer, conf, intro, recp, locp, retr) = (
        ont("layer")?,
        ont("Confirmed")?,
        ont("introducedIn")?,
        ont("record")?,
        ont("location")?,
        ont("retractedIn")?,
    );
    let mg = gm()?;
    let (sn, pn, on) = (nn(s)?, nn(p)?, Literal::new_simple_literal(o));
    if m == Mapping::StarVer {
        let rf = iri(&format!("{G}fact/{s}-{p}-{o}"))?;
        let g = iri(&format!("{G}confirmed/{}", {
            // 記録名は、事実を含むグラフから引く
            let qs: Vec<_> = pr
                .store
                .quads_for_pattern(
                    Some((&NamedOrBlankNode::from(sn.clone())).into()),
                    None,
                    None,
                    None,
                )
                .collect::<Result<_, _>>()
                .map_err(st)?;
            let g = qs
                .iter()
                .find_map(|q| match &q.graph_name {
                    GraphName::NamedNode(g) if g.as_str().contains("/confirmed/") => {
                        Some(g.clone())
                    }
                    _ => None,
                })
                .ok_or(Error::NotFound)?;
            g.as_str().rsplit('/').next().unwrap_or("").to_owned()
        }))?;
        pr.store
            .insert(&qd(rf, retr, ver_lit(ver), &g))
            .map_err(st)?;
        return Ok(1);
    }
    // A・Meta・3a: 事実を含む確定層のグラフを探す
    let target = Quad::new(sn.clone(), pn.clone(), on.clone(), GraphName::DefaultGraph);
    let mut found: Option<NamedNode> = None;
    for g in pr.store.named_graphs() {
        let Ok(NamedOrBlankNode::NamedNode(g)) = g else {
            continue;
        };
        if !g.as_str().contains("/confirmed/") {
            continue;
        }
        let gn = GraphName::NamedNode(g.clone());
        let q = Quad::new(
            target.subject.clone(),
            target.predicate.clone(),
            target.object.clone(),
            gn,
        );
        if pr.store.contains(&q).map_err(st)? {
            found = Some(g);
            break;
        }
    }
    let g = found.ok_or(Error::NotFound)?;
    let gn = GraphName::NamedNode(g.clone());
    let others: Vec<Quad> = pr
        .store
        .quads_for_pattern(None, None, None, Some((&gn).into()))
        .collect::<Result<_, _>>()
        .map_err(st)?;
    // 3a: 取り消す事実の reifier（位置の注釈）も、新しいグラフには写さない
    let rf_subject = NamedOrBlankNode::from(iri(&format!("{G}fact/{s}-{p}-{o}"))?);
    let others: Vec<Quad> = others
        .into_iter()
        .filter(|q| {
            !(q.subject == sn.clone().into()
                && q.predicate == pn
                && q.object == Term::from(on.clone()))
                && q.subject != rf_subject
        })
        .collect();
    let mut touched = 1;
    pr.store
        .insert(&Quad::new(g.clone(), retr, ver_lit(ver), mg.clone()))
        .map_err(st)?;
    if !others.is_empty() {
        // 残りの事実を、新しい版の窓のグラフに写す（グラフ単位の窓しか無いため）
        let g2 = iri(&format!("{}-split{ver}", g.as_str()))?;
        let g2n = GraphName::NamedNode(g2.clone());
        let mut meta_q = vec![
            Quad::new(g2.clone(), layer, conf, mg.clone()),
            Quad::new(g2.clone(), intro, ver_lit(ver), mg.clone()),
        ];
        for k in [recp, locp] {
            if let Some(o) = pr.get_meta(&g, k.as_str().rsplit('#').next().unwrap_or(""))? {
                meta_q.push(Quad::new(g2.clone(), k, o, mg.clone()));
            }
        }
        touched += meta_q.len() + others.len();
        for q in meta_q {
            pr.store.insert(&q).map_err(st)?;
        }
        for q in others {
            pr.store
                .insert(&Quad::new(q.subject, q.predicate, q.object, g2n.clone()))
                .map_err(st)?;
        }
    }
    Ok(touched)
}

// ---------------------------------------------------------------------------
// 書き出しと読み戻し
// ---------------------------------------------------------------------------

/// 書き出しの読み戻しの件数 `(元, N-Quads で戻した, JSON-LD で戻した)`。
pub type RoundTrip = (usize, Result<usize, String>, Result<usize, String>);

/// 全クアッド（確定層のグラフと `g:meta`）を書き出して別のストアに読み戻し、`(元, N-Quads で戻した, JSON-LD で戻した)` の件数を返す。
/// 失敗した書式は `Err` の文字列を返す。
pub fn roundtrip_counts(p: &Proto) -> Result<RoundTrip, Error> {
    let n = p.store.len().map_err(st)?;
    let nq = (|| -> Result<usize, String> {
        let mut out = Vec::new();
        p.store
            .dump_to_writer(RdfFormat::NQuads, &mut out)
            .map_err(|e| e.to_string())?;
        let back = Store::new().map_err(|e| e.to_string())?;
        back.load_from_slice(RdfFormat::NQuads, &out)
            .map_err(|e| e.to_string())?;
        back.len().map_err(|e| e.to_string())
    })();
    let jl = (|| -> Result<usize, String> {
        let fmt = RdfFormat::JsonLd {
            profile: oxigraph::io::JsonLdProfileSet::empty(),
        };
        let mut out = Vec::new();
        p.store
            .dump_to_writer(fmt, &mut out)
            .map_err(|e| e.to_string())?;
        let back = Store::new().map_err(|e| e.to_string())?;
        back.load_from_slice(fmt, &out).map_err(|e| e.to_string())?;
        back.len().map_err(|e| e.to_string())
    })();
    Ok((n, nq, jl))
}
