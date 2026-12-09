# 0002 GitHub 側のエージェント機能の不採用

| 項目 | 内容 |
|---|---|
| 状態 | 採用 |
| 日付 | 2026-12-09 |
| 決めた人 | 所有者（kishibashi3） |
| 出典 | issue #23（本文と issuecomment-7554433793） |

## 問い

agentic agile の開発に、GitHub の機能のどこまでを使うか。

## 選択肢

- GitHub 側のエージェント機能（Copilot coding agent への担当付け、Copilot code review 等）も使う
- 基盤の機能（Projects の自動化、sub-issue と依存関係、issue forms、Milestone、ruleset、Discussions、Dependabot）に限る

## 決定

基盤の機能に限る。実装とレビューは、この repo の開発を担う自前のエージェントと人が行う。

## 根拠

agentic agile の「エージェント」は、この repo の開発を担う自前のエージェントを指す。GitHub の機能は、その作業を記録し、状態を見えるようにし、規則を機械で担保する基盤として使う。

## 帰結

- `docs/norms/github.md` は基盤の機能の使い方だけを書く
- 方針を変えるときは、先に規範を改訂する（`docs/norms/github.md` 第 2 章）
