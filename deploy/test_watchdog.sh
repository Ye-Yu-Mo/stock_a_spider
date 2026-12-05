#!/bin/bash
# spider_watch.sh 的纯函数自测（CI 与本地均可跑，不依赖 docker/flock/curl）。
set -u

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# shellcheck source=deploy/spider_watch.sh
source "$SCRIPT_DIR/spider_watch.sh"

FAIL=0
TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/spider_watch_test.XXXXXX")
trap 'rm -rf "$TMP_DIR"' EXIT

fail() {
  echo "FAIL: $*" >&2
  FAIL=1
}

assert_eq() {
  local desc=$1 want=$2 got=$3
  if [[ "$want" != "$got" ]]; then
    fail "$desc: want '$want' got '$got'"
  fi
}

assert_contains() {
  local desc=$1 needle=$2 haystack=$3
  if [[ "$haystack" != *"$needle"* ]]; then
    fail "$desc: 输出不含 '$needle'（实际: '$haystack'）"
  fi
}

# 布尔函数 → 1/0
run_bool() {
  if "$@"; then echo 1; else echo 0; fi
}

# ---------------------------------------------------------------- 时间解析

assert_eq "hm_to_min 09:30" 570 "$(hm_to_min 09:30)"
assert_eq "hm_to_min 09:30:00" 570 "$(hm_to_min 09:30:00)"
assert_eq "hm_to_min 13:00" 780 "$(hm_to_min 13:00)"
if hm_to_min "25:99" >/dev/null 2>&1; then
  fail "hm_to_min 应拒绝非法值"
fi

# ---------------------------------------------------------------- freshness_due
# mo=570(09:30) mc=690(11:30) ao=780(13:00) ac=900(15:00) grace=300

FD="freshness_due 2026-12-07 1"
assert_eq "09:29 not due" 0 "$(run_bool $FD 09:29 570 690 780 900 '' 300)"
assert_eq "09:34 宽限内 not due" 0 "$(run_bool $FD 09:34 570 690 780 900 '' 300)"
assert_eq "09:36 due" 1 "$(run_bool $FD 09:36 570 690 780 900 '' 300)"
assert_eq "11:29 due" 1 "$(run_bool $FD 11:29 570 690 780 900 '' 300)"
assert_eq "11:30 收盘 not due" 0 "$(run_bool $FD 11:30 570 690 780 900 '' 300)"
assert_eq "12:00 午休 not due" 0 "$(run_bool $FD 12:00 570 690 780 900 '' 300)"
assert_eq "13:02 宽限内 not due" 0 "$(run_bool $FD 13:02 570 690 780 900 '' 300)"
assert_eq "13:10 due" 1 "$(run_bool $FD 13:10 570 690 780 900 '' 300)"
assert_eq "15:00 收盘 not due" 0 "$(run_bool $FD 15:00 570 690 780 900 '' 300)"
assert_eq "周末 not due" 0 "$(run_bool freshness_due 2026-12-06 6 10:00 570 690 780 900 '' 300)"
assert_eq "周日 not due" 0 "$(run_bool freshness_due 2026-12-07 7 10:00 570 690 780 900 '' 300)"
assert_eq "节假日 not due" 0 "$(run_bool freshness_due 2026-12-07 1 10:00 570 690 780 900 $'2026-12-07\n2026-12-08' 300)"
assert_eq "非节假日 due" 1 "$(run_bool freshness_due 2026-12-07 1 10:00 570 690 780 900 $'2026-12-08' 300)"

# ---------------------------------------------------------------- assess

assert_eq "健康" "" "$(assess 1 1 1 100 180)"
assert_eq "进程挂了" "process_down" "$(assess 0 1 0 0 180)"
assert_eq "PG 挂了" "pg_down" "$(assess 1 0 0 0 180)"
assert_eq "stale" "stale_ticks(age=400s)" "$(assess 1 1 1 400 180)"
assert_eq "组合" "process_down,pg_down,stale_ticks(age=400s)" "$(assess 0 0 1 400 180)"
assert_eq "非时段不判 stale" "" "$(assess 1 1 0 400 180)"
assert_eq "未知 age(-1) 不判 stale" "" "$(assess 1 1 1 -1 180)"

# ---------------------------------------------------------------- 告警状态机

assert_eq "失败 1 次 none" "none" "$(alert_decision 1 0 0 1000 3 1800)"
assert_eq "失败 2 次 none" "none" "$(alert_decision 2 0 0 1000 3 1800)"
assert_eq "失败 3 次 alert" "alert" "$(alert_decision 3 0 0 1000 3 1800)"
assert_eq "冷却内 none" "none" "$(alert_decision 3 1 1000 1100 3 1800)"
assert_eq "冷却到期 repeat" "repeat" "$(alert_decision 3 1 1000 3000 3 1800)"

assert_eq "恢复通知" "recovery" "$(recovery_decision 1 1)"
assert_eq "健康未告警 none" "none" "$(recovery_decision 1 0)"
assert_eq "不健康 none" "none" "$(recovery_decision 0 1)"

# ---------------------------------------------------------------- 配置解析

CFG="$TMP_DIR/config.toml"
cat > "$CFG" <<'EOF'
holidays = [
  "2026-10-01",  # 国庆
  "2026-10-02",
]

[trading_hours]
morning_open = "09:15:00"
morning_close = "11:45:00"
afternoon_open = "12:45:00"
afternoon_close = "15:15:00"
EOF

assert_eq "parse_trading_hours 自定义" \
  "09:15:00 11:45:00 12:45:00 15:15:00" \
  "$(parse_trading_hours "$CFG")"
assert_eq "parse_holidays" \
  $'2026-10-01\n2026-10-02' \
  "$(parse_holidays "$CFG")"
assert_eq "parse_trading_hours 缺文件用缺省" \
  "09:30 11:30 13:00 15:00" \
  "$(parse_trading_hours "$TMP_DIR/missing.toml")"
assert_eq "parse_holidays 缺文件为空" "" "$(parse_holidays "$TMP_DIR/missing.toml")"

BADCFG="$TMP_DIR/bad.toml"
cat > "$BADCFG" <<'EOF'
[trading_hours]
morning_open = "99:99"
EOF
assert_eq "非法时间回退缺省" \
  "09:30 11:30 13:00 15:00" \
  "$(parse_trading_hours "$BADCFG")"

# ---------------------------------------------------------------- 状态文件

WATCH_STATE_FILE="$TMP_DIR/state"
state_save 2 1 12345
state_load
assert_eq "state failures 往返" 2 "$STATE_FAILURES"
assert_eq "state alerted 往返" 1 "$STATE_ALERTED"
assert_eq "state last_alert 往返" 12345 "$STATE_LAST_ALERT_EPOCH"

WATCH_STATE_FILE="$TMP_DIR/missing_state"
rm -f "$WATCH_STATE_FILE"
state_load
assert_eq "缺失状态文件 failures=0" 0 "$STATE_FAILURES"
assert_eq "缺失状态文件 alerted=0" 0 "$STATE_ALERTED"
assert_eq "缺失状态文件 last=0" 0 "$STATE_LAST_ALERT_EPOCH"

# ---------------------------------------------------------------- 消息构造

TEXT=$(build_alert_text alert leaf 2026-12-05T00:00:00Z "process_down" "exit=0")
assert_contains "消息含主机" "leaf" "$TEXT"
assert_contains "消息含时间" "2026-12-05T00:00:00Z" "$TEXT"
assert_contains "消息含问题" "process_down" "$TEXT"
assert_contains "消息含 start 结果" "exit=0" "$TEXT"

# ---------------------------------------------------------------- --test-alert 无 webhook

OUT=$(HOME="$TMP_DIR" LARK_WEBHOOK= bash "$SCRIPT_DIR/spider_watch.sh" --test-alert 2>&1)
RC=$?
assert_eq "--test-alert 无 webhook 退出 0" 0 "$RC"
assert_contains "--test-alert 无 webhook 提示" "LARK_WEBHOOK" "$OUT"

# ----------------------------------------------------------------

if (( FAIL != 0 )); then
  echo "FAILED" >&2
  exit 1
fi
echo "PASS"
