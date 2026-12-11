# 0041: 書き出しは事実ごとの rdf:Statement と出典のノードにする

| 項目 | 内容 |
|---|---|
| 状態 | レビュー中（提案 1・3 の範囲。提案 2・4 と取り下げ済みの行の扱いは @philosopher の返事の後に別の記録で足す） |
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

## 帰結

提案層・確定層の型とグラフ、接続（`IdentityLink`。`owl:sameAs` は使わない）、取り下げ済みの行の扱いは、@philosopher の返事を受けて別の PR で足す。この記録の語彙名は、そのときに見直してよい。
