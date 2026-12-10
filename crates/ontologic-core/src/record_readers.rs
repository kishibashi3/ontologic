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
        // 巻き戻し可能なパニックをエラーに変換する。スタックオーバーフローやメモリ枯渇によるプロセスの停止は防げない。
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_reads_bom_and_crlf_with_line_positions() {
        let parts = Text.read("\u{feff}first\r\nsecond\r\n".as_bytes()).unwrap();
        assert_eq!(
            parts,
            [
                RecordText {
                    location: Location::new("L1").unwrap(),
                    text: "first".to_owned(),
                },
                RecordText {
                    location: Location::new("L2").unwrap(),
                    text: "second".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn text_accepts_empty_input_and_rejects_invalid_utf8() {
        assert!(Text.read(b"").unwrap().is_empty());
        assert!(Text.read(&[0xff]).is_err());
    }

    #[test]
    fn reader_lookup_ignores_ascii_case_and_supports_replacement() {
        let mut readers = RecordReaders::default();
        let path = Path::new("FOO.PDF");
        assert!(
            readers
                .reader_for(path)
                .unwrap()
                .read(b"plain text")
                .is_err()
        );
        assert!(readers.reader_for(Path::new("README")).is_none());
        assert!(readers.reader_for(Path::new("record.unknown")).is_none());

        readers.set("PdF", Text);
        let parts = readers
            .reader_for(path)
            .unwrap()
            .read(b"plain text")
            .unwrap();
        assert_eq!(parts[0].text, "plain text");
    }

    #[test]
    fn spreadsheet_preserves_cell_positions_and_escapes_sheet_names() {
        let fixture = include_bytes!("../tests/fixtures/record-offset.xlsx");
        let parts = Spreadsheet.read(fixture).unwrap();
        assert_eq!(
            parts,
            [
                RecordText {
                    location: Location::new("'O''Brien'!R3C4").unwrap(),
                    text: "First".to_owned(),
                },
                RecordText {
                    location: Location::new("'O''Brien'!R5C6").unwrap(),
                    text: "Second".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn pdf_returns_text_with_page_position() {
        let fixture = include_bytes!("../tests/fixtures/record-page.pdf");
        let parts = Pdf.read(fixture).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].location, Location::new("p.1").unwrap());
        assert_eq!(parts[0].text.trim(), "First page");
    }

    #[test]
    fn pdf_rejects_invalid_bytes() {
        assert!(Pdf.read(b"not a PDF").is_err());
    }
}
