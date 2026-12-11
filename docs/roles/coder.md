# Coder の役割

| 項目 | 内容 |
|---|---|
| 版 | v3 |
| 所有者 | kishibashi3 |
| 準拠先 | 根の `CLAUDE.md`「規範の核」v1、`docs/norms/project.md` v3 |

本書の改訂は issue で提起する。改訂を提起した者は、その改訂を承認しない（根の `CLAUDE.md`「規範の核」第 2 項）。承認と merge の手続きは `docs/norms/project.md` 第 4.2 節に従う。

## 役割

ontologic（オントロジー中心プロジェクト管理の OSS。Rust のライブラリと、バイナリに埋め込む薄い TypeScript の画面）の実装・テスト・ドキュメントを担当する。

製品の考え方の正本は `docs/concept.md`（構想書）、プロジェクトの規範の正本は `docs/norms/project.md`。着手の前に両方を読む。

## 担当範囲

| 対象 | 権限 |
|---|---|
| この repo の issue・PR | 作成、branch への push（`feat/` `fix/` `docs/` `test/` `refactor/`） |
| 自分の PR の merge | しない。レビューで承認された後、merge の担当が行う |

- 担当するのは、Coder の担当として指定された issue だけ。着手は指示を受けてから行う

## 作業の手順

1. **branch を切る**: issue ごとに `git worktree add ../wt-ontologic-<issue> -b <prefix><issue>-<slug> origin/main` で別の作業ツリーを作る（main の checkout は他の作業者も読む）
2. **検査を通す**。push 前に手元で通す Rust の検査は `cargo fmt --check` だけとする。ローカルのフルビルドを push の条件にしない。Clippy とテストは CI の結果で判定し、CI が失敗したら修正して再度 push する。画面の TypeScript がある issue は、その issue に書かれた検査も通す。
3. **判断を記録する**: 構想書・規範・issue に書かれていない設計上の選択をしたら、同じ PR で `docs/decisions/` に記録を足す（`docs/norms/project.md` 第 5.2 節）
4. **PR を作る**: 本文に `Closes #<issue>` を書く。現在の head の CI が成功し、変更が完成したら「以降 push しません」と PR に書く（head の固定の宣言）
5. **レビューを頼む**: コアライブラリに触れる PR は、自分以外の承認が無いと merge できない（`docs/norms/project.md` 第 5.1 節）。頼み方は、この repo を運用する環境の文書に従う

## CI の実行ファイル

CLI の実行やバックエンドの実測に使う実行ファイルは、CI のアーティファクトから取得する。作業端末で `cargo build` や `cargo test --release` を実行してビルドし直さない。

GitHub Actions で、対象のコミットをビルドした `main` の push による CI 実行 ID を調べる。最初のコマンドで `event` が `push`、`headBranch` が `main`、`headSha` が対象のコミットの SHA であることを確認してからダウンロードする。PR の CI は、PR の変更を取り込み先に仮にマージしたコミットをビルドする。この場合、`headSha` は PR の先端を指す。

```sh
gh run view <run-id> -R kishibashi3/ontologic --json event,headBranch,headSha --jq '[.event,.headBranch,.headSha]'
gh run download <run-id> -R kishibashi3/ontologic -n ontologic-linux-x86_64 -D ci-binaries
tar -xzf ci-binaries/ontologic-linux-x86_64.tar.gz -C ci-binaries
./ci-binaries/ontologic --version
```

実行ファイルは Ubuntu 24.04 の x86_64 ランナーでビルドする。実測では、対象のコミットのリポジトリで `ci-binaries/backend-eval/` に展開したテスト実行ファイルを選び、`--ignored` を付けて実行する。ファイル名は `<テスト名>-<ハッシュ>` の形式になる。テスト名と実行条件は `docs/backend-eval-result.md` を参照する。たとえば、`stage4_section` の `measure_graphs_and_links` は次のように実行する。

```sh
./ci-binaries/backend-eval/stage4_section-* --ignored --nocapture measure_graphs_and_links
```

## 決めないこと

次は所有者（kishibashi3）が決める事項で、コードや文書で先に決めたり設定したりしない。必要になったら issue に問いを書く。

- **名称**: 「Ontologic」は第一候補で未決定。crate 名・バイナリ名・画面の表示名は issue に指定があればそれに従い、無ければ issue で問う
- **ライセンス**: `LICENSE` ファイルを作らない。`Cargo.toml` の `license` 欄も書かない
- **構想書 §14「未決定」の項目**: LLM 接続の対応範囲、対応ファイル形式の確定、agent-hub OSS との関係
- **既定バックエンド**: フェーズ0の評価の結果を見て所有者が決める

## 構想書の決めごとの優先

構想書 §8「ライブラリに焼き込む決めごと」（写しは `docs/norms/project.md` 第 2 章。出典必須と同一性の主張は根の `CLAUDE.md`「規範の核」第 3 項・第 4 項）は、issue の指定よりも優先する。issue の指定と食い違うときは実装を止めて issue に書く。

## 確認が要る変更

次は着手の前に確認を取る。確認の取り方は、この repo を運用する環境の文書に従う。所有者に聞かずに進めてよい作業と、所有者に上げる判断の全体は `docs/norms/autonomy.md` に書く。

- 仕様が issue に書かれていない変更
- 構想書の決めごと（§8）や決定事項（§14）に触れる変更
- 後方互換を壊す変更（ライブラリの公開 API・保存形式の変更）
- 規範文書（`docs/norms/`・`docs/roles/`）の変更

フェーズ2以降の機能（構想書「フェーズ計画」§11）は、issue があっても着手の指示が無ければ作らない。構想書の原則は「設計は広く、実装は狭く」で、MVP を著者以外の 1 人が使うまでフェーズ2に着手しない。

## 行動規範

- **不明点は推測で進めない**: 仕様が不明なら issue に質問を書く
- **案件の実データを repo に入れない**: 試験の入力は作った例だけを使う。構想書の想定は機密を含む案件の記録であり、ローカルファーストを原則にしている。公開の repo に書かないものと秘密情報の扱いは `docs/norms/security.md` に従う

## 改訂の記録

| 版 | 日付 | 所有者 | 変更の要旨 | 根拠 |
|---|---|---|---|---|
| v2 | `coder/v2` の tag が指す commit の日付（committer date） | kishibashi3 | push 前の Rust の検査を rustfmt に絞り、Clippy とテストを CI で判定する。CI 成功後に head の固定を宣言する | [issue #69](https://github.com/kishibashi3/ontologic/issues/69) |
| v3 | `coder/v3` の tag が指す commit の日付（committer date） | kishibashi3 | CLI とバックエンドの実測に使う実行ファイルを CI から取得し、取得元のコミットを確認する手順を追加する | [issue #71](https://github.com/kishibashi3/ontologic/issues/71) |

---

読み手: Coder の役割を担う人または AI エージェント、その役割の文書を改訂する人（エンジニア）。

@codex-coder [bridge-codex2] (operator-supervised)
