mod common;
use common::*;
use proto_backend_eval::{Error, Fact, Obj, Proto, Source};

#[test]
fn proposal_goes_to_proposal_layer() {
    let p = Proto::new();
    let gs = seed(&p);
    assert_eq!(gs.len(), 2);
    // 提案層に 5 事実ずつ入っている
    for g in &gs {
        let n = p
            .select(&format!(
                "SELECT (COUNT(*) AS ?n) WHERE {{ GRAPH {g} {{ ?s ?p ?o }} }}"
            ))
            .unwrap();
        assert_eq!(
            n[0][0].as_ref().unwrap().to_string(),
            "\"5\"^^<http://www.w3.org/2001/XMLSchema#integer>"
        );
    }
    // 確定層にはまだ何も無い
    let n = p
        .select(&format!(
            "SELECT ?g WHERE {{ GRAPH <https://ontologic.example/g/meta> {{ ?g <{}> <{}> }} }}",
            ont("layer"),
            ont("Confirmed")
        ))
        .unwrap();
    assert!(n.is_empty());
}

#[test]
fn fact_without_source_is_rejected() {
    let p = Proto::new();
    p.add_record(&ex("r")).unwrap();
    let f = [Fact {
        s: &ex("x"),
        p: &ont("title"),
        o: Obj::Lit("t"),
    }];
    // 位置なし
    assert_eq!(
        p.propose(
            &Source {
                record: &ex("r"),
                location: ""
            },
            &ex("a"),
            &f
        ),
        Err(Error::NoSource)
    );
    // 未登録の記録
    assert_eq!(
        p.propose(
            &Source {
                record: &ex("nope"),
                location: "p.1"
            },
            &ex("a"),
            &f
        ),
        Err(Error::NoSource)
    );
    // 何も入っていない
    assert_eq!(p.store().len().unwrap(), 2 /* NoRecord と r の型 */);
}

#[test]
fn absence_is_written_as_no_record() {
    let p = Proto::new();
    p.add_record(&ex("r")).unwrap();
    // 欠落を確かめた記録を出典に、目的語を ont:NoRecord にした事実で書く
    let g = p
        .propose(
            &Source {
                record: &ex("r"),
                location: "p.9",
            },
            &ex("a"),
            &[Fact {
                s: &ex("task1"),
                p: &ont("assignee"),
                o: Obj::Iri(&ont("NoRecord")),
            }],
        )
        .unwrap();
    let n = p
        .select(&format!(
            "SELECT ?o WHERE {{ GRAPH {g} {{ <{}> <{}> ?o }} }}",
            ex("task1"),
            ont("assignee")
        ))
        .unwrap();
    assert_eq!(
        n[0][0].as_ref().unwrap().to_string(),
        format!("<{}>", ont("NoRecord"))
    );
}
