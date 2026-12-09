# fleet での運用（層 2）

このディレクトリは、kishibashi3 の agent-hub fleet でこの repo を開発するための規範（層 2）を置く。層 1（`docs/norms/`・`docs/roles/`）を参照するが、層 1 からは参照されない。

fleet の外でこの repo を使う人は、このディレクトリを消し、根の `CLAUDE.md` の「層 2」の節を消せばよい。層 1 だけで規範と役割が読める。

| 項目 | 内容 |
|---|---|
| 版 | v1（草案。所有者が main に入れる merge で承認した時点で v1 とする） |
| 所有者 | kishibashi3 |
| 準拠先 | `docs/norms/project.md` v2 |

## 文書

| ファイル | 中身 |
|---|---|
| `README.md`（本書） | fleet 全体の運用: 確認（L1）の上げ先、板とラベル、レビューと merge の手順 |
| [`github.md`](github.md) | `docs/norms/github.md` の fleet での割り当て: 板の管理者、ラベル、レビューの依頼と承認の判定、使わない機能 |
| [`autonomy.md`](autonomy.md) | `docs/norms/autonomy.md`・`docs/norms/security.md` の fleet での割り当て: 権限の段階との対応、送り先、席の権限設定、push 前の検査 |
| [`ontologic-coder.md`](ontologic-coder.md) | `docs/roles/coder.md` の役割を fleet で担う席 @ontologic-coder の運用 |

## 権限の段階

| 段階 | 中身 | 誰が判断するか |
|---|---|---|
| L0 | 担当 issue の実装・テスト・PR 作成など、自分の担当範囲に閉じた作業 | 席が自分で進める |
| L1 | `docs/roles/coder.md`「確認が要る変更」、`docs/norms/autonomy.md` 第 5.4 節、この repo 以外への書き込み | @planner に送る。@planner が @muse に上げ、判断が要るものは kishibashi3 に上がる。判断は issue か PR のコメントで残してもらい、それを見てから進める |
| L2 | `docs/roles/coder.md`「決めないこと」、`docs/norms/autonomy.md` 第 5.1 節〜第 5.3 節（戻せない操作・権限の緩和・所有者が決める事項）、repo の公開範囲の変更・削除 | kishibashi3 のみ |

## 板とラベル

- 板・issue・Milestone の使い方は `docs/norms/github.md`、fleet での割り当ては `fleet/github.md` に書く。板の管理は @planner
- フェーズは Milestone で表す。ラベル `phase:0`・`phase:1` は使わない
- ラベル

| ラベル | 意味 |
|---|---|
| `impl:ontologic-coder` | 実装の担当が @ontologic-coder |
| `review:reviewer` | レビューの担当が @reviewer |
| `merge:planner` | revert で戻せる PR。@planner が merge する。根の `CLAUDE.md` に触れない規範文書（`docs/norms/`・`docs/roles/`・`docs/decisions/`・`fleet/`）の変更もここに入れる |
| `merge:kishibashi3` | kishibashi3 が merge するか判断する PR。根の `CLAUDE.md` に触れる変更と、`docs/norms/autonomy.md` 第 5.1 節〜第 5.3 節の操作を含む PR（ruleset・CI の必須の検査の変更など。規範文書の文を書き換えるだけの PR は含まない）はここに入れる。merge が所有者の承認になる |
| `status:wait` | 別の issue か他の人の決定を待っている |

## レビューと merge

1. PR の作者は、PR を作った後に `@scheduler /run_in 10m @reviewer PR #<番号> のレビューをお願いします。` を送る（CI が通った後に @reviewer に届く）
2. @reviewer が、その時点の head に対して `LGTM ✅` を PR にコメントする
3. 作者は、完成したら PR に「この head で完成。以降 push しません」と書く（head の固定の宣言）。LGTM の後に head が動いたら、LGTM を取り直す
4. `merge:planner` の PR は、現在の head への LGTM、CI green、head の固定の宣言がそろったら @planner が merge する。`merge:kishibashi3` の PR は kishibashi3 が merge する。根の `CLAUDE.md` に触れる PR は、kishibashi3 が GitHub 上で自分で merge し、@planner を含む席は merge しない（根の `CLAUDE.md`「規範の核」第 6 項）

規範文書の変更を提起した席は、その変更を承認しない（根の `CLAUDE.md`「規範の核」第 2 項）。根の `CLAUDE.md` に触れない規範文書の変更は、提起した席以外の @reviewer の、現在の head に対する `LGTM ✅` を承認として、@planner が merge する（`docs/norms/project.md` 第 4.2 節）。

## 公開の repo に書かないこと

この repo は public である。層 2 も `docs/norms/security.md` 第 3 章に従う。とくに、VM の絶対パス、token・secret、fleet の他の repo の内部の事情、仕事の案件名・顧客名・人名を書かない。

---

読み手: この repo を fleet で開発する席、その席を手配する人（エンジニア）。
