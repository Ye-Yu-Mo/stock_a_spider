#!/bin/bash
# stock_a_spider 运行时看护：进程 / PostgreSQL / 交易时段 ticks 新鲜度。
#
# 由 leaf cron `*/2` 触发，纯 shell，不新增二进制、不改 spider 源码。
# 原则：**只拉起，不 kill**；不健康时执行 start.sh（start.sh 自带 flock + pid 守卫，幂等）。
# 纯函数集中在前半段，deploy/test_watchdog.sh 会 source 本文件做边界测试。
set -u

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

WATCH_STALE_SECS=${WATCH_STALE_SECS:-180}
WATCH_FAILURE_THRESHOLD=${WATCH_FAILURE_THRESHOLD:-3}
WATCH_ALERT_COOLDOWN_SECS=${WATCH_ALERT_COOLDOWN_SECS:-1800}
WATCH_GRACE_SECS=${WATCH_GRACE_SECS:-300}
WATCH_START_SCRIPT=${WATCH_START_SCRIPT:-./start.sh}
WATCH_STATE_FILE=${WATCH_STATE_FILE:-./.spider_watch_state}
WATCH_PROCESS=${WATCH_PROCESS:-stock_a_spider}
WATCH_PG_CONTAINER=${WATCH_PG_CONTAINER:-stock_a_spider_pg}
WATCH_DB=${WATCH_DB:-stock_a_spider}

# 状态（state_load 填充）。
STATE_FAILURES=0
STATE_ALERTED=0
STATE_LAST_ALERT_EPOCH=0

log() {
  printf '%s %s\n' "$(date -u +%FT%TZ)" "$*" >&2
}

# ---------------------------------------------------------------- 纯函数

valid_hm() {
  [[ ${1:-} =~ ^([01]?[0-9]|2[0-3]):[0-5][0-9](:[0-5][0-9])?$ ]]
}

# "HH:MM[:SS]" → 当日分钟数。
hm_to_min() {
  local value=${1:-}
  valid_hm "$value" || return 1
  local hour=${value%%:*}
  local rest=${value#*:}
  local minute=${rest%%:*}
  echo $(( 10#$hour * 60 + 10#$minute ))
}

# 读取 [trading_hours]，输出 "morning_open morning_close afternoon_open afternoon_close"。
# 缺文件或非法值逐项回退缺省。
parse_trading_hours() {
  local config=${1:-}
  local mo=09:30 mc=11:30 ao=13:00 ac=15:00
  if [[ -n $config && -r $config ]]; then
    local lines
    lines=$(awk '
      /^[[:space:]]*\[/ { in_section = ($0 ~ /^[[:space:]]*\[trading_hours\]/) ; next }
      in_section && /^[[:space:]]*(morning_open|morning_close|afternoon_open|afternoon_close)[[:space:]]*=/ {
        line = $0
        sub(/#.*/, "", line)
        split(line, kv, "=")
        key = kv[1]
        gsub(/[[:space:]]/, "", key)
        value = kv[2]
        gsub(/["[:space:]]/, "", value)
        print key "=" value
      }' "$config" 2>/dev/null)
    local key value
    while IFS='=' read -r key value; do
      [[ -z ${key:-} ]] && continue
      valid_hm "$value" || continue
      case $key in
        morning_open) mo=$value ;;
        morning_close) mc=$value ;;
        afternoon_open) ao=$value ;;
        afternoon_close) ac=$value ;;
      esac
    done <<< "$lines"
  fi
  echo "$mo $mc $ao $ac"
}

# 读取 holidays 数组里的 YYYY-MM-DD，每行一个；失败输出为空。
parse_holidays() {
  local config=${1:-}
  [[ -n $config && -r $config ]] || return 0
  awk '
    /^[[:space:]]*holidays[[:space:]]*=/ { in_arr = 1 }
    in_arr {
      line = $0
      sub(/#.*/, "", line)
      while (match(line, /[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]/)) {
        print substr(line, RSTART, RLENGTH)
        line = substr(line, RSTART + RLENGTH)
      }
      if ($0 ~ /\]/) { in_arr = 0 }
    }' "$config" 2>/dev/null
}

# 是否应在当前时刻检查 ticks 新鲜度。
# 参数：today dow now_hm mo mc ao ac holidays grace_secs
freshness_due() {
  local today=${1:-} dow=${2:-} now_hm=${3:-}
  local mo=${4:-0} mc=${5:-0} ao=${6:-0} ac=${7:-0}
  local holidays=${8:-} grace=${9:-0}

  case $dow in
    6 | 7) return 1 ;;
  esac
  if [[ -n $holidays ]] && grep -qxF "$today" <<< "$holidays"; then
    return 1
  fi

  local now grace_min
  now=$(hm_to_min "$now_hm") || return 1
  grace_min=$(( (grace + 59) / 60 ))
  if (( now >= mo + grace_min && now < mc )); then
    return 0
  fi
  if (( now >= ao + grace_min && now < ac )); then
    return 0
  fi
  return 1
}

# 三个判据 → 逗号分隔的问题列表（空=健康）。
assess() {
  local process_alive=${1:-0} pg_ok=${2:-0} due=${3:-0}
  local tick_age=${4:-0} stale_secs=${5:-0}
  [[ $tick_age =~ ^-?[0-9]+$ ]] || tick_age=0

  local -a problems=()
  [[ $process_alive == 1 ]] || problems+=(process_down)
  [[ $pg_ok == 1 ]] || problems+=(pg_down)
  if [[ $due == 1 && $tick_age -gt $stale_secs ]]; then
    problems+=("stale_ticks(age=${tick_age}s)")
  fi

  if (( ${#problems[@]} == 0 )); then
    echo ""
    return 0
  fi
  local IFS=,
  echo "${problems[*]}"
}

# 告警状态机：alert（首次达到阈值）/ repeat（冷却到期）/ none。
alert_decision() {
  local failures=${1:-0} alerted=${2:-0} last=${3:-0} now=${4:-0}
  local threshold=${5:-3} cooldown=${6:-1800}
  if (( failures < threshold )); then
    echo none
    return 0
  fi
  if [[ $alerted != 1 ]]; then
    echo alert
    return 0
  fi
  if (( now - last >= cooldown )); then
    echo repeat
    return 0
  fi
  echo none
}

# healthy && 已告警 → recovery。
recovery_decision() {
  local healthy=${1:-0} alerted=${2:-0}
  if [[ $healthy == 1 && $alerted == 1 ]]; then
    echo recovery
  else
    echo none
  fi
}

# 消息文本。kind: alert / repeat / recovery。
build_alert_text() {
  local kind=${1:-alert} host=${2:-unknown} utc=${3:-} problems=${4:-} start_result=${5:-}
  printf '[stock_a_spider] 看护告警（%s）\n主机: %s\n时间: %s\n问题: %s\nstart.sh: %s' \
    "$kind" "$host" "$utc" "$problems" "$start_result"
}

json_escape() {
  local s=${1:-}
  s=${s//\\/\\\\}
  s=${s//\"/\\\"}
  s=${s//$'\n'/\\n}
  s=${s//$'\r'/}
  s=${s//$'\t'/\\t}
  printf '%s' "$s"
}

# ---------------------------------------------------------------- 状态文件

state_load() {
  STATE_FAILURES=0
  STATE_ALERTED=0
  STATE_LAST_ALERT_EPOCH=0
  local file=${WATCH_STATE_FILE:-./.spider_watch_state}
  [[ -r $file ]] || return 0
  local failures alerted last
  failures=$(awk -F= '$1 == "failures" { print $2; exit }' "$file" 2>/dev/null)
  alerted=$(awk -F= '$1 == "alerted" { print $2; exit }' "$file" 2>/dev/null)
  last=$(awk -F= '$1 == "last_alert_epoch" { print $2; exit }' "$file" 2>/dev/null)
  [[ $failures =~ ^[0-9]+$ ]] && STATE_FAILURES=$failures
  [[ $alerted =~ ^[01]$ ]] && STATE_ALERTED=$alerted
  [[ $last =~ ^[0-9]+$ ]] && STATE_LAST_ALERT_EPOCH=$last
  return 0
}

state_save() {
  local failures=${1:-0} alerted=${2:-0} last=${3:-0}
  local file=${WATCH_STATE_FILE:-./.spider_watch_state}
  local tmp="${file}.tmp.$$"
  printf 'failures=%s\nalerted=%s\nlast_alert_epoch=%s\n' \
    "$failures" "$alerted" "$last" > "$tmp" && mv "$tmp" "$file"
}

# ---------------------------------------------------------------- 探针

probe_process() {
  if pgrep -x "$WATCH_PROCESS" >/dev/null 2>&1; then
    echo 1
  else
    echo 0
  fi
}

probe_pg() {
  local running
  running=$(docker inspect -f '{{.State.Running}}' "$WATCH_PG_CONTAINER" 2>/dev/null)
  if [[ $running != true ]]; then
    echo 0
    return 0
  fi
  if docker exec "$WATCH_PG_CONTAINER" pg_isready -U postgres -d "$WATCH_DB" >/dev/null 2>&1; then
    echo 1
  else
    echo 0
  fi
}

# 输出 tick 年龄（秒）；查询失败输出 -1（视为未知，不据此判 stale）。
probe_tick_age() {
  local max_ts now_ms
  max_ts=$(docker exec "$WATCH_PG_CONTAINER" psql -U postgres -d "$WATCH_DB" \
    -Atc 'select coalesce(max(ts),0) from ticks;' 2>/dev/null | tr -d '[:space:]')
  if [[ ! $max_ts =~ ^[0-9]+$ ]]; then
    echo -1
    return 0
  fi
  now_ms=$(( $(date +%s) * 1000 ))
  if (( max_ts <= 0 )); then
    echo 999999999
    return 0
  fi
  echo $(( (now_ms - max_ts) / 1000 ))
}

# ---------------------------------------------------------------- 告警发送

load_alert_env() {
  local env_file="${HOME:-}/.config/alerts/env"
  if [[ -r $env_file ]]; then
    set -a
    # shellcheck disable=SC1090
    . "$env_file"
    set +a
  fi
}

send_alert() {
  local text=${1:-}
  if [[ -z ${LARK_WEBHOOK:-} ]]; then
    log "ERROR: LARK_WEBHOOK 未配置，无法发送告警"
    return 1
  fi
  local payload
  payload=$(printf '{"msg_type":"text","content":{"text":"%s"}}' "$(json_escape "$text")")
  if curl -fsS -m 10 -H 'Content-Type: application/json' -d "$payload" \
    "$LARK_WEBHOOK" >/dev/null 2>&1; then
    return 0
  fi
  log "ERROR: 发送飞书告警失败"
  return 1
}

cmd_test_alert() {
  local text
  text=$(build_alert_text "test" "$(hostname)" "$(date -u +%FT%TZ)" \
    "这是一条测试消息，无需处理" "-")
  if [[ -z ${LARK_WEBHOOK:-} ]]; then
    log "ERROR: LARK_WEBHOOK 未配置，跳过测试告警（不发网络请求）"
    return 0
  fi
  if send_alert "$text"; then
    echo "测试告警已发送"
    return 0
  fi
  return 1
}

# ---------------------------------------------------------------- main

run_start_script() {
  local out code
  if command -v timeout >/dev/null 2>&1; then
    out=$(timeout 150 "$WATCH_START_SCRIPT" 2>&1)
    code=$?
  else
    out=$("$WATCH_START_SCRIPT" 2>&1)
    code=$?
  fi
  local line
  while IFS= read -r line; do
    [[ -n $line ]] && log "start.sh: $line"
  done <<< "$out"
  echo "exit=$code"
}

usage() {
  cat <<'EOF'
用法: spider_watch.sh [--test-alert | --help]

由 cron 每 2 分钟调用：检查进程 / PostgreSQL / 交易时段 ticks 新鲜度，
不健康时执行 start.sh（幂等，永不 kill）。

  --test-alert  发送一条飞书测试消息（LARK_WEBHOOK 为空时只打印错误并退出 0）
  --help        显示本帮助

环境变量（默认值）:
  WATCH_STALE_SECS=180         交易时段内允许的无写入秒数
  WATCH_FAILURE_THRESHOLD=3    连续不健康次数才告警
  WATCH_ALERT_COOLDOWN_SECS=1800  重复告警间隔
  WATCH_GRACE_SECS=300         开盘后宽限
  WATCH_START_SCRIPT=./start.sh
  WATCH_STATE_FILE=./.spider_watch_state
  WATCH_PROCESS=stock_a_spider
  WATCH_PG_CONTAINER=stock_a_spider_pg
  WATCH_DB=stock_a_spider
  WATCH_CONFIG=自动探测 config.toml
  LARK_WEBHOOK=飞书机器人地址
EOF
}

main() {
  case ${1:-} in
    --help | -h)
      usage
      return 0
      ;;
    --test-alert)
      load_alert_env
      cmd_test_alert
      return $?
      ;;
  esac

  cd "$SCRIPT_DIR" || exit 1

  exec 9>./.watchdog.lock
  if command -v flock >/dev/null 2>&1; then
    flock -n 9 || exit 0
  fi

  load_alert_env

  local config=${WATCH_CONFIG:-}
  if [[ -z $config ]]; then
    if [[ -r "$SCRIPT_DIR/config.toml" ]]; then
      config="$SCRIPT_DIR/config.toml"
    elif [[ -r "$SCRIPT_DIR/../config.toml" ]]; then
      config="$SCRIPT_DIR/../config.toml"
    fi
  fi

  local today dow now_hm
  if [[ -n ${WATCH_TODAY:-} || -n ${WATCH_DOW:-} || -n ${WATCH_NOW:-} ]]; then
    today=${WATCH_TODAY:-$(TZ=Asia/Shanghai date +%F)}
    dow=${WATCH_DOW:-$(TZ=Asia/Shanghai date +%u)}
    now_hm=${WATCH_NOW:-$(TZ=Asia/Shanghai date +%H:%M)}
  else
    read -r today dow now_hm <<< "$(TZ=Asia/Shanghai date '+%F %u %H:%M')"
  fi

  local mo_hm mc_hm ao_hm ac_hm
  read -r mo_hm mc_hm ao_hm ac_hm <<< "$(parse_trading_hours "$config")"
  local mo mc ao ac
  mo=$(hm_to_min "$mo_hm") || mo=570
  mc=$(hm_to_min "$mc_hm") || mc=690
  ao=$(hm_to_min "$ao_hm") || ao=780
  ac=$(hm_to_min "$ac_hm") || ac=900

  local holidays due=0
  holidays=$(parse_holidays "$config")
  if freshness_due "$today" "$dow" "$now_hm" "$mo" "$mc" "$ao" "$ac" \
    "$holidays" "$WATCH_GRACE_SECS"; then
    due=1
  fi

  local process_alive pg_ok tick_age=0
  process_alive=$(probe_process)
  pg_ok=$(probe_pg)
  if (( due == 1 )); then
    tick_age=$(probe_tick_age)
  fi

  local problems
  problems=$(assess "$process_alive" "$pg_ok" "$due" "$tick_age" "$WATCH_STALE_SECS")

  state_load
  local now_epoch
  now_epoch=$(date +%s)

  if [[ -n $problems ]]; then
    log "不健康: $problems"
    local start_result
    start_result=$(run_start_script)
    log "start.sh 结果: $start_result"

    local failures=$(( STATE_FAILURES + 1 ))
    local alerted=$STATE_ALERTED last=$STATE_LAST_ALERT_EPOCH
    local decision
    decision=$(alert_decision "$failures" "$alerted" "$last" "$now_epoch" \
      "$WATCH_FAILURE_THRESHOLD" "$WATCH_ALERT_COOLDOWN_SECS")
    if [[ $decision == alert || $decision == repeat ]]; then
      local text
      text=$(build_alert_text "$decision" "$(hostname)" "$(date -u +%FT%TZ)" \
        "$problems" "$start_result")
      if send_alert "$text"; then
        alerted=1
        last=$now_epoch
        log "已发送飞书告警（$decision）"
      fi
    fi
    state_save "$failures" "$alerted" "$last"
  else
    local alerted=$STATE_ALERTED last=$STATE_LAST_ALERT_EPOCH
    if [[ $(recovery_decision 1 "$alerted") == recovery ]]; then
      local text
      text=$(build_alert_text "recovery" "$(hostname)" "$(date -u +%FT%TZ)" "-" "-")
      if send_alert "$text"; then
        alerted=0
        last=$now_epoch
        log "已发送恢复通知"
      fi
    fi
    state_save 0 "$alerted" "$last"
  fi

  return 0
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  main "$@"
fi
