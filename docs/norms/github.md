# GitHub の使い方

版: v2（草案。所有者がこの文書を main に入れる merge で承認した時点で v2 とする）

この repo の開発の進め方のうち、GitHub の機能の使い方を定める。どの運用環境で開発しても付いていく部分だけを書く（層 1）。特定の運用環境の担当者・連絡の手段は層 2 に書く。

## 1. 規範文書が持つもの

| 項目 | 内容 |
|---|---|
| 目的 | 計画・作業・レビュー・決定を GitHub の上に残し、誰が見ても同じ状態が読めるようにする |
| ルール | 本書の第 2 章〜第 8 章 |
| 実行者 | この repo に issue・PR・Discussions を書く人と AI エージェント |
| 所有者 | kishibashi3 |
| 観測 | この repo の issue・PR・Discussions・Projects の板 |
| 見直しの契機 | GitHub の機能を新しく使い始めるとき、やめるとき。本書に従って困った事例が issue に記録されたとき |
| 準拠先 | 根の `CLAUDE.md`「規範の核」v1、`project.md` v1 |

## 2. 機能を使い始める順序

- GitHub の機能を新しく使い始めるときは、**先に本書に使い方を書き、その改訂が承認されてから設定する**。設定を先にしない
- 使わなくなった機能は、設定を外すのと同じ PR で本書から消す
- GitHub の機能は、無料プランで使える範囲で使う。この repo は public なので、Projects・ruleset・必須のレビュー等は無料の範囲で使える（`docs/decisions/0004-free-plan-only.md`）
- 有料プランでないと使えない機能は使わない。どうしても必要になったときは、課金せずに所有者の判断として上げる（`autonomy.md` 第 5.1 節）
- repo の権限・公開範囲を変える設定は、所有者が判断する
- 本書の版 v1 は、2026-12-09 に設定済みの機能（Milestone・Discussions・ruleset・Dependabot・secret scanning）の使い方を書き起こしたものと、所有者が決めた main への PR の必須化（第 8 章）である。PR の必須化の設定は、本書の v1 が承認された後に行う

## 3. issue

- 1 件の issue は、1 本の PR で閉じる大きさにする。1 本で閉じない作業は、親の issue の下に sub-issue として分ける
- 起票は issue forms（`.github/ISSUE_TEMPLATE/`）で行う。目的と完了の定義は必ず書く
- 先に閉じる issue があるときは、本文の「前提」に書いたうえで、issue の依存関係（blocked by）に登録する。前後関係の正本は依存関係で、板の欄や本文の文章ではない
- 所有者の決定が要る前提は issue ではないので、依存関係に入れない。本文の「前提」に書き、板の `asking` 欄に問いを一文で書く
- 担当（assignee）とラベルの付け方は運用環境で決める（層 2）
- 設計の提案と規範の改訂の提案は、issue ではなく Discussions に書く（第 7 章）。採用が決まったら、作業を issue にする

### 3.1 issue の閉じ方

PR で閉じる経路は第 6 章（`Closes #<番号>`）に書く。ここは、PR を伴う場合の確認と、PR を伴わない close と、reopen を書く。本節で「作った者」は、その issue の作業をして成果物を作った者をいう（第 6 章の「作者」と同じ）。

**close の前の確認（完了の定義）**

- close の前に、issue 本文の「完了の定義」を満たしたかを確かめる。確かめるのは、作った者以外の者である
- PR で閉じる場合は、現在の head に対するレビュー（第 6 章）がこの確認を兼ねる。ただし、完了の定義に merge の後に満たす項目（所有者の merge、tag など）があるときは、それを満たしてから閉じる。`Closes` の無い PR で閉じるとき、PR が merge されずに閉じたときは、PR を伴わない close として扱う
- PR を伴わずに閉じる場合は、作った者以外の者が、完了の定義を満たしたことを確かめ、確かめた内容をコメントに書く。確認する者は、起票者、または板の管理者（第 5 章）とする。候補が作った者と同じ者しかいないときは、所有者に上げる。作った者は、自分の作業の issue を確認なしで閉じない

**PR を伴わない close**

- 閉じる理由をコメントに書いてから閉じる。理由のないまま閉じない
- 完了の定義を満たして閉じるとき（作業が PR の形を取らなかった場合）は、満たした根拠（成果物の場所、観測した結果）をコメントに書く
- やらないと決めて閉じるとき（not planned）は、その判断と根拠をコメントに書く。閉じると提案した者以外が同意する（起票者、または板の管理者）。同意する者が提案した者と同じ者しかいないときは、所有者に上げる
- duplicate として閉じるときは、元の issue への参照を必須とする。参照のない duplicate は閉じない。元の issue に、閉じた issue の存在をコメントで知らせる
- 所有者の決定が要る issue は、所有者の決定の出典（`docs/decisions/` の決定の記録の番号、または所有者の発言の場所）をコメントで参照してから閉じる

**reopen**

- 閉じた issue が、完了の定義を満たしていないと分かったら、誰でも reopen できる。理由と根拠（何がどう満たされていないか）をコメントに書く
- やらないと決めて閉じた issue を、事情が変わったので再び扱うときも、変わった事情をコメントに書いて reopen する
- reopen と新しい issue は、完了の定義で分ける。元の完了の定義がまだ満たされていないなら reopen する。元の完了の定義は満たされていて、続きの作業や別の定義が要るなら、元の issue を参照する新しい issue にする
- reopen した issue の板の Status は、前提がそろっていれば `Ready`、そろっていなければ `Waiting` にする。所有者の答えが要るなら `Needs kishibashi3` にして、問いを `asking` 欄に書く。`owner` 欄は、次に手を動かす人に書き直す。第 5 章の自動化には reopen のときの動きが無いので、板の管理者（第 5 章）が動かす。自動 archive で板の表から外れた行は、板の管理者が板に戻す

## 4. Milestone とフェーズ

- 構想書「フェーズ計画」（§11）のフェーズを、Milestone で表す

| Milestone | フェーズ |
|---|---|
| `フェーズ0 構想・検証` | フェーズ0 |
| `フェーズ1 MVP` | フェーズ1 |

- issue は、起票した時点でいずれかの Milestone に入れる
- フェーズを表すのは Milestone だけとする。板の欄やラベルでフェーズを重ねて表さない
- 次のフェーズの Milestone と issue は、前のフェーズの終了条件（構想書「フェーズ計画」§11）を満たすまで作らない

## 5. Projects の板

計画と issue の状態は、GitHub Projects の板「ontologic」（公開）で管理する。

### Status

| Status | 意味 |
|---|---|
| `Waiting` | 別の issue か、他の人の決定を待っている |
| `Needs kishibashi3` | 所有者の答えが要る。問いを `asking` に書く |
| `Ready` | 前提がそろい、着手できる |
| `In progress` | 担当が作業している |
| `In review` | PR がレビューを待っている |
| `Done` | 閉じた |

### 欄

| 欄 | 中身 |
|---|---|
| `owner` | 次に手を動かす人 |
| `asking` | `Needs kishibashi3` の行だけ。問いを一文で |
| `confidence` | 予測の確からしさ。`Solid`（固い）・`Likely`（見込み）・`Uncertain`（揺れる） |
| `tokens` | 予測のトークン量。`<100k`・`100k-1M`・`1M-10M` |
| `blocked` | 着手した後に止まっている行だけ。止めているもの |

### 自動化

組み込みの workflow を使う。

| workflow | 動き |
|---|---|
| 自動追加 | この repo の issue と PR を板に加える |
| close・merge | issue が close されたら、PR が merge されたら `Done` にする |
| 自動 archive | `Done` の行を一定期間の後に板の表から外す |

自動化で動かない Status（`Waiting`・`Needs kishibashi3`・`Ready`・`In progress`・`In review`）は、板の管理者が動かす。板の管理者は運用環境で決める（層 2）。

## 6. PR とレビュー

- main への変更は、所有者のものを含めてすべて PR で入れる。main へ直接 push しない（第 8 章、`docs/decisions/0007-require-pr-to-main.md`）。構想書（`docs/concept.md`）の改訂も PR で行う
- PR の本文に、閉じる issue を `Closes #<番号>` で書く。PR テンプレート（`.github/pull_request_template.md`）に沿う
- 1 本の PR は 1 件の issue を閉じる。関係のない変更を混ぜない
- レビューは、その時点の head に対して行う。レビューの後に head が動いたら、レビューを取り直す
- 作者は、完成したら PR に head の固定を宣言する（「この head で完成。以降 push しません」）。宣言は merge の許可ではない
- merge の条件は、現在の head に対するレビューの承認と CI green とする
- 承認の形（GitHub の承認レビューか、コメントか）と、必須の承認レビュー・CODEOWNERS を使うかは、運用環境で決める（層 2）。承認を機械で担保するのは、`project.md` 第 5.1 節の必須の検査である（`docs/decisions/0008-approval-by-comment.md`）
- コアライブラリに触れる PR は、作った者以外の承認を ruleset の必須の検査で担保する（`project.md` 第 5.1 節）。検査は issue #26 で入れる。入るまでは、merge する者が現在の head に対する承認を読んで確かめる
- 設計の判断を含む PR は、同じ PR で `docs/decisions/` に記録を足す（`project.md` 第 5.2 節）
- 根の `CLAUDE.md` に触れる PR は、所有者が GitHub 上で自分で merge する。merge が所有者の承認になる。エージェントは、根の `CLAUDE.md` に触れる PR を merge しない（根の `CLAUDE.md`「規範の核」第 6 項）
- PR の差分に根の `CLAUDE.md` が含まれるかを、ruleset の必須の検査が機械的に判定する。含まれていたら、検査はその PR を「所有者の番」として止め、PR 上にそう表示する。検査の役は止めて見せることで、所有者の承認の印の真偽は判定しない。止め方と、所有者が自分で merge するときの通し方は検査の設計で決める（issue #26）。誰かが PR を分類する判断には頼らない
- 根の `CLAUDE.md` に触れない規範文書（`docs/norms/`・`docs/roles/`・`docs/decisions/`・`fleet/`）の変更は、改訂を提起した者以外の、現在の head に対する承認と、上の merge の条件がそろえば、エージェントが merge してよい（`project.md` 第 4.2 節）
- 構想書の改訂の PR も、所有者が merge する（`autonomy.md` 第 5.3 節）
- merge は squash で行い、branch を消す

## 7. Discussions

| 用途 | 置き場所 |
|---|---|
| 設計の提案（構想書の改訂の提案を含む） | Discussions |
| 規範の改訂の提案 | Discussions。採用が決まったら PR で改訂する |
| 作業（実装・設計・調査） | issue |
| 決定の記録 | `docs/decisions/`（`project.md` 第 5.2 節）。所有者の決定は構想書「決定事項と未決定事項」（§14）にも載る。Discussions を決定の正本にしない |

カテゴリは既定の `Ideas` を使う。カテゴリを分けるときは、先に本書を改訂する（第 2 章）。

## 8. main の保護と依存の更新

- default branch（main）の削除と force-push を、ruleset で例外なく禁止する
- main への変更に PR を必須にする（ruleset の `pull_request` の規則）。所有者も例外にしない。必要な承認レビューの数は 0 とし、承認は第 6 章の形で数える（`docs/decisions/0007-require-pr-to-main.md`・`0008-approval-by-comment.md`）。設定は本書の v1 が承認された後に行う（issue #23）。設定までは、第 6 章のとおり main へ直接 push しない
- ruleset の必須の検査は、PR の差分のパスで判定する（issue #26）:

| PR の差分に含まれるパス | 必須とする承認 |
|---|---|
| 根の `CLAUDE.md` | 所有者が自分で merge する。検査は「所有者の番」として止める（第 6 章） |
| コアライブラリ（`.github/core-paths`） | 作った者以外の承認（`project.md` 第 5.1 節） |
| 上のどちらも含まない | 検査は成功する。承認は第 6 章の merge の条件で数える |

- 両方を含む PR は、両方の承認を要する
- 必須の検査は、検査が動くことを確かめた後に ruleset の必須の status check に足す（issue #26）。PR #20（本書の初版）は所有者が merge するので、この検査の適用は PR #20 の merge の後の PR からとする
- Dependabot の脆弱性の警告と security updates を有効にする。Dependabot の PR も、第 6 章のとおりレビューしてから merge する
- secret scanning と push protection を有効にしたままにする。token・secret を commit しない

## 改訂の記録

| 版 | 日付 | 所有者 | 変更の要旨 | 根拠とした観測 |
|---|---|---|---|---|
| v1 | （merge の日） | kishibashi3 | 初版。2026-12-09 に設定済みの機能の使い方の書き起こしと、板・issue・PR・Discussions・Milestone の使い方。main への PR の必須化。根の `CLAUDE.md` とコアライブラリのパスで必須の承認を判定する検査 | 著者の指示（2026-12-09「使い方とかも、まず規範化してもらって」）、issue #19・#23・#26、決定の記録 0007・0008・0010 |
| v2 | （merge の日） | kishibashi3 | 第 3.1 節「issue の閉じ方」を足す。close の前の確認、PR を伴わない close、reopen | issue #30（所有者の判断 2026-12-09） |

---

読み手: この repo に issue・PR を書く人、板を管理する人（エンジニア）。
