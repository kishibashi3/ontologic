# コントラストの検査

`design/tools/build_tokens.py` が `ontologic.tokens.json` から生成する。手で直さない。
OKLCH を sRGB に変換し（色域の外は切り詰める）、WCAG 2.2 の相対輝度で比を出す。

| 前景 | 背景 | 用途 | 必要 | ライト | ダーク |
|---|---|---|---|---|---|
| `text.default` | `bg.surface` | 本文 | 4.5:1 | 18.36 合格 | 16.89 合格 |
| `text.default` | `bg.canvas` | 本文（地） | 4.5:1 | 16.89 合格 | 17.59 合格 |
| `text.muted` | `bg.surface` | 弱い文字（列見出し・補足） | 4.5:1 | 7.49 合格 | 7.38 合格 |
| `text.muted` | `bg.subtle` | 弱い文字（表の見出しの行） | 4.5:1 | 7.22 合格 | 6.93 合格 |
| `text.faint` | `bg.surface` | 記録なし・名前空間 | 4.5:1 | 5.31 合格 | 5.22 合格 |
| `text.faint` | `bg.selected` | 記録なし（選択中の行） | 4.5:1 | 5.00 合格 | 4.69 合格 |
| `text.faint` | `bg.subtle` | 名前空間（型の個体の一覧） | 4.5:1 | 5.12 合格 | 4.91 合格 |
| `text.muted` | `bg.selected` | IRI・列名（開いた行） | 4.5:1 | 7.05 合格 | 6.63 合格 |
| `accent.text` | `bg.selected` | 出典の札（開いた行） | 4.5:1 | 6.48 合格 | 8.19 合格 |
| `accent.text` | `bg.surface` | リンク・出典の札 | 4.5:1 | 6.88 合格 | 9.11 合格 |
| `accent.text` | `accent.bg` | アクセントの札 | 4.5:1 | 6.48 合格 | 8.19 合格 |
| `text.on-fill` | `accent.fill` | 主ボタンの文字 | 4.5:1 | 4.97 合格 | 4.97 合格 |
| `text.on-fill` | `accent.fill-hover` | 主ボタンの文字（hover） | 4.5:1 | 6.88 合格 | 6.88 合格 |
| `warning.text` | `warning.bg` | 注意の文字 | 4.5:1 | 7.28 合格 | 8.50 合格 |
| `danger.text` | `danger.bg` | エラーの文字 | 4.5:1 | 5.95 合格 | 7.36 合格 |
| `success.text` | `success.bg` | 成功の文字 | 4.5:1 | 7.23 合格 | 8.34 合格 |
| `border.strong` | `bg.surface` | 入力欄の枠 | 3.0:1 | 3.52 合格 | 3.46 合格 |
| `focus.ring` | `bg.surface` | フォーカスの輪 | 3.0:1 | 4.97 合格 | 9.11 合格 |
| `focus.ring` | `bg.canvas` | フォーカスの輪（地） | 3.0:1 | 4.57 合格 | 9.49 合格 |
| `accent.fill` | `bg.surface` | 棒・主ボタンの塗り | 3.0:1 | 4.97 合格 | 3.70 合格 |
| `warning.fill` | `bg.surface` | 注意のアイコン | 3.0:1 | 3.40 合格 | 7.88 合格 |
| `danger.fill` | `bg.surface` | エラーのアイコン | 3.0:1 | 4.65 合格 | 3.95 合格 |
| `success.fill` | `bg.surface` | 成功のアイコン | 3.0:1 | 3.64 合格 | 5.04 合格 |
| `danger.text` | `bg.surface` | 欄の下のエラー文・行の注記（取り込み） | 4.5:1 | 6.36 合格 | 8.86 合格 |
| `success.text` | `bg.surface` | 完了のアイコン（取り込みの進み具合） | 3.0:1 | 7.60 合格 | 10.50 合格 |
| `accent.text` | `bg.subtle` | 提案の印（下の帯） | 4.5:1 | 6.63 合格 | 8.56 合格 |
| `text.muted` | `bg.canvas` | 状態の一覧の札・副題（地） | 4.5:1 | 6.89 合格 | 7.68 合格 |
