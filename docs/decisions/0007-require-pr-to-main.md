# 0007 main への変更の PR の必須化

| 項目 | 内容 |
|---|---|
| 状態 | 採用 |
| 日付 | 2026-12-09 |
| 決めた人 | 所有者（kishibashi3） |
| 出典 | issue #23（issuecomment-7555204150。所有者の決定を取り次いで記録したコメント） |

## 問い

main への直接の push を止め、main への変更をすべて PR で入れるか。所有者は構想書を main に直接 push してきた（f93240c・f92cbe1）。必須にすると、所有者の操作も PR 経由になる。

## 選択肢

- PR を必須にしない。main の削除と force-push の禁止だけを ruleset で行う（これまでの設定）
- PR を必須にする。所有者も例外にしない

## 決定

PR を必須にする。所有者も例外にしない。構想書の改訂も PR で行う。

## 根拠

所有者の判断は「構築 repo は普通に必須でいいだろ」。この repo は開発の repo で、提案と確定の分離（`0003-apply-method-to-development.md`）は、PR を提案、merge を確定として扱う。main への直接の push が残ると、提案を経ない確定の経路が残る。所有者自身の直接 push が止まることは、所有者が了承している。

## 帰結

- `docs/norms/github.md` 第 6 章に「main への変更はすべて PR で入れる」を、第 8 章に ruleset の `pull_request` の規則を書く
- ruleset の設定は、`docs/norms/github.md` の v1 が承認された後に行う（同書 第 2 章）。必要な承認レビューの数は 0 とする（`0008-approval-by-comment.md`）
- 構想書の改訂の PR は所有者が merge する
- `0003-apply-method-to-development.md` で所有者の判断としていた「ruleset の必須の検査が main への直接の push も止める」点は、本決定で前提がそろう。必須の検査を ruleset に足すのは issue #26 の作業になる
