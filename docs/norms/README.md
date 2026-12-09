# norms

この repo の規範文書を置く。ここにあるのは層 1（プロジェクト固有の規範）だけである。

## 準拠先

この repo の規範は、次のルート規範に準拠する。参照は commit 14f9f65 に固定する。

| 文書 | 版 | 固定した参照 |
|---|---|---|
| 自己改訂規範アーキテクチャ（最小版） | v1 | [kishibashi3/publications `docs/norms/self-revising-norm-architecture-minimal.md` @ 14f9f65](https://github.com/kishibashi3/publications/blob/14f9f654b88f3e6383cc091eefd8f9f5189d3c35/docs/norms/self-revising-norm-architecture-minimal.md) |
| 自己改訂規範アーキテクチャ（詳細版） | v1 | [kishibashi3/publications `docs/norms/self-revising-norm-architecture.md` @ 14f9f65](https://github.com/kishibashi3/publications/blob/14f9f654b88f3e6383cc091eefd8f9f5189d3c35/docs/norms/self-revising-norm-architecture.md) |

- 参照は下位から上位への一方向とする。ルート規範はこの repo を参照しない
- `autonomy.md`・`security.md` は、同じ commit の Agentic Agile の原則（`drafts/agentic-agile/principles.md`）と教科書（`docs/drafts/aa/`）を根拠にする。版の扱いはルート規範と同じ
- ルート規範の版が上がっても、この repo の規範は自動では追随しない。移行するかはこの repo の規範の所有者が決め、改訂の記録に残す。移行するまでは、上の commit の版に従う

## 層 1 の文書

| ファイル | 中身 |
|---|---|
| [`project.md`](project.md) | プロジェクトの規範。構想書 §8「ライブラリに焼き込む決めごと」、語彙の変更の手続き、規範の改訂の手続き、開発に方法を当てる手続き（コアライブラリの変更の承認、決定の記録）、設計の原則（核の原則、原則の昇格の手続き、コードの作法） |
| [`github.md`](github.md) | GitHub の使い方。機能を使い始める順序（先に規範、後に設定）、issue、Milestone とフェーズ、Projects の板、PR とレビュー、Discussions、main の保護 |
| [`autonomy.md`](autonomy.md) | 自律の範囲と所有者の判断。既定は進めること、進めてよい条件、所有者に上げる判断（戻せない操作・権限の緩和・所有者が決める事項・規範に答えが無い判断）、上げ方 |
| [`security.md`](security.md) | セキュリティ。公開の repo に書かないもの、秘密情報と外への送信、読める範囲と送れる範囲、依存と脆弱性 |
| [`../decisions/README.md`](../decisions/README.md) | 決定の記録の書き方。記録そのものは `docs/decisions/` に 1 件 1 ファイル |
| [`../roles/coder.md`](../roles/coder.md) | Coder（実装の担当）の役割の定義 |

製品の考え方の正本は [`../concept.md`](../concept.md)（構想書）である。規範と構想書が食い違うときは、構想書の決定事項（§14）を正とし、規範の改訂を issue で提起する。

## 層 2 について

この repo を特定の運用環境で開発するための規範（確認の上げ先、板の運用、レビューと merge の手順など）は、層 1 には書かない。層 2 は層 1 を参照してよいが、層 1 は層 2 を参照しない。層 2 を取り除いても、層 1 だけで規範と役割が読める。

---

読み手: この repo に規範の変更を提起する人と、規範に従って実装する人（エンジニア）。
