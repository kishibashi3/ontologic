# fleet での GitHub の使い方（層 2）

`docs/norms/github.md`（層 1）を、kishibashi3 の agent-hub fleet で運用するときの割り当て。層 1 の使い方は変えず、誰が何をするかと、fleet に固有の印だけを書く。

| 項目 | 内容 |
|---|---|
| 版 | v2（草案。所有者が main に入れる merge で承認した時点で v2 とする）。版の規則は `docs/norms/project.md` 第 4.1 節に従う |
| 所有者 | kishibashi3 |
| 準拠先 | `docs/norms/github.md` v2、`fleet/README.md` v1 |

## 担当の割り当て

| 層 1 の役目 | fleet で担う席 |
|---|---|
| 板の管理者（Status を動かす、行を置く、欄を書く） | @planner |
| 機能を新しく使い始めるときの本書・層 1 の改訂の提起 | @planner |
| 実装の担当 | ラベル `impl:<席>` の席（例: @ontologic-coder） |
| レビュー | @reviewer |
| PR を伴わない close の確認と、not planned の同意（`docs/norms/github.md` 第 3.1 節）。作った者以外の、起票者または板の管理者。候補が作った者と同じ者しかいないときは kishibashi3 に上げる | 起票者は、issue 本文の最後の footer の席。板の管理者は @planner |
| merge | ラベル `merge:planner` の PR は @planner、`merge:kishibashi3` の PR は kishibashi3 |

板の `owner` 欄には、席の handle（`@ontologic-coder` 等）か `kishibashi3` を書く。

## ラベル

fleet の担当を表すラベル。意味は `fleet/README.md`「板とラベル」の表を正とする。

- `impl:<席>`・`review:<席>`・`merge:planner`・`merge:kishibashi3`
- `status:wait` は、板の `Waiting` と同じ状態を板の外でも見えるようにする印。板の Status を正とし、食い違ったら @planner がラベルを直す
- `phase:0`・`phase:1` は使わない。フェーズは Milestone で表す（`docs/norms/github.md` 第 4 章）

## Assignee

全席が同一の GitHub アカウントで動くため、assignee では担当の席を区別できない。担当はラベル `impl:<席>` と板の `owner` 欄で表し、assignee は使わない。

## レビューの依頼と承認の判定

- PR の作者は、PR を作った後に `@scheduler /run_in 10m @reviewer PR #<番号> のレビューをお願いします。` を送る
- 全席が同一の GitHub アカウントのため、GitHub の「承認」（Approve）は承認者を区別できない。レビューの承認は、@reviewer の footer が本文の最後の空でない行にあり、`LGTM ✅` を含み、現在の head に対するコメントだけを数える
- 同じ理由で、必須の承認レビュー・CODEOWNERS は使わない（`docs/decisions/0008-approval-by-comment.md`）。ruleset の PR の必須化（`docs/norms/github.md` 第 8 章）は、必要な承認の数を 0 にして使う。承認を機械で担保するのは、下の「コアライブラリの変更の承認」の必須の検査である

## コアライブラリの変更の承認（`docs/norms/project.md` 第 5.1 節）

| 層 1 の語 | fleet での割り当て |
|---|---|
| 作った者 | 実装の席（@ontologic-coder） |
| 作った者以外の承認 | @reviewer の `LGTM ✅`。判定は上の「レビューの依頼と承認の判定」と同じ（footer が最後の空でない行、現在の head） |
| 必須の検査 | コアライブラリ（`.github/core-paths`）に触れる PR で、上の承認が無ければ失敗する GitHub Actions の検査。ruleset の required status check に入れる |
| 根の `CLAUDE.md` の検査 | 根の `CLAUDE.md` に触れる PR を「所有者の番」として止め、PR 上にそう表示する。所有者の印は、kishibashi3 が GitHub 上で自分で行う merge とする。席は、根の `CLAUDE.md` に触れる PR を merge しない。検査は印の真偽を判定しない（設計は issue #26）。下の「限界」（所有者の印）を参照 |

- 限界: 全席が同一のアカウントなので、検査が見分けられるのは本文の footer だけである。footer は書いた席の自己申告で、別の席が書くことを GitHub は止めない。検査は「承認の手順を飛ばした merge」を止めるが、「承認の偽装」は止めない。偽装を止めるには、承認の記録を席ごとに分けて検証できる仕組み（gateway の監査の記録と照合する等）が要る。それまでは、@planner が merge の前に承認のコメントを読む手順（`fleet/README.md`「レビューと merge」）を残す
- 限界（所有者の印）: 全席と所有者（kishibashi3）が同一のアカウントなので、席が行った merge と所有者が自分で行った merge を、GitHub の記録から機械で見分けられない。席が所有者の merge を装うことを、検査では止められない。止めるのは「席は根の `CLAUDE.md` に触れる PR を merge しない」という規範（根の `CLAUDE.md`「規範の核」第 6 項）である。席ごとに別のアカウントを用意して機械で見分ける形は採らない（所有者の決定、2026-12-09）

## GitHub のエージェント機能

GitHub 側のエージェント機能（Copilot coding agent への担当付け、Copilot code review 等）は使わない。実装・レビューは fleet の席が行う。GitHub の機能は、板の自動化・sub-issue と依存関係・issue forms・Milestone・ruleset・Discussions・Dependabot などの基盤の機能に限る。

## 改訂の記録

| 版 | 日付 | 所有者 | 変更の要旨 | 根拠とした観測 |
|---|---|---|---|---|
| v1 | 2026-12-09 | kishibashi3 | 初版。GitHub の使い方（層 1）の fleet での割り当て。担当の席、ラベル、レビューの依頼と承認の判定、コアライブラリの変更の承認 | issue #19・#23・#26、決定の記録 0008・0010 |
| v2 | （merge の日） | kishibashi3 | 「担当の割り当て」に、PR を伴わない close の確認と not planned の同意の席を足す。準拠先を `docs/norms/github.md` v2 にする。改訂の記録の表を置く | issue #30、層 2 も版の規則に従うという所有者の決定（PR #31 のレビューの Minor 1 への回答、issue #32 の [所有者の決定のコメント](https://github.com/kishibashi3/ontologic/issues/32#issuecomment-7561012352)） |

---

読み手: この repo を fleet で開発する席、板を管理する人（エンジニア）。
