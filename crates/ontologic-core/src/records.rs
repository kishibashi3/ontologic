//! ディレクトリの取り込みと記録の全文検索。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Row, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use crate::Store;
use crate::backend::{Backend, NewRecord};
use crate::model::{Location, RecordId, Source};
use crate::record_readers::{ReaderError, RecordReader, RecordReaders, RecordText};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordVersion {
    Current,
    Previous,
    Unknown,
}

#[derive(Debug, PartialEq, Eq)]
pub struct IndexedRecord {
    pub id: RecordId,
    pub origin: String,
    pub version: RecordVersion,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RecordHit {
    pub record: IndexedRecord,
    pub part: RecordText,
}

/// 検索に使った索引と、検索時に読み取ったストアの比較。
#[derive(Debug, PartialEq, Eq)]
pub struct RecordSearchResult {
    pub hits: Vec<RecordHit>,
    /// 索引にある記録 ID と出所の組の数。旧版も含む。
    pub indexed_origins: usize,
    /// ストアにある、リーダーに対応する記録 ID と出所の組の数。旧版も含む。
    pub store_origins: usize,
    /// 組の集合または現行版の指定に差がある。
    pub stale: bool,
}

#[derive(Debug, Default)]
pub struct IngestReport {
    pub records: Vec<IndexedRecord>,
    pub failures: Vec<(PathBuf, ReaderError)>,
}

/// 語彙ストアに保存した原文の検索索引。同じ語彙ストアと組み合わせて使う。
pub struct RecordIndex {
    connection: Connection,
}

impl RecordIndex {
    /// # Errors
    /// 索引ファイルを開けない場合。
    pub fn open(path: impl AsRef<Path>) -> rusqlite::Result<Self> {
        let connection = Connection::open(path)?;
        connection.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS records (
                 key INTEGER PRIMARY KEY, id TEXT NOT NULL, origin TEXT NOT NULL,
                 UNIQUE(id, origin)
             );
             CREATE INDEX IF NOT EXISTS records_by_origin ON records(origin);
             CREATE TABLE IF NOT EXISTS current_records (
                 origin TEXT PRIMARY KEY, id TEXT NOT NULL
             );
             CREATE VIEW IF NOT EXISTS record_versions AS
                 SELECT r.key, r.id, r.origin,
                     CASE
                         WHEN c.id = r.id THEN 'current'
                         WHEN c.id IS NOT NULL THEN 'previous'
                         WHEN EXISTS (SELECT 1 FROM records other
                                      WHERE other.origin = r.origin AND other.key <> r.key)
                             THEN 'unknown'
                         ELSE 'current'
                     END AS version
                 FROM records r LEFT JOIN current_records c ON c.origin = r.origin;
             CREATE TABLE IF NOT EXISTS parts (
                 key INTEGER PRIMARY KEY, record_key INTEGER NOT NULL REFERENCES records(key),
                 location TEXT NOT NULL, body TEXT NOT NULL
             );
             DROP INDEX IF EXISTS record_parts;
             CREATE INDEX IF NOT EXISTS record_parts_by_location ON parts(record_key, location);
             CREATE INDEX IF NOT EXISTS parts_with_nul ON parts(key)
                 WHERE instr(body, char(0)) > 0;
             CREATE VIRTUAL TABLE IF NOT EXISTS part_search USING fts5(
                 body, content='parts', content_rowid='key', tokenize='trigram case_sensitive 1'
             );
             CREATE TRIGGER IF NOT EXISTS index_part AFTER INSERT ON parts BEGIN
                 INSERT INTO part_search(rowid, body) VALUES (new.key, new.body);
             END;
             CREATE TRIGGER IF NOT EXISTS unindex_part AFTER DELETE ON parts BEGIN
                 INSERT INTO part_search(part_search, rowid, body)
                 VALUES ('delete', old.key, old.body);
             END;
             COMMIT;",
        )?;
        Ok(Self { connection })
    }

    /// 対応形式のファイルを再帰的に保存する。配下のシンボリックリンクはたどらない。
    /// 読み取れない項目は報告にまとめ、残りのファイルの処理を続ける。
    /// 索引の書き込みを直列化するため、原文の登録中も SQLite の書き込み
    /// トランザクションを保持する。返される future は `Send` を実装しない。
    ///
    /// # Errors
    /// 起点のディレクトリを開けない場合。
    pub async fn ingest<B: Backend>(
        &mut self,
        store: &Store<B>,
        directory: &Path,
        readers: &RecordReaders,
    ) -> std::io::Result<IngestReport> {
        let root = directory.canonicalize()?;
        let entries = fs::read_dir(&root)?;
        let mut pending = vec![(root, entries)];
        let mut report = IngestReport::default();

        while let Some((directory, entries)) = pending.pop() {
            for entry in entries {
                match entry {
                    Ok(entry) => {
                        let path = entry.path();
                        let result = match entry.file_type() {
                            Ok(kind) if kind.is_dir() => fs::read_dir(&path)
                                .map(|entries| pending.push((path.clone(), entries)))
                                .map_err(ReaderError::from),
                            Ok(kind) if kind.is_file() => {
                                if let Some(reader) = readers.reader_for(&path) {
                                    self.ingest_file(store, &path, reader)
                                        .await
                                        .map(|record| report.records.push(record))
                                } else {
                                    Ok(())
                                }
                            }
                            Ok(_) => Ok(()),
                            Err(error) => Err(error.into()),
                        };
                        if let Err(error) = result {
                            report.failures.push((path, error));
                        }
                    }
                    Err(error) => report.failures.push((directory.clone(), error.into())),
                }
            }
        }
        report.records.sort_by(|a, b| a.origin.cmp(&b.origin));
        report.failures.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(report)
    }

    async fn ingest_file<B: Backend>(
        &mut self,
        store: &Store<B>,
        path: &Path,
        reader: &dyn RecordReader,
    ) -> Result<IndexedRecord, ReaderError> {
        let origin = path
            .to_str()
            .ok_or("パスが UTF-8 ではありません")?
            .to_owned();
        let body = fs::read(path)?;
        let parts = reader.read(&body)?;
        let content_hash = format!("{:x}", Sha256::digest(&body));
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = store
            .register_record(NewRecord {
                body,
                origin: origin.clone(),
                content_hash,
            })
            .await?;

        Self::write_record(&tx, &id, &origin, &parts)?;
        Self::set_current(&tx, &id, &origin)?;
        tx.commit()?;
        Ok(IndexedRecord {
            id,
            origin,
            version: RecordVersion::Current,
        })
    }

    /// 保存済みの原文と出所から索引を作り直す。取り込みと同じリーダーを指定する。
    /// 対応するリーダーが無い出所は索引に含めない。
    ///
    /// 取り込みによる索引の更新と直列化するため、バックエンドを読み取る間も
    /// SQLite の書き込みトランザクションを保持する。返される future は
    /// `Send` を実装しないため、`tokio::spawn` には渡せない。呼び出し元で直接 `.await` できる。
    ///
    /// ```compile_fail,E0277
    /// use ontologic_core::{OxigraphBackend, Store, record_readers::RecordReaders, records::RecordIndex};
    ///
    /// fn require_send<T: Send>(_: T) {}
    ///
    /// fn rebuild(index: &mut RecordIndex, store: &Store<OxigraphBackend>, readers: &RecordReaders) {
    ///     require_send(index.rebuild(store, readers));
    /// }
    /// ```
    ///
    /// # Errors
    /// バックエンドの読み取り、テキスト抽出、索引への書き込みに失敗した場合。
    /// エラー時は既存の索引を保持する。
    pub async fn rebuild<B: Backend>(
        &mut self,
        store: &Store<B>,
        readers: &RecordReaders,
    ) -> Result<(), ReaderError> {
        // 出所を列挙する前に SQLite の書き込みを確保し、取り込みの索引更新と直列化する。
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut origins = store.backend().record_versions().await?;
        origins.sort_unstable_by(|a, b| {
            a.id.as_str()
                .cmp(b.id.as_str())
                .then(a.origin.cmp(&b.origin))
        });
        tx.execute_batch("DELETE FROM parts; DELETE FROM records; DELETE FROM current_records;")?;
        for group in origins.chunk_by(|a, b| a.id == b.id) {
            let id = &group[0].id;
            let paths = group.iter().filter_map(|entry| {
                readers
                    .reader_for(Path::new(&entry.origin))
                    .map(|reader| (entry, reader))
            });
            let mut paths = paths.peekable();
            if paths.peek().is_none() {
                continue;
            }
            let record = store.record(id).await?;
            for (entry, reader) in paths {
                let origin = &entry.origin;
                let parts = reader
                    .read(&record.body)
                    .map_err(|error| format!("{origin}: {error}"))?;
                Self::write_record(&tx, id, origin, &parts)?;
                if entry.is_current == Some(true) {
                    Self::set_current(&tx, id, origin)?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn write_record(
        tx: &Transaction<'_>,
        id: &RecordId,
        origin: &str,
        parts: &[RecordText],
    ) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO records(id, origin) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
            params![id.as_str(), origin],
        )?;
        let key: i64 = tx.query_row(
            "SELECT key FROM records WHERE id = ?1 AND origin = ?2",
            params![id.as_str(), origin],
            |row| row.get(0),
        )?;
        tx.execute("DELETE FROM parts WHERE record_key = ?1", [key])?;
        let mut insert =
            tx.prepare("INSERT INTO parts(record_key, location, body) VALUES (?1, ?2, ?3)")?;
        for part in parts {
            insert.execute(params![key, part.location.as_str(), part.text])?;
        }
        Ok(())
    }

    fn set_current(tx: &Transaction<'_>, id: &RecordId, origin: &str) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO current_records(origin, id) VALUES (?1, ?2)
             ON CONFLICT(origin) DO UPDATE SET id = excluded.id",
            params![origin, id.as_str()],
        )?;
        Ok(())
    }

    /// 現行版と版が不明な記録を一覧にする。
    ///
    /// # Errors
    /// 索引を読み取れない場合。
    pub fn list(&self) -> Result<Vec<IndexedRecord>, ReaderError> {
        self.list_versions(false)
    }

    /// 現行版と版が不明な記録を一覧にする。`include_history` を指定すると旧版も返す。
    ///
    /// # Errors
    /// 索引を読み取れない場合。
    pub fn list_versions(&self, include_history: bool) -> Result<Vec<IndexedRecord>, ReaderError> {
        let mut statement = self.connection.prepare(
            "SELECT id, origin, version FROM record_versions
             WHERE ?1 OR version IN ('current', 'unknown') ORDER BY origin, id",
        )?;
        statement
            .query_map([include_history], indexed_record)?
            .collect::<Result<_, _>>()
            .map_err(Into::into)
    }

    /// 大文字と小文字を区別し、文字列をそのまま含む行・ページ・セルを返す。
    ///
    /// # Errors
    /// 索引を読み取れない場合。
    pub fn search(&self, query: &str) -> Result<Vec<RecordHit>, ReaderError> {
        self.search_versions(query, false)
    }

    /// `include_history` を指定すると旧版も検索する。既定では現行版と版が不明な記録を対象とする。
    ///
    /// # Errors
    /// 索引を読み取れない場合。
    pub fn search_versions(
        &self,
        query: &str,
        include_history: bool,
    ) -> Result<Vec<RecordHit>, ReaderError> {
        Self::query_hits(&self.connection, query, include_history)
    }

    /// ヒットとともに、検索に使った索引がストアの記録を反映しているかを返す。
    /// 再構築と同じリーダーを指定する。リーダーが扱わない出所は照合の対象外とする。
    /// ストアを読み取った後、索引の照合と検索を同じ SQLite 読み取りトランザクションで行う。
    ///
    /// # Errors
    /// ストアまたは索引を読み取れない場合。
    pub async fn search_with_freshness<B: Backend>(
        &mut self,
        store: &Store<B>,
        readers: &RecordReaders,
        query: &str,
        include_history: bool,
    ) -> Result<RecordSearchResult, ReaderError> {
        let latest: BTreeMap<_, _> = store
            .backend()
            .record_versions()
            .await?
            .into_iter()
            .filter(|entry| readers.reader_for(Path::new(&entry.origin)).is_some())
            .map(|entry| {
                (
                    (entry.id.as_str().to_owned(), entry.origin),
                    entry.is_current,
                )
            })
            .collect();
        let tx = self.connection.transaction()?;
        let indexed: BTreeMap<(String, String), Option<bool>> = {
            let mut statement = tx.prepare(
                "SELECT r.id, r.origin, c.id = r.id
                 FROM records r LEFT JOIN current_records c ON c.origin = r.origin",
            )?;
            statement
                .query_map([], |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?)))?
                .collect::<Result<_, _>>()?
        };
        let hits = Self::query_hits(&tx, query, include_history)?;
        tx.commit()?;
        Ok(RecordSearchResult {
            hits,
            indexed_origins: indexed.len(),
            store_origins: latest.len(),
            stale: indexed != latest,
        })
    }

    fn query_hits(
        connection: &Connection,
        query: &str,
        include_history: bool,
    ) -> Result<Vec<RecordHit>, ReaderError> {
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let indexed = query.chars().take(3).count() == 3 && !query.contains('\0');
        // FTS5 の trigram は NUL 以降を索引に入れない。該当する行は直接照合する。
        let filter = if indexed {
            "p.key IN (
                 SELECT rowid FROM part_search WHERE part_search MATCH ?3
                 UNION ALL SELECT key FROM parts WHERE instr(body, char(0)) > 0
             ) AND instr(p.body, ?2) > 0"
        } else {
            "instr(p.body, ?2) > 0"
        };
        let sql = format!(
            "SELECT r.id, r.origin, r.version, p.location, p.body FROM parts p
             JOIN record_versions r ON r.key = p.record_key
             WHERE ({filter}) AND (?1 OR r.version IN ('current', 'unknown'))
             ORDER BY r.origin, r.id, p.key"
        );
        let mut statement = connection.prepare(&sql)?;
        let phrase = format!("\"{}\"", query.replace('"', "\"\""));
        let mut bindings: Vec<&dyn rusqlite::ToSql> = vec![&include_history, &query];
        if indexed {
            bindings.push(&phrase);
        }
        statement
            .query_map(rusqlite::params_from_iter(bindings), |row| {
                Ok(RecordHit {
                    record: indexed_record(row)?,
                    part: RecordText {
                        location: Location::new(row.get::<_, String>(3)?)
                            .map_err(|error| invalid_column(3, error))?,
                        text: row.get(4)?,
                    },
                })
            })?
            .collect::<Result<_, _>>()
            .map_err(Into::into)
    }

    /// 語彙の出典が指す位置の検索用テキストを返す。原文は `Store::record` で取得できる。
    ///
    /// # Errors
    /// 索引を読み取れない場合。
    pub fn text_at(&self, source: &Source) -> rusqlite::Result<Vec<String>> {
        let mut statement = self.connection.prepare(
            "SELECT DISTINCT p.body FROM parts p JOIN records r ON r.key = p.record_key
             WHERE r.id = ?1 AND p.location = ?2 ORDER BY p.body",
        )?;
        statement
            .query_map(
                params![source.record().as_str(), source.location().as_str()],
                |row| row.get(0),
            )?
            .collect()
    }
}

fn indexed_record(row: &Row<'_>) -> rusqlite::Result<IndexedRecord> {
    Ok(IndexedRecord {
        id: RecordId::new(row.get::<_, String>(0)?).map_err(|error| invalid_column(0, error))?,
        origin: row.get(1)?,
        version: match row.get::<_, String>(2)?.as_str() {
            "current" => RecordVersion::Current,
            "previous" => RecordVersion::Previous,
            _ => RecordVersion::Unknown,
        },
    })
}

fn invalid_column(column: usize, error: crate::model::ModelError) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OxigraphBackend;
    use crate::conformance::block_on;

    fn register(
        store: &Store<OxigraphBackend>,
        origin: &str,
        body: &[u8],
    ) -> Result<RecordId, crate::Error> {
        block_on(store.register_record(NewRecord {
            body: body.to_vec(),
            origin: origin.into(),
            content_hash: format!("{:x}", Sha256::digest(body)),
        }))
    }

    /// #189: 1 つの記録に行が多くても、`text_at` は位置を索引で引く（記録の行を全部走査しない）。
    #[test]
    fn text_at_looks_up_location_by_index() -> rusqlite::Result<()> {
        let index = RecordIndex::open(":memory:")?;
        let mut statement = index.connection.prepare(
            "EXPLAIN QUERY PLAN
             SELECT DISTINCT p.body FROM parts p JOIN records r ON r.key = p.record_key
             WHERE r.id = ?1 AND p.location = ?2 ORDER BY p.body",
        )?;
        let plan: Vec<String> = statement
            .query_map(params!["r", "l"], |row| row.get::<_, String>(3))?
            .collect::<Result<_, _>>()?;
        assert!(
            plan.iter()
                .any(|d| d.contains("record_parts_by_location") && d.contains("location=?")),
            "位置を索引で引いていない: {plan:?}"
        );
        Ok(())
    }

    #[test]
    fn legacy_index_reports_unknown_when_current_record_cannot_be_determined()
    -> Result<(), ReaderError> {
        let mut index = RecordIndex::open(":memory:")?;
        let tx = index.connection.transaction()?;
        let first = RecordId::new("first")?;
        let second = RecordId::new("second")?;
        let parts = [RecordText {
            location: Location::new("L1")?,
            text: "searchable".into(),
        }];

        RecordIndex::write_record(&tx, &first, "single.txt", &parts)?;
        RecordIndex::write_record(&tx, &first, "multiple.txt", &parts)?;
        RecordIndex::write_record(&tx, &second, "multiple.txt", &parts)?;
        tx.commit()?;

        let records = index.list()?;
        assert_eq!(records.len(), 3);
        assert_eq!(records[0].version, RecordVersion::Unknown);
        assert_eq!(records[1].version, RecordVersion::Unknown);
        assert_eq!(records[2].origin, "single.txt");
        assert_eq!(records[2].version, RecordVersion::Current);
        let hits = index.search("searchable")?;
        assert!(hits.iter().map(|hit| &hit.record).eq(&records));
        assert_eq!(index.search_versions("searchable", true)?, hits);
        Ok(())
    }

    #[test]
    fn freshness_detects_current_version_change_at_equal_counts() -> Result<(), ReaderError> {
        let store = Store::in_memory()?;
        let readers = RecordReaders::default();
        let mut index = RecordIndex::open(":memory:")?;
        let first = register(&store, "example.txt", b"first version")?;
        let second = register(&store, "example.txt", b"second version")?;
        block_on(index.rebuild(&store, &readers))?;

        register(&store, "example.txt", b"first version")?;
        let stale = block_on(index.search_with_freshness(&store, &readers, "version", false))?;
        assert!(stale.stale);
        assert_eq!(stale.indexed_origins, stale.store_origins);
        assert_eq!(stale.hits[0].record.id, second);

        block_on(index.rebuild(&store, &readers))?;
        let fresh = block_on(index.search_with_freshness(&store, &readers, "version", false))?;
        assert!(!fresh.stale);
        assert_eq!(fresh.hits[0].record.id, first);
        Ok(())
    }

    #[test]
    fn rebuild_preserves_existing_index_on_reader_error() -> Result<(), ReaderError> {
        let store = Store::in_memory()?;
        let readers = RecordReaders::default();
        let mut index = RecordIndex::open(":memory:")?;
        register(&store, "existing.txt", b"existing searchable text")?;
        block_on(index.rebuild(&store, &readers))?;
        let records = index.list()?;
        let hits = index.search("searchable")?;
        assert_eq!(records.len(), 1);
        assert_eq!(hits.len(), 1);

        let added = register(&store, "added.txt", b"searchable text")?;
        let invalid = register(&store, "invalid.txt", &[0xff])?;
        // 抽出エラーの前に追加の記録が書き込まれる順序を確かめる。
        assert!(added.as_str() < invalid.as_str());
        let error = block_on(index.rebuild(&store, &readers)).err();
        assert!(error.is_some_and(|error| error.to_string().starts_with("invalid.txt:")));
        assert_eq!(index.list()?, records);
        assert_eq!(index.search("searchable")?, hits);
        Ok(())
    }

    #[test]
    fn rebuild_skips_origins_without_readers() -> Result<(), ReaderError> {
        let store = Store::in_memory()?;
        let readers = RecordReaders::default();
        let mut index = RecordIndex::open(":memory:")?;
        let unsupported = register(&store, "unsupported.unknown", &[0xff, 1])?;
        let id = register(&store, "supported.txt", b"searchable text")?;
        register(&store, "alias.unknown", b"searchable text")?;
        assert!(unsupported.as_str() < id.as_str());

        block_on(index.rebuild(&store, &readers))?;
        assert_eq!(
            index.list()?,
            vec![IndexedRecord {
                id,
                origin: "supported.txt".into(),
                version: RecordVersion::Current,
            }]
        );
        assert_eq!(index.search("searchable")?.len(), 1);
        Ok(())
    }
}
