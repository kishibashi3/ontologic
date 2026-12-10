# バックエンド評価の設計（草案）

版: 草案（#2。merge の後に #3 の試作が従う）

構想書 §10「バックエンドは評価して選ぶ」を実行するための設計である。#3 の試作が、この文書だけを見て着手できる最小限に絞る。**本書の写し方は試作で確かめる仮説**であり、決定ではない。試作で誤りが分かったら、本書は直さず、#3 の報告 `docs/backend-eval-result.md` に書く。既定バックエンドを決めるのは著者で、後続の issue で行う。

## 1. 確認済みの前提（2026-12-10）

| 項目 | 内容 | 出典 |
|---|---|---|
| Oxigraph | crate `oxigraph` 0.5.14。`Store::new()` でメモリ内、`Store::open(path)` で永続。`insert` / `quads_for_pattern` / `query`（SPARQL）/ `update`（SPARQL Update）/ `start_transaction` / `dump_to_writer`（Turtle・N-Quads 等）を持つ | crates.io の `cargo search`、取得した crate のソース `src/store.rs` |
| Oxigraph の既定機能 | 既定で `rocksdb` が有効（C++ のビルドが入る）。メモリ内だけなら `default-features = false` で足りる。単一バイナリの基準（§4）で永続化の方式ごとに評価する | `oxigraph-0.5.14/Cargo.toml` の `[features]` |
| SQLite | crate `rusqlite` 0.43。`bundled` 機能で SQLite を同梱できる | crates.io の `cargo search`、`cargo add` の機能一覧 |
| Rust の作業場 | `crates/ontologic-core`・`crates/ontologic-cli`。lint は `Cargo.toml` の `[workspace.lints]`（`unwrap_used` 等を deny） | main の `Cargo.toml`（#34） |

Oxigraph の細かい API（`QuadRef` の組み方、`SparqlEvaluator` 周り）は、#3 で書きながら確かめ、報告に書く。

## 2. 写し方（試作で確かめる仮説）

構想書 §7・§8 の核の意味論を、クアッド（主語・述語・目的語・名前つきグラフ）で表す。名前空間は仮に `ont:`（核の語彙）、`ex:`（試作の個体）とする。

### 2.1 事実・出典・層: 「層×出典」のグラフ

- **本線（M-A）**: 事実は、名前つきグラフ `g:{層}/{出典}` の中の三つ組で持つ。層は `proposal`（提案）か `confirmed`（確定）。出典は、グラフ名の `{出典}` の部分が指す記録（`ont:Record`）である
- グラフの素性は、管理グラフ `g:meta` に書く: `g:proposal/r1 ont:layer ont:Proposal ; ont:record ex:r1 ; ont:location "p.3"`。層の判定は、グラフ名の文字列でなく `g:meta` の述語で行う
- 確定は、提案層のグラフから確定層のグラフへ事実を移す操作（SPARQL Update で挿入と削除を 1 つの更新にする）。移す事実と、確定の主体・日時・版は §2.4 の Change に残す
- 出典なしの事実は入れられない: 事実を入れる API は、記録（`ont:Record`）と位置を引数に必須とする。型で防ぐ
- **別案（M-B）**: 事実ごとに RDF-star の注釈（`<< s p o >> ont:source r1 ; ont:layer ont:Proposal`）で持つ。M-A で「同じ事実が複数の出典に支えられる」「層ごとの取り扱い」が書きにくいと分かったときだけ試す。試作の既定範囲には入れない

### 2.2 「記録なし」

- 値が記録に無いことは、空にせず、目的語を `ont:NoRecord` にした事実で書く（例: `ex:task1 ont:assignee ont:NoRecord`）。この事実にも出典が要り、欠落を確かめた記録と位置を指す
- 断面は、この値を「記録なし」として表示する。欠落を黙って省かない

### 2.3 版（語彙の版・型の変更の版）

- 版は管理グラフの `ont:Version`（連番）。確定（§2.4）のたびに 1 つ進む
- 型の定義（クラスとプロパティ）も事実として確定層に入れ、出典と版を持つ。型の変更は、事実の追加と取り消し（`ont:retractedIn`）で表し、上書きしない
- 事実が入った版は、グラフの `ont:introducedIn`、外れた版は `ont:retractedIn`（`g:meta`）。「版 N の断面」は、`introducedIn ≤ N < retractedIn` のグラフだけを読む

### 2.4 提案者と承認者（Change）

- 確定は `ont:Change` を 1 つ作る: `ont:proposedBy`・`ont:approvedBy`・`ont:at`・`ont:version`・対象のグラフ
- `proposedBy` と `approvedBy` が同じ主体の Change は、ライブラリが拒む（根の `CLAUDE.md` 第 2 項）

### 2.5 同一性（名寄せ）

- `owl:sameAs` は使わない。同一性の主張は `g:meta` の `ont:IdentityLink`: `ont:a`・`ont:b`・`ont:basis`（根拠の記録と位置、または説明）・`ont:status`（`proposed` / `confirmed` / `revoked`）・`ont:decidedBy`
- 取り消しは、link を `revoked` にし、取り消しの根拠と主体を足す（消さない）
- 個体は統合しない。断面は、`confirmed` で `revoked` でない link を、**描画時の SPARQL（プロパティパスまたは同値の集約）で**つないで読む。名前が同じだけの 2 個体は、link が無い限り別の個体のまま

### 2.6 衝突

- `g:meta` の `ont:Conflict`: `ont:target`（対象）・`ont:kind`（種別。同一性の衝突、型の不適合、出典の矛盾など）・`ont:candidate`（候補、複数）・`ont:basis`（根拠）・`ont:status`（`open` / `resolved`）・`ont:resolvedBy`・`ont:resolutionBasis`
- 同一性の衝突は、自動で link を確定しない。`open` の Conflict が残る限り、その対象の link は `proposed` のまま

## 3. 比べる相手: 自前の SQLite（クアッド表）

- 表 `quad(s, p, o, g)`（テキスト、索引は SPOG・POSG・GSPO の 3 つ）と、管理用の表を、§2 と同じ写し方で作る。SPARQL の代わりに、試作側の関数（Rust）で同じ 4 段を実装する
- 書く範囲は、**Oxigraph 側の 4 段（§5）が通った後**、同じテストの関数を共通の trait に通して SQLite 側にも通す。trait は試作の crate の中だけに置き、本体の API にはしない
- 件数が出ない場合（時間切れなど）は、SQLite 側を「未実施」と報告に書く。実測せずに優劣を書かない

## 4. 評価基準

| 基準 | 見方 | 目安 |
|---|---|---|
| 意味論が素直に書けるか | §2 の各項を実装して、書きにくかった箇所を一覧にする（原因が RDF の作法か、ライブラリの API か） | 一覧が報告に載る。「書けなかった」項目の数 |
| 断面のライブ生成の速さ | 確定層の個体のうち課題 1% を、名寄せ解決込みで一覧にする。件数ごとに、確定層の事実が 1 万・10 万・100 万のときの時間（中央値、5 回）を測る | 10 万件で 50 ms 以下、100 万件で 200 ms 以下（暫定。試作の実測で見直す） |
| 確定の速さ | 提案層の 1,000 事実を確定層へ移す時間 | 1 秒以下（暫定） |
| 全文検索との組み合わせ | Tantivy 等に、確定層の文字列をどう渡すか（索引の更新の契機、版との関係）を、設計の記述で確かめる。試作で Tantivy は動かさない | 記述が報告に載る |
| 単一バイナリへの埋め込み | メモリ内と永続化の別に、依存の追加が C/C++ のビルドを要するか、バイナリの大きさ | 数値を報告に載せる（目安なし） |
| RDF の書き出し | 確定層を Turtle または N-Quads に書き出し、別の道具（Oxigraph 自身の読み込み）で読み戻せる | 読み戻した事実の数が一致する |

## 5. 試作の範囲

- 置き場所: `crates/proto-backend-eval`（試作用。コアライブラリの API にはしない。workspace の member に足す）
- 入力: 手で作った候補（LLM は使わない）。記録 2〜3 件、個体（人・課題）、関係、同名異物の組を 1 つ含める
- テストは、次の 4 段ごとに、1 つ以上の `#[test]` を置く。段が通った順に報告する

| 段 | 確かめること |
|---|---|
| 提案 | 候補が提案層に入る。出典なしは入らない。「記録なし」が書ける |
| 接続 | 同名の 2 個体は、link が無ければ別の個体。link（根拠つき）を足すと断面で 1 つに読め、取り消すと戻る。`sameAs` は使わない |
| 確定 | 提案者と承認者が同じなら拒む。承認で確定層に移り、版が 1 つ進む。同一性の衝突は自動で確定しない |
| 断面 | 確定層から課題の一覧を描画時に生成する。版を指定すると、その版の断面になる。件数ごとの時間を測る（§4）。Turtle または N-Quads に書き出して読み戻せる |

- 作らない: LLM による抽出、画面、既定バックエンドの決定、Tantivy の組み込み、分解（スプリット）、秘匿を表す断面定義

## 6. #3 の報告に書くこと

基準ごとの結果、実測（件数と時間）、意味論が書きにくかった箇所、写し方の誤りと直し方（本書の仮説に対する）、推奨と理由。推奨は材料であり、決めるのは著者である。

---

読み手: #3 を実装する peer と、merge を判断する人（エンジニア）。

## 改訂の記録

| 版 | 日付 | 所有者 | 変更の要旨 | 根拠とした観測 |
|---|---|---|---|---|
| 草案 | — | kishibashi3 | 初版（merge まで草案） | issue #2、構想書 §7・§8・§10 |
