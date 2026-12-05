#!/bin/bash
# stock_a_spider 开机自启：确保 postgres 容器起来 → 等 ready → 启动 spider
#
# 2026-09-21 的教训：原版只"等"postgres 不"启"它，而容器的 restart 策略当时是
# `no`（compose 没写 restart），于是 reboot 后容器根本没起，脚本白等 90 秒就把
# spider 拉起来了，spider 以 PoolTimedOut 死掉且没有任何告警 —— 静默丢了 4 个交易日。
# 现在的原则：**自己确保依赖在跑；依赖确实起不来就不启动 spider，留下明确日志。**
set -u
cd /home/jas/apps/stock_a_spider

# 0. 防并发：@reboot 与 spider_watch 可能同时触发，后到者直接退出
exec 9>./.start.lock
if command -v flock >/dev/null 2>&1; then
  flock -n 9 || { echo "另一个 start.sh 正在运行，退出"; exit 0; }
fi

# 1. 确保 postgres 容器在运行（restart 策略失效、首次部署、手工 stop 都靠这步兜底）
if ! docker inspect -f '{{.State.Running}}' stock_a_spider_pg 2>/dev/null | grep -q true; then
  echo "postgres 容器未运行，尝试启动"
  docker start stock_a_spider_pg >/dev/null 2>&1 || docker compose up -d
fi

# 2. 等 ready（最多约 120 秒）
ready=0
for _ in $(seq 1 40); do
  if docker exec stock_a_spider_pg pg_isready -U postgres -d stock_a_spider >/dev/null 2>&1; then
    ready=1
    break
  fi
  sleep 3
done

# 3. 依赖确实没起来：不启动 spider（避免 PoolTimedOut 静默死亡），留下可查的日志与退出码
if [ "$ready" -ne 1 ]; then
  echo "postgres 在 120 秒内仍未就绪，放弃启动 spider" >&2
  exit 1
fi
echo "postgres ready"

# 3.5 先确保 PG、再判断 spider：PG 恢复了但 spider 还活着时不重复拉起（watchdog 会反复调用本脚本）
if pgrep -x stock_a_spider >/dev/null 2>&1; then
  echo "spider 已在运行，跳过启动"
  exit 0
fi

# 4. 启动 spider（后台、脱离会话、日志重定向）
setsid nohup ./stock_a_spider > spider.log 2>&1 < /dev/null &
echo "spider started pid=$!"
