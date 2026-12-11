#!/usr/bin/env bash
set -euo pipefail

web=crates/ontologic-cli/web
fixture=$(mktemp -d)
trap 'rm -rf "$fixture"' EXIT
node "$web/node_modules/typescript/lib/tsc.js" --project "$web/tsconfig.json" --outDir "$fixture"
cp "$web/dashboard.test.html" "$fixture/"
dom=$("${CHROME_BIN:-google-chrome}" --headless --no-sandbox --disable-gpu \
    --user-data-dir="$fixture/profile" --dump-dom "file://$fixture/dashboard.test.html")
printf '%s\n' "$dom"
grep -q '<output id="result">PASS</output>' <<<"$dom"
