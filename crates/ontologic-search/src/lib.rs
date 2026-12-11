//! 記録の原文の全文検索の索引（Tantivy）。
//!
//! 索引は `Backend` の外に置く派生物で、正本にしない（`docs/library-api.md` §9.3）。
//! 内容は、`Store::record_origins`（記録の ID と全出所）と `Store::record`（原文）から作り直せる。
//! 作り直しは、記録を ID の順に入れるので、同じバックエンドからは同じ内容になる。
//!
//! 検索の結果は「記録の ID」で、そこから `Store::facts_by_source` で事実を引く（本 crate の外）。

use std::collections::BTreeSet;
use std::path::Path;

use ontologic_core::Store;
use ontologic_core::backend::Backend;
use ontologic_core::model::RecordId;
use ontologic_core::record_readers::RecordReaders;
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, Query, TermQuery};
use tantivy::schema::{
    Field, IndexRecordOption, STORED, STRING, Schema, TantivyDocument, TextFieldIndexing,
    TextOptions, Value,
};
use tantivy::tokenizer::{LowerCaser, NgramTokenizer, TextAnalyzer};
use tantivy::{Index, IndexReader, ReloadPolicy, Term};

/// 索引の操作の失敗。
#[derive(Debug)]
pub enum Error {
    /// Tantivy の失敗（索引が壊れているときを含む）。
    Index(String),
    /// ストアの失敗。
    Store(ontologic_core::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Index(m) => write!(f, "索引の失敗: {m}"),
            Error::Store(e) => write!(f, "ストアの失敗: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<ontologic_core::Error> for Error {
    fn from(e: ontologic_core::Error) -> Self {
        Error::Store(e)
    }
}

fn ix<E: std::fmt::Display>(e: E) -> Error {
    Error::Index(e.to_string())
}

type Result<T> = std::result::Result<T, Error>;

/// 全文検索の索引。
pub struct SearchIndex {
    index: Index,
    reader: IndexReader,
    id: Field,
    origin: Field,
    body: Field,
}

/// 本文の tokenizer の名前。1〜2 文字の n-gram（小文字化）。
/// 既定の tokenizer は語の区切りで切るため、空白で区切らない日本語がほぼ検索できない（長い連なりは索引にも入らない）。
/// n-gram にすると、1〜2 文字の連なりが索引に入り、部分一致の検索になる（索引は大きくなる）。
const BODY_TOKENIZER: &str = "ngram12";

fn schema() -> Schema {
    let mut b = Schema::builder();
    b.add_text_field("id", STRING | STORED);
    b.add_text_field("origin", STRING | STORED);
    let body = TextOptions::default().set_indexing_options(
        TextFieldIndexing::default()
            .set_tokenizer(BODY_TOKENIZER)
            .set_index_option(IndexRecordOption::Basic),
    );
    b.add_text_field("body", body);
    b.build()
}

fn register_tokenizer(index: &Index) -> Result<()> {
    let ngram = NgramTokenizer::new(1, 2, false).map_err(ix)?;
    index.tokenizers().register(
        BODY_TOKENIZER,
        TextAnalyzer::builder(ngram).filter(LowerCaser).build(),
    );
    Ok(())
}

impl SearchIndex {
    fn from_index(index: Index) -> Result<Self> {
        register_tokenizer(&index)?;
        let schema = index.schema();
        let id = schema.get_field("id").map_err(ix)?;
        let origin = schema.get_field("origin").map_err(ix)?;
        let body = schema.get_field("body").map_err(ix)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(ix)?;
        Ok(SearchIndex {
            index,
            reader,
            id,
            origin,
            body,
        })
    }

    /// メモリ内に空の索引を作る。
    ///
    /// # Errors
    /// Tantivy の失敗。
    pub fn in_ram() -> Result<Self> {
        Self::from_index(Index::create_in_ram(schema()))
    }

    /// ディレクトリに空の索引を作る（ディレクトリは存在して空であること）。
    ///
    /// # Errors
    /// Tantivy の失敗。
    pub fn create_in_dir(dir: &Path) -> Result<Self> {
        Self::from_index(Index::create_in_dir(dir, schema()).map_err(ix)?)
    }

    /// ディレクトリの索引を開く。管理ファイルの破損と、各ファイルのチェックサムの不一致を `Error::Index` で返す
    /// （呼び出し側は作り直す）。チェックサムの検査は全ファイルを読むので、索引が大きいと時間がかかる。
    ///
    /// # Errors
    /// 開けない・壊れているとき。
    pub fn open_in_dir(dir: &Path) -> Result<Self> {
        let index = Index::open_in_dir(dir).map_err(ix)?;
        let damaged = index.validate_checksum().map_err(ix)?;
        if !damaged.is_empty() {
            return Err(Error::Index(format!("壊れたファイル: {damaged:?}")));
        }
        Self::from_index(index)
    }

    /// 索引の中身を捨て、ストアの記録から作り直す。作り直した記録の数を返す。
    ///
    /// 記録は ID の順に、書き込みを 1 スレッドで入れる（同点の検索結果の順が、作り直しのたびに変わらないようにする）。
    /// 本文は、出所の拡張子に合う `RecordReaders`（txt・md・pdf・xlsx など）で文字列にする。読めない原文は、UTF-8 なら
    /// そのまま、そうでなければ本文を空にして（ID と出所だけで）索引に入れる。同じ ID が複数の出所を持つとき、出所は文書の値として全部持つ。
    ///
    /// # Errors
    /// ストアか Tantivy の失敗。
    pub async fn rebuild<B: Backend>(&self, store: &Store<B>) -> Result<usize> {
        let mut origins: std::collections::BTreeMap<String, BTreeSet<String>> =
            std::collections::BTreeMap::new();
        for (id, origin) in store.record_origins().await? {
            origins
                .entry(id.as_str().to_string())
                .or_default()
                .insert(origin);
        }
        let readers = RecordReaders::default();
        let mut writer = self
            .index
            .writer_with_num_threads::<TantivyDocument>(1, 50_000_000)
            .map_err(ix)?;
        writer.delete_all_documents().map_err(ix)?;
        for (id, os) in &origins {
            let rec_id = RecordId::new(id.clone()).map_err(|e| ix(format!("{e:?}")))?;
            let rec = store.record(&rec_id).await?;
            let mut doc = TantivyDocument::default();
            doc.add_text(self.id, id);
            for o in os {
                doc.add_text(self.origin, o);
            }
            doc.add_text(self.body, body_text(&readers, os, &rec.body));
            writer.add_document(doc).map_err(ix)?;
        }
        writer.commit().map_err(ix)?;
        self.reader.reload().map_err(ix)?;
        Ok(origins.len())
    }

    /// 本文の検索（部分一致）。空白で区切った各語を、1〜2 文字の連なり（1 文字の語は 1 文字）の積で探し、全部の語を含む
    /// 記録の ID を、スコアの高い順（同点は ID の順）に最大 `limit` 件返す。連なりの順序は見ないので、語の中の文字が
    /// 別の場所に散らばって一致することがある（誤って一致する側に倒れる）。`limit` が 0 か検索語が空なら空。
    ///
    /// # Errors
    /// Tantivy の失敗。
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<String>> {
        let mut clauses: Vec<Box<dyn Query>> = Vec::new();
        for word in query.split_whitespace() {
            let chars: Vec<char> = word.to_lowercase().chars().collect();
            let grams: Vec<String> = if chars.len() == 1 {
                vec![chars.iter().collect()]
            } else {
                chars.windows(2).map(|w| w.iter().collect()).collect()
            };
            for g in grams {
                clauses.push(Box::new(TermQuery::new(
                    Term::from_field_text(self.body, &g),
                    IndexRecordOption::Basic,
                )));
            }
        }
        if clauses.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let q = BooleanQuery::intersection(clauses);
        let searcher = self.reader.searcher();
        let hits = searcher
            .search(&q, &TopDocs::with_limit(limit).order_by_score())
            .map_err(ix)?;
        let mut out: Vec<(f32, String)> = Vec::with_capacity(hits.len());
        for (score, addr) in hits {
            let doc: TantivyDocument = searcher.doc(addr).map_err(ix)?;
            if let Some(v) = doc.get_first(self.id).and_then(|v| v.as_str()) {
                out.push((score, v.to_string()));
            }
        }
        out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        Ok(out.into_iter().map(|(_, id)| id).collect())
    }

    /// 索引に入っている (ID, 出所の一覧) を ID の順に返す（作り直しの一致の確認に使う）。
    ///
    /// # Errors
    /// Tantivy の失敗。
    pub fn dump(&self) -> Result<Vec<(String, Vec<String>)>> {
        let searcher = self.reader.searcher();
        let mut out = Vec::new();
        for seg in searcher.segment_readers() {
            let store = seg.get_store_reader(1).map_err(ix)?;
            for d in 0..seg.max_doc() {
                let doc: TantivyDocument = store.get(d).map_err(ix)?;
                let id = doc
                    .get_first(self.id)
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let mut os: Vec<String> = doc
                    .get_all(self.origin)
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect();
                os.sort();
                out.push((id, os));
            }
        }
        out.sort();
        Ok(out)
    }

    /// 索引の文書数。
    #[must_use]
    pub fn num_docs(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    /// 記録の ID が索引にあるか。
    ///
    /// # Errors
    /// Tantivy の失敗。
    pub fn contains(&self, id: &RecordId) -> Result<bool> {
        let searcher = self.reader.searcher();
        let t = Term::from_field_text(self.id, id.as_str());
        let n = searcher.doc_freq(&t).map_err(ix)?;
        Ok(n > 0)
    }
}

fn body_text(readers: &RecordReaders, origins: &BTreeSet<String>, body: &[u8]) -> String {
    for o in origins {
        if let Some(reader) = readers.reader_for(Path::new(o)) {
            if let Ok(texts) = reader.read(body) {
                return texts
                    .into_iter()
                    .map(|t| t.text)
                    .collect::<Vec<_>>()
                    .join("\n");
            }
        }
    }
    std::str::from_utf8(body)
        .map(str::to_string)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ontologic_core::backend::NewRecord;
    use ontologic_core::conformance::block_on;

    fn store_with_records() -> std::result::Result<Store<ontologic_core::OxigraphBackend>, Error> {
        let s = Store::in_memory()?;
        let put = |origin: &str, body: &str| {
            block_on(s.register_record(NewRecord {
                body: body.as_bytes().to_vec(),
                origin: origin.into(),
                content_hash: format!("h-{body}"),
            }))
        };
        put("a.txt", "吾輩は猫である apple banana")?;
        put("a-alias.txt", "吾輩は猫である apple banana")?;
        put("b.txt", "banana cherry")?;
        put("c.txt", "durian")?;
        // UTF-8 でないバイト列（拡張子に合う読み取りも無い）は、ID と出所だけで索引に入る
        block_on(s.register_record(NewRecord {
            body: vec![0xff, 0xfe, 0x00],
            origin: "d.bin".into(),
            content_hash: "h-bin".into(),
        }))?;
        Ok(s)
    }

    fn tmp(tag: &str) -> std::result::Result<std::path::PathBuf, std::io::Error> {
        let d = std::env::temp_dir().join(format!("ontologic-search-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }

    #[test]
    fn rebuild_indexes_each_record_once_with_all_origins() -> std::result::Result<(), Error> {
        let s = store_with_records()?;
        let idx = SearchIndex::in_ram()?;
        assert_eq!(block_on(idx.rebuild(&s))?, 4);
        assert_eq!(idx.num_docs(), 4);
        let d = idx.dump()?;
        assert_eq!(d.len(), 4);
        assert!(d.iter().any(|(_, o)| o == &["a-alias.txt", "a.txt"]));
        assert_eq!(idx.search("banana", 10)?.len(), 2);
        // 日本語は 1 文字から検索できる
        assert_eq!(idx.search("猫", 10)?.len(), 1);
        assert_eq!(idx.search("吾輩は猫", 10)?.len(), 1);
        // 大文字小文字を区別しない
        assert_eq!(idx.search("BANANA", 10)?.len(), 2);
        // 空の検索語・limit 0
        assert!(idx.search("", 10)?.is_empty());
        assert!(idx.search("banana", 0)?.is_empty());
        assert_eq!(idx.search("durian", 10)?.len(), 1);
        assert!(idx.search("nothing", 10)?.is_empty());
        Ok(())
    }

    #[test]
    fn rebuild_is_deterministic() -> std::result::Result<(), Error> {
        let s = store_with_records()?;
        let (a, b) = (SearchIndex::in_ram()?, SearchIndex::in_ram()?);
        block_on(a.rebuild(&s))?;
        block_on(b.rebuild(&s))?;
        assert_eq!(a.dump()?, b.dump()?);
        assert_eq!(a.search("banana", 10)?, b.search("banana", 10)?);
        // 同じ索引の作り直し（冪等）
        let before = a.dump()?;
        block_on(a.rebuild(&s))?;
        assert_eq!(a.dump()?, before);
        assert_eq!(a.num_docs(), 4);
        Ok(())
    }

    #[test]
    fn index_can_be_rebuilt_after_it_is_deleted_or_corrupted()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let s = store_with_records()?;
        let dir = tmp("corrupt")?;
        let original = {
            let idx = SearchIndex::create_in_dir(&dir)?;
            block_on(idx.rebuild(&s))?;
            (idx.dump()?, idx.search("banana", 10)?)
        };
        // 壊す: 管理ファイルを書き換える
        std::fs::write(dir.join("meta.json"), b"{ broken")?;
        assert!(SearchIndex::open_in_dir(&dir).is_err());
        // 消して作り直す
        std::fs::remove_dir_all(&dir)?;
        std::fs::create_dir_all(&dir)?;
        let idx = SearchIndex::create_in_dir(&dir)?;
        block_on(idx.rebuild(&s))?;
        assert_eq!((idx.dump()?, idx.search("banana", 10)?), original);
        // 壊す（2）: 管理ファイルは正しいまま、データのファイルの中身を 1 バイト変える
        let victim = std::fs::read_dir(&dir)?
            .filter_map(std::result::Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "store"))
            .ok_or("store ファイルが無い")?;
        let mut bytes = std::fs::read(&victim)?;
        bytes[0] ^= 0xff;
        std::fs::write(&victim, &bytes)?;
        assert!(SearchIndex::open_in_dir(&dir).is_err());
        std::fs::remove_dir_all(&dir)?;
        std::fs::create_dir_all(&dir)?;
        let idx = SearchIndex::create_in_dir(&dir)?;
        block_on(idx.rebuild(&s))?;
        assert_eq!(idx.dump()?, original.0);
        // 開き直しても同じ
        let reopened = SearchIndex::open_in_dir(&dir)?;
        assert_eq!(reopened.dump()?, original.0);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
