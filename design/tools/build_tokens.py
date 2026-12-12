#!/usr/bin/env python3
"""Generate CSS variables and a WCAG contrast report from the DTCG tokens.

Usage (from the repo root):
    python3 design/tools/build_tokens.py

Reads  design/tokens/ontologic.tokens.json (the source of truth)
Writes design/tokens/tokens.css      (generated, do not edit)
       design/tokens/contrast.md     (generated, do not edit)

Standard library only. Layers:
    primitive.*        -> --p-<path>          (raw values)
    role.color.light.* -> --color-<path>      (:root / [data-theme="light"])
    role.color.dark.*  -> --color-<path>      ([data-theme="dark"] / prefers-color-scheme: dark)
    role.* (others)    -> --<path>            (reference primitives)
    component.*        -> --<path>            (reference roles only)

Checks (exit 1 on failure): unresolved or cyclic references, the layer rule
above, colors with alpha or a color space other than oklch, component CSS
under design/mocks/ that reads --p-* variables, and the contrast pairs.
"""

import json
import math
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
SOURCE = ROOT / "tokens" / "ontologic.tokens.json"
CSS_OUT = ROOT / "tokens" / "tokens.css"
CONTRAST_OUT = ROOT / "tokens" / "contrast.md"
REF = re.compile(r"^\{([^}]+)\}$")


def flatten(node, path=()):
    if isinstance(node, dict) and "$value" in node:
        yield path, node
        return
    if isinstance(node, dict):
        for key, child in node.items():
            if not key.startswith("$"):
                yield from flatten(child, path + (key,))


def var_name(path):
    layer, *rest = path
    if layer == "primitive":
        return "--p-" + "-".join(rest)
    if layer == "role" and rest[0] == "color":
        return "--color-" + "-".join(rest[2:])
    return "--" + "-".join(rest)


def css_value(token, tokens):
    value = token["$value"]
    if isinstance(value, str):
        match = REF.match(value)
        if match:
            target = tuple(match.group(1).split("."))
            if target not in tokens:
                sys.exit(f"unresolved reference {value}")
            return f"var({var_name(target)})"
        return value
    kind = token.get("$type")
    if kind == "color":
        l, c, h = value["components"]
        return f"oklch({l * 100:.1f}% {c:.3f} {h:g})"
    if kind == "dimension":
        return f"{value['value']}{value['unit']}"
    if kind == "fontFamily":
        return ", ".join(f'"{f}"' if " " in f else f for f in value)
    if kind == "shadow":
        dims = [f"{value[k]['value']}{value[k]['unit']}" for k in ("offsetX", "offsetY", "blur", "spread")]
        return " ".join(dims + [value["color"]])
    return str(value)


def ref_target(token):
    """Return the referenced path if the token's value is a reference, else None."""
    value = token["$value"]
    if isinstance(value, str):
        match = REF.match(value)
        if match:
            return tuple(match.group(1).split("."))
    return None


def resolve_color(path, tokens):
    seen = [path]
    token = tokens[path]
    while (target := ref_target(token)) is not None:
        if target in seen:
            sys.exit("reference cycle: " + " -> ".join(".".join(p) for p in seen + [target]))
        if target not in tokens:
            sys.exit(f"unresolved reference {token['$value']}")
        seen.append(target)
        token = tokens[target]
    return token["$value"]["components"]


def check_tokens(tokens):
    """Fail on what the CSS output would silently get wrong."""
    errors = []
    for path, token in tokens.items():
        name = ".".join(path)
        value = token["$value"]
        target = ref_target(token)
        if target is not None:
            if target not in tokens:
                errors.append(f"{name}: unresolved reference {value}")
                continue
            # Layer rule: role -> primitive (or role), component -> role only.
            if path[0] == "component" and target[0] != "role":
                errors.append(f"{name}: component token must reference the role layer, not {'.'.join(target)}")
            if path[0] == "primitive":
                errors.append(f"{name}: primitive token must hold a raw value, not a reference")
            if path[0] == "role" and target[0] == "component":
                errors.append(f"{name}: role token must not reference the component layer")
            if token.get("$type") == "color":
                resolve_color(path, tokens)  # exits on a cycle
        elif token.get("$type") == "color" and isinstance(value, dict):
            alpha = value.get("alpha", 1)
            if alpha != 1:
                errors.append(f"{name}: alpha {alpha} is not supported (the CSS output and the contrast check assume opaque colors)")
            if value.get("colorSpace") != "oklch":
                errors.append(f"{name}: colorSpace must be oklch")
    if errors:
        sys.exit("token errors:\n  " + "\n  ".join(errors))


def check_component_css(paths):
    """Component CSS must not read primitive variables (--p-*)."""
    errors = []
    for css in paths:
        for number, line in enumerate(css.read_text().splitlines(), 1):
            if "var(--p-" in line:
                errors.append(f"{css.relative_to(ROOT.parent)}:{number}: references a primitive variable")
    if errors:
        sys.exit("layer errors:\n  " + "\n  ".join(errors))


def oklch_to_linear_srgb(l, c, h):
    a = c * math.cos(math.radians(h))
    b = c * math.sin(math.radians(h))
    l_ = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3
    m_ = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3
    s_ = (l - 0.0894841775 * a - 1.2914855480 * b) ** 3
    rgb = (
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_,
    )
    return [min(max(v, 0.0), 1.0) for v in rgb]  # clip to the sRGB gamut


def luminance(components):
    r, g, b = oklch_to_linear_srgb(*components)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(fg, bg):
    hi, lo = sorted((luminance(fg), luminance(bg)), reverse=True)
    return (hi + 0.05) / (lo + 0.05)


# (foreground, background, required ratio, use)
PAIRS = [
    ("text.default", "bg.surface", 4.5, "本文"),
    ("text.default", "bg.canvas", 4.5, "本文（地）"),
    ("text.muted", "bg.surface", 4.5, "弱い文字（列見出し・補足）"),
    ("text.muted", "bg.subtle", 4.5, "弱い文字（表の見出しの行）"),
    ("text.faint", "bg.surface", 4.5, "記録なし・名前空間"),
    ("text.faint", "bg.selected", 4.5, "記録なし（選択中の行）"),
    ("text.faint", "bg.subtle", 4.5, "名前空間（型の個体の一覧）"),
    ("text.muted", "bg.selected", 4.5, "IRI・列名（開いた行）"),
    ("accent.text", "bg.selected", 4.5, "出典の札（開いた行）"),
    ("accent.text", "bg.surface", 4.5, "リンク・出典の札"),
    ("accent.text", "accent.bg", 4.5, "アクセントの札"),
    ("text.on-fill", "accent.fill", 4.5, "主ボタンの文字"),
    ("text.on-fill", "accent.fill-hover", 4.5, "主ボタンの文字（hover）"),
    ("warning.text", "warning.bg", 4.5, "注意の文字"),
    ("danger.text", "danger.bg", 4.5, "エラーの文字"),
    ("success.text", "success.bg", 4.5, "成功の文字"),
    ("border.strong", "bg.surface", 3.0, "入力欄の枠"),
    ("focus.ring", "bg.surface", 3.0, "フォーカスの輪"),
    ("focus.ring", "bg.canvas", 3.0, "フォーカスの輪（地）"),
    ("accent.fill", "bg.surface", 3.0, "棒・主ボタンの塗り"),
    ("warning.fill", "bg.surface", 3.0, "注意のアイコン"),
    ("danger.fill", "bg.surface", 3.0, "エラーのアイコン"),
    ("success.fill", "bg.surface", 3.0, "成功のアイコン"),
    ("seal.text", "bg.surface", 4.5, "確定の印の文字"),
    ("seal.fill", "bg.surface", 3.0, "確定の印の輪"),
    ("seal.text", "seal.bg", 4.5, "確定の印の文字（印の地）"),
    ("proposal.text", "bg.surface", 4.5, "提案の文字"),
    ("proposal.text", "bg.selected", 4.5, "提案の文字（選択中の行）"),
    ("proposal.text", "bg.hover", 4.5, "提案の文字（ホバー中の行）"),
    ("proposal.line", "bg.surface", 3.0, "提案の点線"),
    ("text.default", "accent.bg", 4.5, "選んだ行・引いた原文の行の文字"),
    ("text.default", "warning.bg", 4.5, "名前が同じ行の文字（問題解決）"),
    ("warning.text", "bg.surface", 4.5, "注意の文字（地の上）"),
    ("danger.text", "bg.surface", 4.5, "エラーの文字（地の上）"),
    ("success.text", "bg.surface", 4.5, "成功の文字（地の上）"),
    # 画面の全体図と枠の見本（design/mocks/overview/）で使う組（#220）
    ("text.muted", "bg.canvas", 4.5, "副題・補足（地の上）"),
    ("text.faint", "bg.canvas", 4.5, "弱い文字（目次・地の上）"),
    ("text.default", "bg.subtle", 4.5, "全体図の帯（記録・ゲート・横断）の中の文字"),
    ("seal.text", "bg.selected", 4.5, "確定の印の文字（選択中の行）"),
    ("seal.fill", "bg.selected", 3.0, "確定の印の輪（選択中の行）"),
    ("warning.text", "bg.selected", 4.5, "食い違いの札の文字（選択中の行）"),
    ("warning.fill", "bg.selected", 3.0, "食い違いの札のアイコン（選択中の行）"),
    ("accent.fill", "bg.selected", 3.0, "選択中の行の左の線"),
    ("accent.fill", "bg.subtle", 3.0, "全体図の主な流れの線（記録・ゲートの帯の上）"),
    ("border.strong", "bg.subtle", 3.0, "全体図のフェーズ2以降の箱と線（帯の上）"),
    ("text.muted", "bg.surface", 3.0, "全体図の画面の間の移動の線と矢印"),
    ("accent.text", "bg.subtle", 4.5, "WBS の親作業の出典"),
    ("text.muted", "bg.subtle", 4.5, "WBS の親作業の番号・出典の行番号"),
    ("text.default", "bg.selected", 4.5, "WBS の選択行・引用行の文字"),
    ("border.strong", "bg.selected", 3.0, "WBS の選択行の枝線"),
    ("focus.ring", "bg.subtle", 3.0, "WBS の親作業のフォーカス"),
    ("focus.ring", "bg.selected", 3.0, "WBS の選択行のフォーカス"),
]
# rule.default・rule.strong（罫）は節と行を区切る飾りの線で、意味を持たないため検査の組に入れない。
# 区切りの意味は見出しの文字と余白で伝える。


def main():
    data = json.loads(SOURCE.read_text())
    tokens = dict(flatten(data))
    check_tokens(tokens)
    check_component_css(sorted((ROOT / "mocks").rglob("*.css")))

    lines = ["/* Generated by design/tools/build_tokens.py from ontologic.tokens.json. Do not edit. */", ""]
    lines.append(":root {")
    for path, token in tokens.items():
        if path[0] == "primitive":
            lines.append(f"  {var_name(path)}: {css_value(token, tokens)};")
    lines.append("}")
    lines.append("")

    def scheme_block(selector, scheme, indent="  "):
        out = [f"{selector} {{", f"{indent}color-scheme: {scheme};"]
        for path, token in tokens.items():
            if path[:3] == ("role", "color", scheme):
                out.append(f"{indent}{var_name(path)}: {css_value(token, tokens)};")
        out.append("}")
        return out

    lines += scheme_block(':root,\n[data-theme="light"]', "light")
    lines.append("")
    lines += scheme_block('[data-theme="dark"]', "dark")
    lines.append("")
    lines.append("@media (prefers-color-scheme: dark) {")
    lines += ["  " + l for l in scheme_block(':root:not([data-theme="light"])', "dark")]
    lines.append("}")
    lines.append("")
    lines.append(":root {")
    for path, token in tokens.items():
        if (path[0] == "role" and path[1] != "color") or path[0] == "component":
            lines.append(f"  {var_name(path)}: {css_value(token, tokens)};")
    lines.append("}")
    CSS_OUT.write_text("\n".join(lines) + "\n")

    report = [
        "# コントラストの検査",
        "",
        "`design/tools/build_tokens.py` が `ontologic.tokens.json` から生成する。手で直さない。",
        "OKLCH を sRGB に変換し（色域の外は切り詰める）、WCAG 2.2 の相対輝度で比を出す。",
        "",
        "| 前景 | 背景 | 用途 | 必要 | ライト | ダーク |",
        "|---|---|---|---|---|---|",
    ]
    failed = []
    for fg, bg, need, use in PAIRS:
        cells = []
        for scheme in ("light", "dark"):
            f = resolve_color(("role", "color", scheme) + tuple(fg.split(".")), tokens)
            b = resolve_color(("role", "color", scheme) + tuple(bg.split(".")), tokens)
            ratio = contrast(f, b)
            ok = ratio >= need
            if not ok:
                failed.append(f"{scheme} {fg} on {bg}: {ratio:.2f} < {need}")
            cells.append(f"{ratio:.2f} {'合格' if ok else '**不合格**'}")
        report.append(f"| `{fg}` | `{bg}` | {use} | {need}:1 | {cells[0]} | {cells[1]} |")
    CONTRAST_OUT.write_text("\n".join(report) + "\n")

    print(f"wrote {CSS_OUT.relative_to(ROOT.parent)} and {CONTRAST_OUT.relative_to(ROOT.parent)}")
    if failed:
        print("contrast failures:\n  " + "\n  ".join(failed))
        sys.exit(1)


if __name__ == "__main__":
    main()
