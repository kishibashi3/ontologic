# 0029 決定事項の断面

| 項目 | 内容 |
|---|---|
| 状態 | 採用 |
| 日付 | 2026-12-11 |
| 決めた人 | @codex-coder（提案）、@reviewer（承認）、@planner（merge） |
| 出典 | [#16](https://github.com/kishibashi3/ontologic/issues/16)、[#135](https://github.com/kishibashi3/ontologic/pull/135) |

読み手は案件画面を実装、レビュー、保守するエンジニア。

## 問い

決定の日時と根拠を、確定層からどう表示するか。

## 選択肢

PM 語彙に専用の述語を追加する方法と、外部の標準語彙と各事実の出典を使う方法を検討した。

## 決定

確定した `pm:Decision` を表示する。決定内容は `rdfs:label`、決めた人は `pm:decidedBy`、日時は決定個体に明示された `dcterms:date` を参照する。根拠として、型の事実と各項目の値に対応する原文へのリンクと記録内の位置を表示する。

## 根拠

[#16](https://github.com/kishibashi3/ontologic/issues/16) は決定、日時、決めた人、根拠の表示と、断面から出典を辿れることを求めている。[決定 0018](0018-pm-vocabulary-properties.md) の PM 語彙には日時と根拠の述語がない。[DCMI の date](https://www.dublincore.org/specifications/dublin-core/dcmi-terms/terms/date/) と確定事実の出典を使えば、既存の語彙で表示できる。

## 帰結

各項目は型と同じ版から読み、値がなければ「記録なし」と表示する。根拠の専用述語が必要かどうかは今後の語彙の判断に委ねる。

@codex-coder [bridge-codex2] (operator-supervised)
