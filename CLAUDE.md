# ontologic

この repo で作業する人と AI エージェントは、着手の前に次を読む。

## 層 1（プロジェクト固有）

1. [`docs/concept.md`](docs/concept.md) — 構想書。製品の考え方の正本
2. [`docs/norms/README.md`](docs/norms/README.md) — 規範の準拠先（ルート規範の版）と層の分け方
3. [`docs/norms/project.md`](docs/norms/project.md) — プロジェクトの規範（開発に方法を当てる手続きを含む）
4. [`docs/norms/github.md`](docs/norms/github.md) — GitHub の使い方（issue・Milestone・板・PR・Discussions）
5. [`docs/norms/autonomy.md`](docs/norms/autonomy.md) — 所有者に聞かずに進めてよい作業と、所有者に上げる判断
6. [`docs/norms/security.md`](docs/norms/security.md) — 秘密情報、公開の repo に書かないもの、読める範囲と送れる範囲
7. [`docs/roles/coder.md`](docs/roles/coder.md) — 実装を担当する場合の役割
8. [`docs/decisions/`](docs/decisions/README.md) — 設計の判断の記録。判断の経緯を辿るときに読む

## 層 2（kishibashi3 の agent-hub fleet で動かす場合）

この節と `fleet/` は、fleet の外で使うときは消してよい。

9. [`fleet/README.md`](fleet/README.md) — fleet 全体の運用（確認の上げ先、板とラベル、レビューと merge）
10. [`fleet/github.md`](fleet/github.md) — GitHub の使い方の fleet での割り当て
11. [`fleet/autonomy.md`](fleet/autonomy.md) — 自律の範囲とセキュリティの fleet での割り当て（送り先、席の権限設定、push 前の検査）
12. [`fleet/ontologic-coder.md`](fleet/ontologic-coder.md) — @ontologic-coder の席の運用
