#![allow(
    clippy::unwrap_used,
    reason = "テストの補助。失敗はそのままテストの失敗"
)]
#![allow(dead_code, reason = "段ごとのテストが共有する")]
use proto_backend_eval::{Fact, Obj, Proto, Source};

pub const EX: &str = "https://ontologic.example/ex#";
pub const ONT: &str = proto_backend_eval::ONT;

pub fn ex(l: &str) -> String {
    format!("{EX}{l}")
}
pub fn ont(l: &str) -> String {
    format!("{ONT}{l}")
}
pub const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

/// 手で作った候補。記録 2 件。A 部の田中と B 部の田中（同名異物）、課題 2 件。
/// 返り値は提案層のグラフ 2 つ。
pub fn seed(p: &Proto) -> Vec<oxigraph::model::NamedNode> {
    p.add_record(&ex("minutes-a")).unwrap();
    p.add_record(&ex("minutes-b")).unwrap();
    let (a, b, i1, i2) = (ex("tanakaA"), ex("tanakaB"), ex("issue1"), ex("issue2"));
    let name = ont("name");
    let ga = p
        .propose(
            &Source {
                record: &ex("minutes-a"),
                location: "p.1",
            },
            &ex("llm-a"),
            &[
                Fact {
                    s: &a,
                    p: RDF_TYPE,
                    o: Obj::Iri(&ont("Person")),
                },
                Fact {
                    s: &a,
                    p: &name,
                    o: Obj::Lit("田中"),
                },
                Fact {
                    s: &i1,
                    p: RDF_TYPE,
                    o: Obj::Iri(&ont("Issue")),
                },
                Fact {
                    s: &i1,
                    p: &ont("title"),
                    o: Obj::Lit("見積の再提出"),
                },
                Fact {
                    s: &i1,
                    p: &ont("assignee"),
                    o: Obj::Iri(&a),
                },
            ],
        )
        .unwrap();
    let gb = p
        .propose(
            &Source {
                record: &ex("minutes-b"),
                location: "p.2",
            },
            &ex("llm-a"),
            &[
                Fact {
                    s: &b,
                    p: RDF_TYPE,
                    o: Obj::Iri(&ont("Person")),
                },
                Fact {
                    s: &b,
                    p: &name,
                    o: Obj::Lit("田中"),
                },
                Fact {
                    s: &i2,
                    p: RDF_TYPE,
                    o: Obj::Iri(&ont("Issue")),
                },
                Fact {
                    s: &i2,
                    p: &ont("title"),
                    o: Obj::Lit("仕様の確認"),
                },
                Fact {
                    s: &i2,
                    p: &ont("assignee"),
                    o: Obj::Iri(&b),
                },
            ],
        )
        .unwrap();
    vec![ga, gb]
}

pub fn count_confirmed_facts(p: &Proto) -> String {
    let q = format!(
        "SELECT (COUNT(*) AS ?n) WHERE {{ GRAPH <{}meta> {{ ?g <{}> <{}> }} GRAPH ?g {{ ?s ?p ?o }} }}",
        proto_backend_eval::G,
        ont("layer"),
        ont("Confirmed")
    );
    p.select(&q).unwrap()[0][0].as_ref().unwrap().to_string()
}

/// 提案グラフから確定先のグラフを引く（確定先グラフの `confirmedFrom`）
pub fn confirmed_of(p: &Proto, from: &oxigraph::model::NamedNode) -> oxigraph::model::NamedNode {
    let q = format!(
        "SELECT ?to WHERE {{ GRAPH <{}meta> {{ ?to <{}> {from} }} }}",
        proto_backend_eval::G,
        ont("confirmedFrom")
    );
    match p.select(&q).unwrap()[0][0].clone().unwrap() {
        oxigraph::model::Term::NamedNode(n) => n,
        t => panic!("{t}"),
    }
}

pub fn count_facts_in(p: &Proto, g: &oxigraph::model::NamedNode) -> u64 {
    let q = format!("SELECT (COUNT(*) AS ?n) WHERE {{ GRAPH {g} {{ ?s ?p ?o }} }}");
    match p.select(&q).unwrap()[0][0].clone().unwrap() {
        oxigraph::model::Term::Literal(l) => l.value().parse().unwrap(),
        t => panic!("{t}"),
    }
}

pub fn one_fact(
    p: &Proto,
    rec: &str,
    loc: &str,
    by: &str,
    tag: &str,
) -> oxigraph::model::NamedNode {
    p.propose(
        &Source {
            record: rec,
            location: loc,
        },
        by,
        &[Fact {
            s: &ex(tag),
            p: &ont("title"),
            o: Obj::Lit(tag),
        }],
    )
    .unwrap()
}
