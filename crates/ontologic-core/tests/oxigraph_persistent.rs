//! 永続の Oxigraph（RocksDB、`Store::open(path)`）を適合試験に通す（library-api §9.1 (2)）。
//! あわせて、再起動（閉じて開き直す）をまたいで、採番が重ならないことと、
//! 過去の版の読み取りが変わらないことを確かめる。

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use ontologic_core::backend::{FactQuery, NewRecord};
use ontologic_core::conformance::{block_on, conformance};
use ontologic_core::model::{
    Actor, Approver, Candidate, Fact, IndividualId, Iri, Literal, Location, Namespace, RecordId,
    Term, VersionNo,
};
use ontologic_core::{OxigraphBackend, Store};

static N: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ontologic-persist-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn oxigraph_persistent_passes_conformance() {
    let dirs = std::sync::Mutex::new(Vec::new());
    block_on(conformance(|| {
        let d = TempDir::new();
        let b = OxigraphBackend::open(&d.0).expect("永続ストア");
        dirs.lock().expect("lock").push(d);
        b
    }));
}

#[test]
fn numbering_and_past_reads_survive_restart() {
    block_on(async {
        let dir = TempDir::new();
        let alice = Actor::agent("alice").expect("alice");
        let bob = Actor::human("bob").expect("bob");
        let approver = Approver::human(bob).expect("approver");
        let a = IndividualId::new(Namespace::new("A").expect("ns"), "tanaka").expect("id");
        let rec = RecordId::new("r1").expect("rid");

        // 1 回目の起動: 版 1・2 を確定する
        let (v1_count, p1);
        {
            let store = Store::open(&dir.0).expect("open");
            store
                .register_record(NewRecord {
                    body: "原文".as_bytes().to_vec(),
                    origin: "test/r1".into(),
                    content_hash: "r1".into(),
                })
                .await
                .expect("record");
            let mut ids = Vec::new();
            for (i, (p, o)) in [("name", "田中"), ("role", "PM")].into_iter().enumerate() {
                let src = store
                    .source(&rec, Location::new(format!("p.{i}")).expect("loc"))
                    .await
                    .expect("source");
                let f = Fact::new(
                    a.iri(),
                    Iri::new(format!("urn:test:{p}")).expect("iri"),
                    Term::Literal(Literal::Plain(o.to_string())),
                    src,
                );
                let id = store
                    .propose(&alice, vec![Candidate::AddFact(f)])
                    .await
                    .expect("propose");
                store.confirm(id, &approver).await.expect("confirm");
                ids.push(id);
            }
            p1 = ids;
            v1_count = store
                .facts(&FactQuery::default(), Some(VersionNo(1)))
                .await
                .expect("facts")
                .len();
            assert!(v1_count > 0, "版 1 の事実が空では比較にならない");
            assert_eq!(store.version().await.expect("v"), VersionNo(2));
        }
        // 2 回目の起動（開き直し）: 版・過去の読み取りが残り、採番が重ならない
        let store = Store::open(&dir.0).expect("reopen");
        assert_eq!(store.version().await.expect("v"), VersionNo(2));
        assert_eq!(
            store
                .facts(&FactQuery::default(), Some(VersionNo(1)))
                .await
                .expect("facts")
                .len(),
            v1_count
        );
        assert_eq!(
            store
                .facts(&FactQuery::default(), None)
                .await
                .expect("facts")
                .len(),
            2
        );
        let src = store
            .source(&rec, Location::new("p.9").expect("loc"))
            .await
            .expect("source");
        let f = Fact::new(
            a.iri(),
            Iri::new("urn:test:org").expect("iri"),
            Term::Literal(Literal::Plain("X".into())),
            src,
        );
        let id = store
            .propose(&alice, vec![Candidate::AddFact(f)])
            .await
            .expect("propose");
        assert!(!p1.contains(&id), "提案 ID が再起動後に重なった");
        let ch = store.confirm(id, &approver).await.expect("confirm");
        assert_eq!(ch.version, VersionNo(3));
        assert_eq!(
            store
                .facts(&FactQuery::default(), Some(VersionNo(1)))
                .await
                .expect("facts")
                .len(),
            v1_count
        );
    });
}
