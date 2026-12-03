#!/usr/bin/env bash
# 控制台验收脚本：把设计文档 15.3 里能脱离浏览器跑的条目自动化。
#
# 用法：
#   ELTDX_BIN=./target/debug/eltdx scripts/verification/console_acceptance.sh
#   ELTDX_ACCEPTANCE_PORT=8890 ...（默认 8890）
#   ELTDX_ACCEPTANCE_SKIP_NETWORK=1 ...（无外网时跳过板块检查）
#
# 覆盖：冷启动健康检查、首页快照、CSV 导出、接出闸门 404、备份/恢复、
# 真实板块、自检、WS 一次性票据。浏览器专属项（改端口重启、局域网令牌、
# 实时演示动画）不在这里跑。
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BIN="${ELTDX_BIN:-$ROOT/target/debug/eltdx}"
PORT="${ELTDX_ACCEPTANCE_PORT:-8890}"
BASE="http://127.0.0.1:$PORT"
DIR="$(mktemp -d)"
PASS=0
FAIL=0

cleanup() {
  if [ -n "${PID:-}" ]; then
    kill "$PID" 2>/dev/null || true
    wait "$PID" 2>/dev/null || true
  fi
  rm -rf "$DIR"
}
trap cleanup EXIT

if [ ! -x "$BIN" ]; then
  echo "找不到可执行文件：$BIN（先运行 cargo build -p eltdx-app）" >&2
  exit 2
fi

record() { # name expected actual
  if [ "$2" = "$3" ]; then
    printf 'PASS  %-28s %s\n' "$1" "$3"
    PASS=$((PASS + 1))
  else
    printf 'FAIL  %-28s 期望 %s，实际 %s\n' "$1" "$2" "$3"
    FAIL=$((FAIL + 1))
  fi
}

ELTDX_DATA_DIR="$DIR" "$BIN" console --no-open --port "$PORT" >"$DIR/log" 2>&1 &
PID=$!
for _ in $(seq 1 40); do
  if [ "$(curl -s -m 1 -o /dev/null -w '%{http_code}' "$BASE/api/health" || true)" = "200" ]; then
    break
  fi
  sleep 1
done

TOKEN="$(grep -o '访问令牌: [0-9a-f]*' "$DIR/log" | awk '{print $2}')"
if [ -z "$TOKEN" ]; then
  echo "控制台没有启动成功，日志：" >&2
  tail -20 "$DIR/log" >&2
  exit 1
fi
curl -s -m 5 -c "$DIR/cookies" -o /dev/null "$BASE/?token=$TOKEN"

get() { # path
  curl -s -m 120 -b "$DIR/cookies" "$BASE$1"
}
code() { # method path [body]
  if [ -n "${3:-}" ]; then
    curl -s -m 120 -b "$DIR/cookies" -H "Origin: $BASE" -H 'Content-Type: application/json' \
      -X "$1" -d "$3" -o /dev/null -w '%{http_code}' "$BASE$2"
  else
    curl -s -m 120 -b "$DIR/cookies" -o /dev/null -w '%{http_code}' "$BASE$2"
  fi
}

record "health" "200" "$(curl -s -m 5 -o /dev/null -w '%{http_code}' "$BASE/api/health")"
record "overview" "200" "$(code GET /api/overview)"
record "csv export" "200" "$(code GET '/api/export/klines?code=sh600519')"

record "rest on -> data" "200" "$(code GET '/api/data/klines?code=sh600519')"
record "rest off toggle" "200" "$(code PUT /api/egress/rest '{"enabled":false}')"
record "rest off -> 404" "404" "$(code GET '/api/data/klines?code=sh600519')"
record "rest on toggle" "200" "$(code PUT /api/egress/rest '{"enabled":true}')"

BACKUP="$(curl -s -m 120 -b "$DIR/cookies" -H "Origin: $BASE" \
  -H 'Content-Type: application/json' -X POST -d '{}' "$BASE/api/backup")"
NAME="$(printf '%s' "$BACKUP" | python3 -c 'import json,sys;print(json.load(sys.stdin).get("name",""))' 2>/dev/null)"
record "backup created" "yes" "$([ -n "$NAME" ] && echo yes || echo no)"
record "backup listed" "yes" "$(get /api/backups | grep -qF "$NAME" && echo yes || echo no)"
record "restore" "200" "$(code POST /api/restore "{\"file\":\"$NAME\"}")"

record "selfcheck" "3" "$(get /api/selfcheck | python3 -c 'import json,sys;print(len(json.load(sys.stdin).get("items",[])))' 2>/dev/null)"
record "ws ticket" "200" "$(code POST /api/ws-ticket '{}')"

if [ "${ELTDX_ACCEPTANCE_SKIP_NETWORK:-0}" = "1" ]; then
  printf 'SKIP  %-28s 按环境变量跳过\n' "boards concept"
else
  BOARDS="$(get '/api/boards?category=概念&limit=3' | python3 -c 'import json,sys;print(len(json.load(sys.stdin).get("items",[])))' 2>/dev/null)"
  record "boards concept" "yes" "$([ "${BOARDS:-0}" -gt 0 ] && echo yes || echo no)"
fi

echo "----"
echo "通过 $PASS 项，失败 $FAIL 项"
[ "$FAIL" -eq 0 ]
