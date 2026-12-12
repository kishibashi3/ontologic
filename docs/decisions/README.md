# 決定の記録

この repo の設計の判断を、決めた内容と根拠とともに 1 件 1 ファイルで残す。後から来た人と AI エージェントが、判断の経緯を repo の中だけで辿れるようにするためである。規則は `docs/norms/project.md` 第 5.2 節。

## ファイル名

`NNNN-<短い英小文字の名前>.md`。`NNNN` は 0001 から 1 ずつ増やす。番号は使い回さない。

## 書く項目

```markdown
# NNNN 決めたことの名前（名詞句）

| 項目 | 内容 |
|---|---|
| 状態 | 採用 / 置き換え済み（→ NNNN） / 取り下げ |
| 日付 | YYYY-MM-DD |
| 決めた人 | 所有者 / 役割名（作った者とは別に、承認した者も書く） |
| 出典 | issue・PR・コメント・commit の URL か番号 |

## 問い
何を決める必要があったか。

## 選択肢
検討した選択肢と、それぞれの帰結。

## 決定
選んだもの。

## 根拠
選んだ理由。出典の中身を、出典を開かなくても読める程度に書き起こす。

## 帰結
この決定で何が変わり、何が後に残るか（後で見直す条件を含む）。
```

## 書かないもの

- 公開の repo に書かないもの（`docs/norms/security.md` 第 3 章）
- 決まっていない議論。議論は issue か Discussions で行い、決まってから記録する

## 一覧

| 番号 | 決めたこと | 状態 |
|---|---|---|
| [0001](0001-norms-in-repo-two-layers.md) | 規範を repo の中に置き、プロジェクト固有と運用環境由来の 2 層に分ける | 採用 |
| [0002](0002-no-github-agent-features.md) | GitHub 側のエージェント機能を使わない | 採用 |
| [0003](0003-apply-method-to-development.md) | 開発の手続きに道具の方法を当てる | 採用 |
| [0004](0004-free-plan-only.md) | GitHub の機能を無料プランの範囲に限る | 採用 |
| [0005](0005-rust-style-by-tools.md) | Rust のコードの作法を rustfmt と clippy に持たせる | 採用 |
| [0006](0006-design-principles-and-promotion.md) | 設計の原則を規範に置き、決定の記録から昇格させる | 採用 |
| [0007](0007-require-pr-to-main.md) | main への変更に PR を必須にする | 採用 |
| [0008](0008-approval-by-comment.md) | 承認をコメントで数え、必須の承認レビュー・CODEOWNERS を使わない | 採用 |
| [0009](0009-norm-revision-record-and-tags.md) | 規範の改訂の記録を「改訂の記録」の表に置き、承認の merge の直後に版の tag を打つ | 採用 |
| [0010](0010-norm-core-separated.md) | 所有者だけが変える条項を根の `CLAUDE.md` の「規範の核」の節に分け、根の `CLAUDE.md` 全体の変更を所有者に限る。緩める改訂の判定に頼らない | 採用 |
| [0011](0011-rust-workspace-lints.md) | Rust の作業場の lint の値（`expect_used` も禁止）と CI の組み立て（検査ごとの job、外部の action は checkout のみ） | 採用 |
| [0012](0012-self-contained-revision.md) | 規範の改訂の PR に付随作業をすべて含め、merge の後の実行を tag 1 件に限る。規則の実行は改訂でないとし、一覧を閉じる | 採用 |
| [0013](0013-library-api-boundary.md) | 語彙ストアの API は検査をライブラリ層に集め、バックエンドは原子的な `apply` と版つきの読み取りだけを持つ | 採用 |
| [0014](0014-cli-issue-storage.md) | CLI の原文、事実の出典、確定版を Oxigraph に保存する | 採用 |
| [0015](0015-embedded-dashboard.md) | 案件ダッシュボードをバイナリに埋め込み、ループバックで配信する | 採用 |
| [0016](0016-pm-vocabulary-license.md) | 標準語彙のライセンス | 採用 |
| [0017](0017-pm-vocabulary-namespace.md) | 標準語彙の名前空間 | 採用 |
| [0018](0018-pm-vocabulary-properties.md) | 標準語彙の関係 | 採用 |
| [0019](0019-pm-vocabulary-rdfs.md) | 標準語彙の RDFS 表現 | 採用 |
| [0020](0020-conflict-assess-and-reassess.md) | 衝突の方針の呼び出しを 1 回にし、提案の作成と結び付けを 1 回の呼び出しにする | 採用 |
| [0021](0021-embedded-pm-vocabulary.md) | バイナリに同梱した標準語彙の出力と利用者の対応づけ | 採用 |
| [0022](0022-vocab-store-implementation.md) | 語彙ストアの実装: 行ノードの写し方、保存形、衝突のガード、取り消しの提案者 | 採用 |
| [0025](0025-standard-vocabulary-recovery.md) | 標準語彙の提案の回復 | 採用 |
| [0026](0026-record-version-visibility.md) | 記録一覧と全文検索の版 | 採用 |
| [0027](0027-live-dashboard.md) | 案件ダッシュボードのライブ生成 | 採用 |
| [0028](0028-live-work-items.md) | 課題・宿題の断面 | 採用 |
| [0029](0029-live-decisions.md) | 決定事項の断面 | 採用 |
| [0030](0030-live-stakeholders.md) | 関係者の表示名と出典 | レビュー中 |
| [0031](0031-published-dashboard.md) | 発行した案件ダッシュボードの記録と版 | 採用 |
| [0032](0032-default-backend-oxigraph.md) | 既定バックエンドは Oxigraph、出典の位置は事実ごとに持つ | 採用（写し方は 0039 で改めた） |
| [0033](0033-goal-best-ontology-pm.md) | プロジェクトの目標と方法の核 | 採用 |
| [0034](0034-llm-extraction-boundary.md) | 語彙抽出の LLM 接続、利用者のキー、出典検証 | 採用（PR #158 の merge 時点） |
| [0035](0035-functional-predicate-declaration.md) | 「関数的」の述語の宣言の置き場所 | 採用（planner の判断。PR の merge で記録） |
| [0036](0036-type-conformance-check.md) | 型の適合の検算の読み方 | 採用 |
| [0037](0037-full-text-search-freshness.md) | 全文検索の鮮度 | 採用 |
| [0038](0038-decision-editor-input-as-record.md) | アジェンダ＋決定エディタの入力の扱い | 採用 |
| [0039](0039-row-node-storage.md) | 出典つきの事実の保存の形は行のノード | 採用 |
| [0040](0040-record-search-freshness.md) | 記録の全文検索の反映状況 | レビュー中 |
| [0041](0041-export-statement-nodes.md) | 書き出しは事実ごとの rdf:Statement と出典のノードにする | レビュー中 |
| [0042](0042-resolution-queue-rendering.md) | 問題解決画面の衝突キューの描画 | レビュー中 |
| [0043](0043-review-slice-definition.md) | 確認専用画面の断面定義 | レビュー中 |

---

読み手: この repo の設計の経緯を辿る人と、判断を記録する人（エンジニア）。

@codex-coder [bridge-codex2] (operator-supervised)
