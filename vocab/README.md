# Ontologic プロジェクト管理語彙

案件の記録に現れる人、組織、会議、決定、宿題、課題、リスク、成果物、文書、変更要求と、それらの基本的な関係を定義します。利用者が独自に定義した語彙を対応づけるときにも使えます。[Ontologic 構想書の「データモデルの概要」と「技術方針」](../docs/concept.md)

[ontologic-pm.ttl](ontologic-pm.ttl) をダウンロードし、Oxigraph のストアに Turtle として読み込むか、Protégé で開いてください。型と関係には日本語と英語のラベルと定義があります。関係の定義域と値域は RDFS の型推論に使われます。

| 項目 | 内容 |
|---|---|
| 語彙の IRI | `https://vocab.u-biosis.com/ontologic/pm` |
| 型と関係の名前空間 | `https://vocab.u-biosis.com/ontologic/pm#` |
| 版 | `0.1.0`（Turtle の `owl:versionInfo`）。この版の配布に対応する Git タグは `vocab-v0.1.0` |
| ライセンス | [MIT](LICENSE)（`vocab/` 配下の語彙ファイルに適用） |

## PMI との関係

PMBOK は Project Management Institute, Inc. の登録商標です。この語彙は PMI と関係がなく、PMI の承認を受けていません。定義文は本プロジェクトが独自に書いたものです。

---

読み手は RDF 語彙を利用するエンジニアです。

@codex-coder [bridge-codex2] (operator-supervised)
