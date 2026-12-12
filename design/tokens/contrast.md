# コントラストの検査

`design/tools/build_tokens.py` が `ontologic.tokens.json` から生成する。手で直さない。
OKLCH を sRGB に変換し（色域の外は切り詰める）、WCAG 2.2 の相対輝度で比を出す。

| 前景 | 背景 | 用途 | 必要 | ライト | ダーク |
|---|---|---|---|---|---|
| `text.default` | `bg.surface` | 本文 | 4.5:1 | 18.35 合格 | 16.89 合格 |
| `text.default` | `bg.canvas` | 本文（地） | 4.5:1 | 16.89 合格 | 17.59 合格 |
| `text.muted` | `bg.surface` | 弱い文字（列見出し・補足） | 4.5:1 | 7.48 合格 | 7.38 合格 |
| `text.muted` | `bg.subtle` | 弱い文字（表の見出しの行） | 4.5:1 | 7.21 合格 | 6.94 合格 |
| `text.faint` | `bg.surface` | 記録なし・名前空間 | 4.5:1 | 5.31 合格 | 5.23 合格 |
| `text.faint` | `bg.selected` | 記録なし（選択中の行） | 4.5:1 | 4.96 合格 | 4.81 合格 |
| `text.faint` | `bg.subtle` | 名前空間（型の個体の一覧） | 4.5:1 | 5.12 合格 | 4.91 合格 |
| `text.muted` | `bg.selected` | IRI・列名（開いた行） | 4.5:1 | 7.00 合格 | 6.79 合格 |
| `accent.text` | `bg.selected` | 出典の札（開いた行） | 4.5:1 | 6.88 合格 | 8.37 合格 |
| `accent.text` | `bg.surface` | リンク・出典の札 | 4.5:1 | 7.35 合格 | 9.10 合格 |
| `accent.text` | `accent.bg` | アクセントの札 | 4.5:1 | 6.88 合格 | 8.37 合格 |
| `text.on-fill` | `accent.fill` | 主ボタンの文字 | 4.5:1 | 5.32 合格 | 5.32 合格 |
| `text.on-fill` | `accent.fill-hover` | 主ボタンの文字（hover） | 4.5:1 | 7.35 合格 | 7.35 合格 |
| `warning.text` | `warning.bg` | 注意の文字 | 4.5:1 | 7.28 合格 | 8.50 合格 |
| `danger.text` | `danger.bg` | エラーの文字 | 4.5:1 | 5.99 合格 | 7.34 合格 |
| `success.text` | `success.bg` | 成功の文字 | 4.5:1 | 7.23 合格 | 8.34 合格 |
| `border.strong` | `bg.surface` | 入力欄の枠 | 3.0:1 | 3.51 合格 | 3.46 合格 |
| `focus.ring` | `bg.surface` | フォーカスの輪 | 3.0:1 | 5.32 合格 | 9.10 合格 |
| `focus.ring` | `bg.canvas` | フォーカスの輪（地） | 3.0:1 | 4.90 合格 | 9.47 合格 |
| `accent.fill` | `bg.surface` | 棒・主ボタンの塗り | 3.0:1 | 5.32 合格 | 3.45 合格 |
| `warning.fill` | `bg.surface` | 注意のアイコン | 3.0:1 | 3.40 合格 | 7.87 合格 |
| `danger.fill` | `bg.surface` | エラーのアイコン | 3.0:1 | 4.68 合格 | 3.92 合格 |
| `success.fill` | `bg.surface` | 成功のアイコン | 3.0:1 | 3.64 合格 | 5.04 合格 |
| `seal.text` | `bg.surface` | 確定の印の文字 | 4.5:1 | 5.91 合格 | 11.59 合格 |
| `seal.fill` | `bg.surface` | 確定の印の輪 | 3.0:1 | 4.51 合格 | 5.78 合格 |
| `seal.text` | `seal.bg` | 確定の印の文字（印の地） | 4.5:1 | 5.44 合格 | 9.59 合格 |
| `proposal.text` | `bg.surface` | 提案の文字 | 4.5:1 | 7.48 合格 | 10.50 合格 |
| `proposal.text` | `bg.selected` | 提案の文字（選択中の行） | 4.5:1 | 7.00 合格 | 9.67 合格 |
| `proposal.text` | `bg.hover` | 提案の文字（ホバー中の行） | 4.5:1 | 6.88 合格 | 9.87 合格 |
| `proposal.line` | `bg.surface` | 提案の点線 | 3.0:1 | 3.51 合格 | 3.46 合格 |
| `text.default` | `accent.bg` | 選んだ行・引いた原文の行の文字 | 4.5:1 | 17.17 合格 | 15.55 合格 |
| `text.default` | `warning.bg` | 名前が同じ行の文字（問題解決） | 4.5:1 | 17.12 合格 | 13.76 合格 |
| `warning.text` | `bg.surface` | 注意の文字（地の上） | 4.5:1 | 7.80 合格 | 10.44 合格 |
| `danger.text` | `bg.surface` | エラーの文字（地の上） | 4.5:1 | 6.39 合格 | 8.81 合格 |
| `success.text` | `bg.surface` | 成功の文字（地の上） | 4.5:1 | 7.60 合格 | 10.50 合格 |
| `text.muted` | `bg.canvas` | 副題・補足（地の上） | 4.5:1 | 6.88 合格 | 7.69 合格 |
| `text.faint` | `bg.canvas` | 弱い文字（目次・地の上） | 4.5:1 | 4.88 合格 | 5.44 合格 |
| `text.default` | `bg.subtle` | 全体図の帯（記録・ゲート・横断）の中の文字 | 4.5:1 | 17.70 合格 | 15.87 合格 |
| `seal.text` | `bg.selected` | 確定の印の文字（選択中の行） | 4.5:1 | 5.53 合格 | 10.66 合格 |
| `seal.fill` | `bg.selected` | 確定の印の輪（選択中の行） | 3.0:1 | 4.22 合格 | 5.32 合格 |
| `warning.text` | `bg.selected` | 食い違いの札の文字（選択中の行） | 4.5:1 | 7.30 合格 | 9.61 合格 |
| `warning.fill` | `bg.selected` | 食い違いの札のアイコン（選択中の行） | 3.0:1 | 3.18 合格 | 7.25 合格 |
| `accent.fill` | `bg.selected` | 選択中の行の左の線 | 3.0:1 | 4.98 合格 | 3.17 合格 |
| `accent.fill` | `bg.subtle` | 全体図の主な流れの線（記録・ゲートの帯の上） | 3.0:1 | 5.13 合格 | 3.24 合格 |
| `border.strong` | `bg.subtle` | 全体図のフェーズ2以降の箱と線（帯の上） | 3.0:1 | 3.39 合格 | 3.25 合格 |
| `text.muted` | `bg.surface` | 全体図の画面の間の移動の線と矢印 | 3.0:1 | 7.48 合格 | 7.38 合格 |
| `accent.text` | `bg.subtle` | WBS の親作業の出典 | 4.5:1 | 7.09 合格 | 8.55 合格 |
| `text.muted` | `bg.subtle` | WBS の親作業の番号・出典の行番号 | 4.5:1 | 7.21 合格 | 6.94 合格 |
| `text.default` | `bg.selected` | WBS の選択行・引用行の文字 | 4.5:1 | 17.17 合格 | 15.55 合格 |
| `border.strong` | `bg.selected` | WBS の選択行の枝線 | 3.0:1 | 3.29 合格 | 3.18 合格 |
| `focus.ring` | `bg.subtle` | WBS の親作業のフォーカス | 3.0:1 | 5.13 合格 | 8.55 合格 |
| `focus.ring` | `bg.selected` | WBS の選択行のフォーカス | 3.0:1 | 4.98 合格 | 8.37 合格 |
