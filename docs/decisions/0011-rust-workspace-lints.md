# 0011 Rust の作業場の lint の値と CI の組み立て

| 項目 | 内容 |
|---|---|
| 状態 | 採用 |
| 日付 | 2026-12-09 |
| 決めた人 | 役割名 `@ontologic-coder`（提案）。承認は PR のレビュー（`@reviewer`）と merge の担当 |
| 出典 | issue #1、決定の記録 0005 |

## 問い

決定 0005 が「`unwrap` は原則禁止、`unsafe` は禁止、許すときは理由を書く」と決めた。issue #1 は値の選び方（`expect_used` も禁止するか等）を実装者に委ねた。lint の値と CI の組み立てをどうするか。

## 選択肢

- `expect_used` を許す: 失敗の理由を書いた panic は許す。0005 の「失敗を黙って panic にしない」と緩く衝突する
- `expect_used` も `deny` にする（テストを除く）: ライブラリの失敗は必ず `Result` で呼び出し側に返る
- CI を 1 つの job にまとめる / 検査ごとの job に分ける: 分けると、どの検査が落ちたかが status check の名前で分かる
- 外部の GitHub Action（toolchain の導入用）を使う / runner に入っている rustup を使う: 外部の action は供給元を増やす

## 決定

- `[workspace.lints.rust] unsafe_code = "forbid"`、`[workspace.lints.clippy] unwrap_used = "deny"`・`expect_used = "deny"`・`allow_attributes_without_reason = "deny"`。全 crate が `[lints] workspace = true` で受ける（バイナリ crate も含む）
- `clippy.toml` で `allow-unwrap-in-tests = true`・`allow-expect-in-tests = true`（テストのコードだけ許す）
- CI の job は `fmt`・`clippy`・`test` の 3 つに分け、toolchain は runner の rustup（stable）を使う。使う外部の action は `actions/checkout` だけ
- `rustfmt.toml` は置かない（既定のまま）

## 根拠

`expect` は `unwrap` と同じく panic に至る道で、メッセージの有無だけが違う。0005 の趣旨（失敗を呼び出し側に返す。構想書 §8「衝突は必ず表面化させる」）に合わせ、同じ扱いにした。検査ごとに job を分けると、必須の status check の名前から落ちた検査が分かる。外部の action を増やさないのは `docs/norms/security.md` 第 6 章（依存を増やさない）に沿うため。

## 帰結

- ライブラリに `expect` が要る箇所は、`#[allow(clippy::expect_used, reason = "...")]` で理由を書いて許す
- 必須の status check は job 名 `fmt`・`clippy`・`test`
- 見直しの条件: `expect_used` の禁止が実装の妨げになると繰り返し報告されたとき
