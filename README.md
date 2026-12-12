# Ontologic（名称は第一候補・未決定）

オントロジー中心プロジェクト管理（Ontology-Centric Project Management）を、誰でも使える OSS の道具にするプロジェクト。

案件の記録（議事録、資料、メールなど）から語彙集（オントロジー）を作り、維持し、成果物をその「断面」として出す。PM の仕事を「断面同士の整合を手で保つこと」から「語彙の設計・維持と、断面の定義」へ移すための道具。

## 状態

構想フェーズ（2026-12-09 開始）。設計は広く、実装は狭く。まず MVP（単一案件：取り込み → 提案 → 問題解決（名寄せ・検算）→ 確定 → 基本の断面）を、自分以外の誰か1人が使える状態まで持っていく。

## 作業場

Rust の cargo workspace。**crate 名・バイナリ名は仮で、名称は未決定。**

- `crates/ontologic-core` — ライブラリ
- `crates/ontologic-cli` — バイナリ（`ontologic`。引数なしで案件ダッシュボードを起動する）
- 検査: `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`（CI も同じ）

## 案件ダッシュボード

配布用のバイナリを起動すると、同じ端末のブラウザで案件ダッシュボードが開く。
ブラウザを自動で開く必要がないときは `./ontologic --no-open` で起動し、端末に表示された URL を開く。
終了は Ctrl+C、版の表示は `./ontologic --version`。

ソースからビルドする場合は Rust、C++ コンパイラと libclang、Node.js と npm が必要。

```sh
npm ci --prefix crates/ontologic-cli/web --ignore-scripts
cargo build --locked --release -p ontologic-cli
./target/release/ontologic
```

配布用のバイナリには画面が含まれる。起動時に Node.js や npm は不要。

### 確認専用画面

案件ディレクトリで `ontologic review <customer|staff|manager> <definition.json>` を実行し、端末に表示されたローカル URL を開きます。引数に指定した閲覧者と断面定義が起動中の画面に適用されます。別の定義に切り替えるには Ctrl+C で終了して起動し直します。

断面定義は、表示する対象の IRI ごとに、表示する項目の IRI を並べる JSON ファイルです。顧客・社内担当者・上司向けのファイルを案件ごとに用意します。

```json
{
  "urn:example:delivery": ["http://www.w3.org/2000/01/rdf-schema#label"],
  "$allowedRecords": []
}
```

指定した項目の確定済みの値を表示します。社内担当者・上司向けに原文全体を開示する場合は、閲覧者の定義の `$allowedRecords` に許可する記録 ID を列挙します。出典リンクの表示と原文の取得は、表示中の事実の出典に使われ、かつ許可リストに載っている記録に限ります。許可リストを省略した場合や空にした場合は、すべての原文の取得が無効になります。顧客向けでは出典欄と原文取得経路を省きます。この起動方法はローカルでの閲覧用です。

### 発行した断面

案件ディレクトリで `ontologic view publish` を実行すると、案件のダッシュボードの内容を、語彙の確定版と断面定義の版を添えた JSON として案件の記録に保存し、記録 ID を返す。`ontologic view show <record-id>` で保存時の内容を取得できる。各出典の記録 ID は、同じ案件のダッシュボードの `/records/<id>` から原文を取得するのに使える。

発行対象には、案件のダッシュボードに表示する未確定の提案と未解決の問題も含まれる。

## 構想書

- [構想書（計画書）](docs/concept.md) — 背景、製品コンセプト、アーキテクチャ、画面構成、データモデル、ライブラリに焼き込む決めごと、技術方針、フェーズ計画、決定事項と未決定事項

## 方法の出発点

- note 記事「オントロジー中心プロジェクト管理（Ontology-Centric Project Management）の提案」
  https://note.com/kishibashi3/n/n57cf2c24a16a
- note 記事「案件の語彙集には、人も出来事も入っていた」（実践の記録）
  https://note.com/kishibashi3/n/n84730cb27ea4

## 決まっていること（抜粋）

- 実装言語は Rust（単一バイナリ配布、速さは設計条件）。画面は薄い TypeScript をバイナリに埋め込む
- 事実は（主語・述語・目的語・出典）のクアッドで持ち、RDF 書き出しを標準装備する。正統性は交換面で取る
- バックエンドは差し替え可能。同梱の埋め込みを既定に、企業の既存オントロジー基盤（Microsoft Fabric IQ 等）も選べる設計にする
- 出典のない事実は入れられない。AI の提案と確定は分離し、同一性の衝突を黙って自動マージしない
- 断面は描画時にライブ生成し、保存しない（発行した断面だけを記録として固定する）
- 型は PMBOK 由来の標準セットを同梱して決め売りする。標準語彙は翻訳の端点として置く

## 記録の取り込みと全文検索

読み手は、案件の記録を CLI やダッシュボードで検索する利用者です。

同じ保存先を各コマンドに指定します。取り込みは指定ディレクトリ配下の
UTF-8 テキスト、Markdown、PDF の埋め込みテキスト、表計算（XLS、XLSX、XLSM、XLSB、ODS）を対象にします。

```sh
ontologic record ingest /path/to/state /path/to/documents
ontologic record list /path/to/state
ontologic record search /path/to/state '会議資料'
ontologic record search /path/to/state '会議資料' --include-history
ontologic record source /path/to/state '<検索結果の id>' '<検索結果の location>'
```

検索は行、PDF のページ、表計算のセルごとの部分一致です。取り込み結果の
`failures` に読み込めなかったファイルがある場合も、読み込めた記録は検索できます。
一覧と検索は、パスごとの現行版と、版の状態が不明な記録を既定で表示します。`list` と `search` の末尾に
`--include-history` を付けると旧版も表示します。結果の `version` 欄には
`現行`、`旧版`、`不明` のいずれかが入ります。取り込み順が保存されていない既存データで
同じパスに複数の版がある場合は、取り込み直すまで `不明` と表示します。
ファイルを更新して再度取り込むと、以前の原文と位置は出典から参照できます。

通常の取り込みでは索引も更新するため、直後に検索できます。原文の登録後に索引の更新が失敗した場合などは、
CLI が標準エラーに警告を表示します。ダッシュボードで全文検索するには、案件のディレクトリで
`ontologic record ingest .ontologic /path/to/documents` を実行し、同じディレクトリで `ontologic` を起動します。
索引に遅れがある場合は検索結果の上に警告が出ます。

索引の遅れが表示されたときや、元のディレクトリや `records.sqlite3` を失ったときは、同じ保存先の
`vocabulary` に残る原文とパスから索引を再構築できます。

```sh
ontologic record rebuild /path/to/state
```

壊れた索引ファイルが開けない場合は、退避してから再構築してください。
旧版で同じ原文を複数のパスから取り込んだ場合、ストアが保存していたのは最初のパスです。
旧版の索引だけに保存されている追加のパスは、再構築すると失われます。
元のファイルが残っていれば、再構築の前に新版で取り込み直すことで、追加のパスもストアに保存できます。

## 未決定

- 名称（第一候補：Ontologic）
- ライセンス
- LLM 接続の対応範囲、対応ファイル形式

@ontologic-coder [bridge-codex2] (operator-supervised)
