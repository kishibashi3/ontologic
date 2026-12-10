//! ディレクトリの取り込みと記録の全文検索。

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, Row, params};
use sha2::{Digest, Sha256};

use crate::Store;
use crate::backend::{Backend, NewRecord};
use crate::model::{Location, RecordId, Source};
use crate::record_readers::{ReaderError, RecordReader, RecordReaders, RecordText};

#[derive(Debug, PartialEq, Eq)]
pub struct IndexedRecord {
    pub id: RecordId,
    pub origin: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RecordHit {
    pub record: IndexedRecord,
    pub part: RecordText,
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
             CREATE TABLE IF NOT EXISTS parts (
                 key INTEGER PRIMARY KEY, record_key INTEGER NOT NULL REFERENCES records(key),
                 location TEXT NOT NULL, body TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS record_parts ON parts(record_key);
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
        let id = store
            .register_record(NewRecord {
                body,
                origin: origin.clone(),
                content_hash,
            })
            .await?;

        let tx = self.connection.transaction()?;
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
        {
            let mut insert =
                tx.prepare("INSERT INTO parts(record_key, location, body) VALUES (?1, ?2, ?3)")?;
            for part in parts {
                insert.execute(params![key, part.location.as_str(), part.text])?;
            }
        }
        tx.commit()?;
        Ok(IndexedRecord { id, origin })
    }

    /// # Errors
    /// 索引を読み取れない場合。
    pub fn list(&self) -> Result<Vec<IndexedRecord>, ReaderError> {
        let mut statement = self
            .connection
            .prepare("SELECT id, origin FROM records ORDER BY origin, id")?;
        statement
            .query_map([], indexed_record)?
            .collect::<Result<_, _>>()
            .map_err(Into::into)
    }

    /// 大文字と小文字を区別し、文字列をそのまま含む行・ページ・セルを返す。
    ///
    /// # Errors
    /// 索引を読み取れない場合。
    pub fn search(&self, query: &str) -> Result<Vec<RecordHit>, ReaderError> {
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let indexed = query.chars().take(3).count() == 3 && !query.contains('\0');
        // FTS5 の trigram は NUL 以降を索引に入れない。該当する行は直接照合する。
        let filter = if indexed {
            "p.key IN (
                 SELECT rowid FROM part_search WHERE part_search MATCH ?2
                 UNION ALL SELECT key FROM parts WHERE instr(body, char(0)) > 0
             ) AND instr(p.body, ?1) > 0"
        } else {
            "instr(p.body, ?1) > 0"
        };
        let sql = format!(
            "SELECT r.id, r.origin, p.location, p.body FROM parts p
             JOIN records r ON r.key = p.record_key WHERE {filter}
             ORDER BY r.origin, r.id, p.key"
        );
        let mut statement = self.connection.prepare(&sql)?;
        let phrase = format!("\"{}\"", query.replace('"', "\"\""));
        let bindings = if indexed {
            vec![query, &phrase]
        } else {
            vec![query]
        };
        statement
            .query_map(rusqlite::params_from_iter(bindings), |row| {
                Ok(RecordHit {
                    record: indexed_record(row)?,
                    part: RecordText {
                        location: Location::new(row.get::<_, String>(2)?)
                            .map_err(|error| invalid_column(2, error))?,
                        text: row.get(3)?,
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
    })
}

fn invalid_column(column: usize, error: crate::model::ModelError) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(error))
}
