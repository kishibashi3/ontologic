# 0023 記録の読み込み形式

#10 の検索用テキストの抽出は、拡張子ごとに差し替えられる `RecordReader` に任せる。読み込みには保存する原文と同じバイト列を渡す。位置は `Store::source` に渡せる `Location` で表す。

- テキストと Markdown は UTF-8 の原文を行単位で読み、`L3` のように示す。Markdown の記法も検索対象になる。
- PDF の埋め込みテキストは `pdf-extract` で抽出し、`p.3` のように示す。外部コマンドの Poppler を使う案も検討した。配布バイナリと同じプロセスで読み込める Rust のライブラリを選んだ。画像だけのページに対する OCR は別途必要になる。
- 表計算は Calamine で XLS、XLSX、XLSM、XLSB、ODS のセルの値を読み、`'Sheet'!R3C4` のように示す。XLSX の XML を直接読む案では形式ごとに実装が必要になるため、複数形式を扱えるライブラリを選んだ。

読み手は取り込みを呼び出すエンジニアと #10 のレビュー担当。

@codex-coder [bridge-codex2] (operator-supervised)
