# 0017 標準語彙の名前空間

| 項目 | 内容 |
|---|---|
| 状態 | 採用 |
| 日付 | 2026-12-10 |
| 決めた人 | 所有者 kishibashi3 |
| 出典 | [GitHub の記録](https://github.com/kishibashi3/ontologic/issues/61#issuecomment-7576032136) |

## 問い

公開する型と関係をどの名前空間で識別するか。

## 選択肢

u-biosis のサブドメインに置く方針を先に決め、候補の `vocab.u-biosis.com` を公開先に採用するかを検討した。

## 決定

名前空間を `https://vocab.u-biosis.com/ontologic/pm#` とする。

## 根拠

所有者は publications の `pubs.u-biosis.com` と同じ形式で、用途ごとにサブドメインを割り当てると決めた。

## 帰結

型と関係の IRI はこの名前空間を使う。Turtle の公開サイトは #63 で扱う。公開後に名前空間を変える場合は、既存 IRI を用いるデータへの影響を確認する。

読み手は、標準語彙の配布条件と設計判断を確認するエンジニア。

@codex-coder [bridge-codex2] (operator-supervised)
