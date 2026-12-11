#!/usr/bin/env bash
set -euo pipefail

binary=$(realpath "${1:-target/release/ontologic}")
test -x "$binary"

container=$(docker run --detach --network host --read-only \
    --workdir /tmp --mount "type=bind,source=$binary,target=/ontologic,readonly" \
    ubuntu:24.04 sh -ec '
        if command -v node || command -v nodejs || command -v npm; then
            echo "Runtime contains Node.js or npm" >&2
            exit 1
        fi
        echo "Runtime has neither Node.js nor npm"
        exec /ontologic --no-open
    ')
trap 'docker rm -f "$container" >/dev/null' EXIT

for attempt in {1..50}; do
    logs=$(docker logs "$container")
    url=$(printf '%s\n' "$logs" | sed -nE 's|^(http://127\.0\.0\.1:[0-9]+/)$|\1|p')
    if [[ -n "$url" ]]; then
        break
    fi
    if [[ "$(docker inspect --format '{{.State.Running}}' "$container")" != true ]]; then
        break
    fi
    sleep 0.2
done
printf '%s\n' "$logs"
[[ -n "$url" ]]

html=$(curl --fail --silent --show-error --max-time 5 "$url")
[[ "$html" == *'<h1>案件ダッシュボード</h1>'* ]]
[[ "$html" == *'src="/dashboard.js"'* ]]
script=$(curl --fail --silent --show-error --max-time 5 --include "${url}dashboard.js")
[[ "$script" == *'content-type: text/javascript; charset=utf-8'* ]]
[[ "$script" == *'表示できる案件はまだありません。'* ]]
[[ "$(curl --silent --show-error --max-time 5 --output /dev/null --write-out '%{http_code}' "${url}missing")" == 404 ]]
data=$(curl --fail --silent --show-error --max-time 5 "${url}api/dashboard")
jq -e '.version == null and .types == [] and .proposals == [] and .problems == []' <<<"$data"
[[ "$(curl --silent --show-error --max-time 5 --header 'Host: example.invalid' --output /dev/null --write-out '%{http_code}' "${url}api/dashboard")" == 403 ]]
echo 'Release binary served the dashboard, script, and live data.'
