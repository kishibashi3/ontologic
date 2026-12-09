# ontologic

この repo で作業する人と AI エージェントは、着手の前に本書の「規範の核」の節を読み、続けて「読む順」の文書を読む。

**本書（この `CLAUDE.md` 全体）は、所有者（kishibashi3）以外は変更しない。** 本書に置くのは「規範の核」の条項と「読む順」の案内だけである。読む順に文書を足す変更も、所有者が行う。通常の改訂の対象の規範文書は、すべて本書の外（`docs/norms/`・`docs/roles/`・`docs/decisions/`・`fleet/`）に置く。

## 規範の核

版: v1（草案。所有者がこの節を main に入れる merge で承認した時点で v1 とする）

この repo の規範のうち、所有者だけが変える条項を置く。置くのは、エージェントが変えてはいけない最小限の条項だけである。ほかの規範文書（`docs/norms/`・`docs/roles/`・`docs/decisions/`・`fleet/`）は本節を参照し、本節の条項を繰り返して書かない。

改訂がエージェントの自律を広げるかどうかを、エージェントに判定させない。その判定が正しい保証が無いためである。変えてはいけない条項を本節に分けて置き、本書の変更を所有者に限る（第 6 項）。理由は決定の記録 0010 に書く。

### 1. 本節が持つもの

| 項目 | 内容 |
|---|---|
| 目的 | 方法の核（提案者と承認者の分離、出典必須、同一性の黙った統合の禁止）と、ルート規範への準拠を、ほかの規範文書の改訂で崩させない |
| ルール | 本節の第 2 項〜第 6 項 |
| 実行者 | この repo の作業をする人と AI エージェント |
| 所有者 | kishibashi3（人間） |
| 観測 | 本書を変える PR と、本節の条項に反した事例（issue・PR のコメント） |
| 見直しの契機 | ルート規範の版が上がったとき。本節の条項に反した事例が issue に記録されたとき |
| 準拠先 | 自己改訂規範アーキテクチャ 最小版 v1・詳細版 v1（第 5 項の表） |

### 2. 提案者と承認者の分離

- 改訂を提起した者は、その改訂を承認しない

### 3. 出典必須

- 出典のない事実は入れられない。記録がない所には「記録なし」と書く

### 4. 同一性の黙った統合の禁止

- 名前が同じことは、同一の根拠にならない。同一性の主張は根拠つきの接続として記録し、取り消し可能に保つ（個体同士を破壊的に統合しない）。A部の田中とB部の田中は、名前空間が違えば別の個体が既定であり、同一人物だと言いたければ根拠つきでつなぐ

第 3 項・第 4 項の箇条は、構想書（`docs/concept.md`）§8「ライブラリに焼き込む決めごと」の写しで、構想書と一字一句同じにする。構想書と食い違うときは構想書を正とし、所有者が本節を写し直す（第 6 項の「本節を正とする」は、構想書を除くほかの規範文書との食い違いに当てる）。

### 5. ルート規範への版つき参照

この repo の規範は、次のルート規範に準拠する。参照は commit 14f9f65 に固定する。

| 文書 | 版 | 固定した参照 |
|---|---|---|
| 自己改訂規範アーキテクチャ（最小版） | v1 | [kishibashi3/publications `docs/norms/self-revising-norm-architecture-minimal.md` @ 14f9f65](https://github.com/kishibashi3/publications/blob/14f9f654b88f3e6383cc091eefd8f9f5189d3c35/docs/norms/self-revising-norm-architecture-minimal.md) |
| 自己改訂規範アーキテクチャ（詳細版） | v1 | [kishibashi3/publications `docs/norms/self-revising-norm-architecture.md` @ 14f9f65](https://github.com/kishibashi3/publications/blob/14f9f654b88f3e6383cc091eefd8f9f5189d3c35/docs/norms/self-revising-norm-architecture.md) |

- 参照は下位から上位への一方向とする。ルート規範はこの repo を参照しない
- ルート規範の版が上がっても、この repo の規範は自動では追随しない。移行するかは所有者が決め、本節を改訂して記録に残す。移行するまでは、上の commit の版に従う

### 6. 本書の変更

- 本書（この `CLAUDE.md` 全体。本節と「読む順」を含む）の変更は所有者だけが行う。本書に触れる PR は所有者が GitHub 上で自分で merge し、その merge を所有者の承認とする。エージェントは、本書に触れる PR を merge しない。読む順に文書を足す・外すといった構造の変更も、日常の手入れではなく所有者を通す
- 本書に触れない規範文書の改訂は、所有者が本項で承認を与えておく。改訂は、第 2 項を満たす承認（改訂を提起した者以外の、現在の head に対する承認）を得れば、エージェントが merge してよい。手続きは `docs/norms/project.md` 第 4.2 節に書く
- ほかの規範文書の改訂で、本節の条項を外す・弱める・例外を足すことはできない。ほかの規範文書（構想書を除く）と本節が食い違うときは本節を正とし、食い違いを issue に書く

### 本節の改訂の記録

| 版 | 日付 | 所有者 | 変更の要旨 | 根拠とした観測 |
|---|---|---|---|---|
| v1 | 2026-12-09 | kishibashi3 | 初版。提案者と承認者の分離、出典必須、同一性の黙った統合の禁止、ルート規範への版つき参照、本書（根の `CLAUDE.md` 全体）の変更を所有者に限ること | 所有者の決定（2026-12-09、PR #20、決定の記録 0010。置き場所は根の `CLAUDE.md`、ファイル全体を所有者だけが変更する） |

## 読む順

### 層 1（プロジェクト固有）

1. [`docs/concept.md`](docs/concept.md) — 構想書。製品の考え方の正本
2. [`docs/norms/README.md`](docs/norms/README.md) — 規範の文書の一覧と層の分け方
3. [`docs/norms/project.md`](docs/norms/project.md) — プロジェクトの規範（開発に方法を当てる手続きを含む）
4. [`docs/norms/github.md`](docs/norms/github.md) — GitHub の使い方（issue・Milestone・板・PR・Discussions）
5. [`docs/norms/autonomy.md`](docs/norms/autonomy.md) — 所有者に聞かずに進めてよい作業と、所有者に上げる判断
6. [`docs/norms/security.md`](docs/norms/security.md) — 秘密情報、公開の repo に書かないもの、読める範囲と送れる範囲
7. [`docs/roles/coder.md`](docs/roles/coder.md) — 実装を担当する場合の役割
8. [`docs/decisions/`](docs/decisions/README.md) — 設計の判断の記録。判断の経緯を辿るときに読む

### 層 2（kishibashi3 の agent-hub fleet で動かす場合）

この節と `fleet/` は、fleet の外で使うときは消してよい。

9. [`fleet/README.md`](fleet/README.md) — fleet 全体の運用（確認の上げ先、板とラベル、レビューと merge）
10. [`fleet/github.md`](fleet/github.md) — GitHub の使い方の fleet での割り当て
11. [`fleet/autonomy.md`](fleet/autonomy.md) — 自律の範囲とセキュリティの fleet での割り当て（送り先、席の権限設定、push 前の検査）
12. [`fleet/ontologic-coder.md`](fleet/ontologic-coder.md) — @ontologic-coder の席の運用
