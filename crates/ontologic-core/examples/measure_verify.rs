//! 検算（#12 段 2・3）の規模の実測。
//! `cargo run --locked --release -p ontologic-core --example measure_verify`。メモリ内。SIZES=1000,10000 で個体数を指定（既定 1,000・10,000・100,000）。

#![allow(
    clippy::expect_used,
    reason = "実測用の example。失敗はそのまま測定の失敗"
)]

use std::time::Instant;

use ontologic_core::backend::NewRecord;
use ontologic_core::conformance::block_on;
use ontologic_core::model::{
    Actor, Approver, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace, Term,
};
use ontologic_core::record_readers::RecordReaders;
use ontologic_core::records::RecordIndex;
use ontologic_core::{FUNCTIONAL, OxigraphBackend, Store};

type S = Store<OxigraphBackend>;

const TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const DOMAIN: &str = "http://www.w3.org/2000/01/rdf-schema#domain";
const RANGE: &str = "http://www.w3.org/2000/01/rdf-schema#range";
const PERSON: &str = "urn:m:Person";
const ORG: &str = "urn:m:Org";
const AFFIL: &str = "urn:m:affiliatedWith";
const DECIDED: &str = "urn:m:decidedBy";

fn iri(s: &str) -> Iri {
    Iri::new(s).expect("iri")
}

/// n 人の個体（各 1 つの型、所属 1 つ、決定者 1 つ）と n/10 の組織。矛盾は 1%（決定者が 2 つ）、型の不適合は 1%（所属先が組織でない）。
fn build(n: usize, index: Option<&mut RecordIndex>) -> S {
    block_on(async {
        let s = Store::in_memory().expect("mem");
        let mut rec = s
            .register_record(NewRecord {
                body: b"x".to_vec(),
                origin: "bench/r".into(),
                content_hash: "h".into(),
            })
            .await
            .expect("record");
        let alice = Actor::agent("alice").expect("a");
        let bob = Approver::human(Actor::human("bob").expect("b")).expect("h");
        let ns = Namespace::new("bench").expect("ns");
        let ind = |l: String| IndividualId::new(ns.clone(), l).expect("id");
        let mut cands = Vec::new();
        let mut k = 0usize;
        let mut add = |s_: Iri, p: &str, o: Term| {
            k += 1;
            (s_, p.to_owned(), o, k)
        };
        let mut rows: Vec<(Iri, String, Term, usize)> = vec![
            add(iri(AFFIL), DOMAIN, Term::Iri(iri(PERSON))),
            add(iri(AFFIL), RANGE, Term::Iri(iri(ORG))),
            add(
                iri(DECIDED),
                FUNCTIONAL,
                Term::Literal(Literal::Plain("true".into())),
            ),
        ];
        let orgs = (n / 10).max(1);
        for o in 0..orgs {
            rows.push(add(ind(format!("o{o}")).iri(), TYPE, Term::Iri(iri(ORG))));
        }
        for i in 0..n {
            let me = ind(format!("i{i}")).iri();
            rows.push(add(me.clone(), TYPE, Term::Iri(iri(PERSON))));
            let target = if i % 100 == 7 {
                ind(format!("i{}", (i + 1) % n)).iri() // 組織でない（不適合）
            } else {
                ind(format!("o{}", i % orgs)).iri()
            };
            rows.push(add(me.clone(), AFFIL, Term::Iri(target)));
            rows.push(add(
                me.clone(),
                DECIDED,
                Term::Literal(Literal::Plain(format!("d{i}"))),
            ));
            if i % 100 == 3 {
                rows.push(add(
                    me,
                    DECIDED,
                    Term::Literal(Literal::Plain(format!("e{i}"))),
                ));
            }
        }
        // 索引つき: 本文は事実の数だけの行（位置 L1…）。
        let mut loc_prefix = "l";
        if let Some(ix) = index {
            let dir =
                std::env::temp_dir().join(format!("measure_verify_{n}_{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("dir");
            // 1 行 1 バイト。`Store::source` は呼ぶたびに本文を丸ごと読むので、構築が事実の数の 2 乗で遅くなるのを抑える。
            let body = "x\n".repeat(rows.len());
            std::fs::write(dir.join("r.txt"), body).expect("write");
            ix.ingest(&s, &dir, &RecordReaders::default())
                .await
                .expect("ingest");
            std::fs::remove_dir_all(&dir).ok();
            rec = ix.list().expect("list").remove(0).id;
            loc_prefix = "L";
        }
        for (s_, p, o, k) in rows {
            let src = s
                .source(
                    &rec,
                    Location::new(format!("{loc_prefix}{k}")).expect("loc"),
                )
                .await
                .expect("src");
            cands.push(Candidate::AddFact(Fact::new(s_, iri(&p), o, src)));
        }
        let id = s.propose(&alice, cands).await.expect("propose");
        s.confirm(id, &bob).await.expect("confirm");
        s
    })
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn med(mut v: Vec<f64>) -> String {
    v.sort_by(f64::total_cmp);
    format!("{:.1} [{:.1}–{:.1}]", v[v.len() / 2], v[0], v[v.len() - 1])
}

fn main() {
    let sizes: Vec<usize> = std::env::var("SIZES").map_or_else(
        |_| vec![1_000, 10_000, 100_000],
        |v| {
            v.split(',')
                .map(|x| x.trim().parse().expect("SIZES"))
                .collect()
        },
    );
    let indexed_sizes = sizes.clone();
    println!("## 検算の規模（ms、各 3 回の中央値 [最小–最大]、メモリ内）\n");
    println!(
        "| 個体数 | 事実の数 | 矛盾 | 型の不適合 | `check_contradictions` | `check_types` | `check_sources`（索引なし） | `open_contradictions` + `open_type_issues` | 構築 |\n|---|---|---|---|---|---|---|---|---|"
    );
    for n in sizes {
        let t = Instant::now();
        let s = build(n, None);
        let build_ms = ms(t);
        let facts = block_on(s.facts(&Default::default(), None))
            .expect("facts")
            .len();
        let (mut c, mut ty, mut so) = (vec![], vec![], vec![]);
        let (mut nc, mut nt) = (0, 0);
        for _ in 0..3 {
            let t = Instant::now();
            nc = block_on(s.check_contradictions(None)).expect("c").len();
            c.push(ms(t));
            let t = Instant::now();
            nt = block_on(s.check_types(None)).expect("t").len();
            ty.push(ms(t));
            let t = Instant::now();
            let r = block_on(s.check_sources(None, None)).expect("s");
            so.push(ms(t));
            assert_eq!(r.checked, facts);
        }
        let t = Instant::now();
        let a = block_on(s.open_contradictions()).expect("oc").len();
        let b = block_on(s.open_type_issues()).expect("ot").len();
        let open_ms = ms(t);
        assert_eq!((a, b), (nc, nt));
        println!(
            "| {n} | {facts} | {nc} | {nt} | {} | {} | {} | {open_ms:.0}（{} 件） | {build_ms:.0} |",
            med(c),
            med(ty),
            med(so),
            a + b
        );
    }
    println!(
        "\n## `check_sources`（`RecordIndex` つき、ms、各 3 回の中央値 [最小–最大]、メモリ内）\n\n| 事実の数（本文の行数） | 確かめた（位置あり） | 位置なし | 確かめていない | 時間 | 索引の作成（ingest） |\n|---|---|---|---|---|---|"
    );
    for n in indexed_sizes {
        let mut ix = RecordIndex::open(":memory:").expect("index");
        let t = Instant::now();
        let s = build(n, Some(&mut ix));
        let build_ms = ms(t);
        let mut times = vec![];
        let mut r = None;
        for _ in 0..3 {
            let t = Instant::now();
            r = Some(block_on(s.check_sources(Some(&ix), None)).expect("s"));
            times.push(ms(t));
        }
        let r = r.expect("report");
        println!(
            "| {} | {} | {} | {} | {} | （構築に含む {build_ms:.0}） |",
            r.checked,
            r.location_verified,
            r.missing_locations.len(),
            r.location_unchecked,
            med(times)
        );
    }
    println!(
        "\nloadavg（終了時）: {}",
        std::fs::read_to_string("/proc/loadavg")
            .unwrap_or_default()
            .trim()
    );
}
