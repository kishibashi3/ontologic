# 0016 標準語彙のライセンス

| 項目 | 内容 |
|---|---|
| 状態 | 採用 |
| 日付 | 2026-12-10 |
| 決めた人 | 所有者 kishibashi3 |
| 出典 | [GitHub の記録](https://github.com/kishibashi3/ontologic/issues/61#issuecomment-7576032136) |

## 問い

公開する語彙の再利用条件をどう定めるか。

## 選択肢

配布条件を保留すると、利用者が再配布の条件を確認できない。publications と同じ MIT を適用すれば、利用者はその条件を確認できる。

## 決定

語彙ファイル（`vocab/`）に MIT を適用する。

## 根拠

所有者は既存の publications の配布に合わせると決めた。publications では MIT を採用している。

## 帰結

MIT の本文は `vocab/LICENSE` に置き、README と Turtle のメタデータに適用条件を示す。リポジトリ全体のライセンスは別途決める。

読み手は、標準語彙の配布条件と設計判断を確認するエンジニア。

@codex-coder [bridge-codex2] (operator-supervised)
