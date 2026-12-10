//! 原文のバイト列から、検索対象の文字列と記録内の位置を取り出す。

use std::collections::HashMap;
use std::error::Error;
use std::io::Cursor;
use std::path::Path;

use calamine::Reader;
use pdf_extract::{Document, PlainTextOutput, output_doc_page};

use crate::model::Location;

pub type ReaderError = Box<dyn Error + Send + Sync>;

#[derive(Debug, PartialEq, Eq)]
pub struct RecordText {
    pub location: Location,
    pub text: String,
}

pub trait RecordReader: Send + Sync {
    /// # Errors
    /// 原文を解釈できない場合。
    fn read(&self, body: &[u8]) -> Result<Vec<RecordText>, ReaderError>;
}

/// ASCII の大文字と小文字を区別せず、拡張子ごとに読み込みを差し替える。
pub struct RecordReaders {
    readers: HashMap<String, Box<dyn RecordReader>>,
}

impl Default for RecordReaders {
    fn default() -> Self {
        let mut readers = Self {
            readers: HashMap::new(),
        };
        for extension in ["txt", "text", "md", "markdown"] {
            readers.set(extension, Text);
        }
        readers.set("pdf", Pdf);
        for extension in ["xls", "xlsx", "xlsm", "xlsb", "ods"] {
            readers.set(extension, Spreadsheet);
        }
        readers
    }
}

impl RecordReaders {
    /// 拡張子は先頭のドットを省いて指定する。
    pub fn set(&mut self, extension: &str, reader: impl RecordReader + 'static) {
        self.readers
            .insert(extension.to_ascii_lowercase(), Box::new(reader));
    }

    #[must_use]
    pub fn reader_for(&self, path: &Path) -> Option<&dyn RecordReader> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        self.readers.get(&extension).map(Box::as_ref)
    }
}

struct Text;

impl RecordReader for Text {
    fn read(&self, body: &[u8]) -> Result<Vec<RecordText>, ReaderError> {
        let text = std::str::from_utf8(body)?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        text.lines()
            .enumerate()
            .map(|(index, line)| {
                Ok(RecordText {
                    location: Location::new(format!("L{}", index + 1))?,
                    text: line.to_owned(),
                })
            })
            .collect()
    }
}

struct Pdf;

impl RecordReader for Pdf {
    fn read(&self, body: &[u8]) -> Result<Vec<RecordText>, ReaderError> {
        // pdf-extract は未対応の PDF の内容によってパニックすることがある。
        std::panic::catch_unwind(|| read_pdf(body))
            .map_err(|_| "PDF のテキスト抽出に失敗しました")?
    }
}

fn read_pdf(body: &[u8]) -> Result<Vec<RecordText>, ReaderError> {
    let mut document = Document::load_mem(body)?;
    if document.is_encrypted() {
        document.decrypt("")?;
    }
    document
        .get_pages()
        .into_keys()
        .map(|page| {
            let mut text = String::new();
            output_doc_page(&document, &mut PlainTextOutput::new(&mut text), page)?;
            Ok(RecordText {
                location: Location::new(format!("p.{page}"))?,
                text,
            })
        })
        .collect()
}

struct Spreadsheet;

impl RecordReader for Spreadsheet {
    fn read(&self, body: &[u8]) -> Result<Vec<RecordText>, ReaderError> {
        let mut workbook = calamine::open_workbook_auto_from_rs(Cursor::new(body))?;
        let mut parts = Vec::new();
        for sheet in workbook.sheet_names() {
            let range = workbook.worksheet_range(&sheet)?;
            if let Some((first_row, first_column)) = range.start() {
                for (row, column, value) in range.used_cells() {
                    let row = first_row as usize + row + 1;
                    let column = first_column as usize + column + 1;
                    parts.push(RecordText {
                        location: Location::new(format!(
                            "'{0}'!R{row}C{column}",
                            sheet.replace('\'', "''")
                        ))?,
                        text: value.to_string(),
                    });
                }
            }
        }
        Ok(parts)
    }
}
