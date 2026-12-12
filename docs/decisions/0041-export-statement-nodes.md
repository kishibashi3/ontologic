# 0041: 書き出しは事実ごとの rdf:Statement と出典のノードにする

| 項目 | 内容 |
|---|---|
| 状態 | レビュー中（提案 1〜4 と取り下げ済みの行の扱いを含む。@philosopher の返事 issuecomment-7632456797・planner の確定 反映済み） |
| 日付 | 2026-12-11 |
| 提案 | @ontologic-coder |
| 出典 | [issue #22](https://github.com/kishibashi3/ontologic/issues/22)（2026-12-11「範囲の直し」と「書き出しの形の提案」、planner の判断）、[決定の記録 0022](0022-vocab-store-implementation.md)、[決定の記録 0039](0039-row-node-storage.md)、構想書 §8・§10 |

## 問い

語彙を Turtle・JSON-LD に書き出すとき、事実の出典を失わず、出典のない裸の事実を出さない形を何にするか。

## 選択肢

- 断定の三つ組をそのまま出す。単一グラフの形式（Turtle・JSON-LD）では出典が落ちる。
- RDF-star の reifier を使う。採らない（0022。JSON-LD の書き出しも未対応）。
- 事実ごとに標準の `rdf:Statement` を作り、出典のノードを付ける。

## 決定

- 各行を `urn:ontologic:e:row:<id>` のノードにし、`rdf:Statement`（`rdf:subject`・`rdf:predicate`・`rdf:object`）として書く。`rdf:Statement` は主張を断定しない
- 出典は `export#source` のノードで持つ。このノードに `export#record`・`export#location` を付ける。導入版・取り下げ版・変更の ID は `export#introduced`・`export#retracted`・`export#change`。語彙の名前空間は `urn:ontologic:export#`（利用者の述語と衝突しない）
- Turtle・JSON-LD（単一グラフ）には断定の三つ組を入れない。TriG・N-Quads は、従来どおり出典ごとのグラフに断定の三つ組も併せて出す
- 「記録なし」は目的語に `export#NoRecord`（型 `export#NoRecordMarker`）を置く。空リテラル・省略と区別できる
- `ExportFormat::Turtle` を足す

## 根拠

構想書 §8 第 3 項（出典のない事実は入れられない）を形式の側で守るため、断定を出さない `rdf:Statement` を使う。事実ごとに出典を持つ点は #4 の決定のとおり。

- 層は型で区別する: 確定層の行は `ConfirmedFact`、提案層（`Open` だけ）は `ProposedFact`・`ProposedRetraction`・`ProposedIdentityClaim`・`ProposedIdentityRevoke`、`ChangeType` の入れ物の `c:<k>` は `ProposedTypeChange`。提案層のノードは `urn:ontologic:e:proposal:<N>/c:<k>` で、確定層の `row:<id>` と別。`proposal`・`proposedBy`・`proposalState` を付ける。TriG・N-Quads は名前つきグラフ `urn:ontologic:layer:confirmed`・`layer:proposed` にも分ける。提案層は断定の三つ組をどの形式にも出さない
- `ConfirmedFact owl:disjointWith ProposedFact` を宣言する（型の排他だけで、同一性を導かない）
- 接続は `IdentityLink`（`a`・`b`・`basis`・`introduced`・`revoked`）。`owl:sameAs`・`owl:FunctionalProperty`・`owl:InverseFunctionalProperty`・`owl:hasKey` は出さない。提案の段階の `ClaimIdentity` は接続にしない
- 版を指定しない書き出しは、取り下げ済みの行と取り消した接続を含めない。文書のノード `urn:ontologic:e:export` に `asOfVersion` を書く。版を指定した書き出しと履歴には提案層を出さない（提案は版を持たない）
- 履歴の入口 `export_history` は、取り下げ済みの行（`retracted` つき）と取り消した接続（`revoked` つき）を含み、どの行も断定しない（`includesHistory true`）

## 帰結

衝突の書き出しは #218。Turtle を層ごとのファイルに分ける入口（`export_layer`）は作らない（型で区別でき、履歴の入口で足りる）。
