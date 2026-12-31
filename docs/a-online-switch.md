# Track C — D103 切换 / 回滚 Runbook（ops 执行）

> 状态：**historical**（D103 切换/回滚 runbook，2026-12-15 编写；切换已于 2026-12-16 验收，旧 1 周回滚窗已过）；last_verified: 2026-12-31（M15 仅头部状态标注，正文未改）。验收记录见 `docs/a-online-activation.md` §5 / `PLAN.md` §6.7–6.8；当前运行与 OP-S3 清理状态待 ops 只读确认。
>
> 2026-12-15 · plan@stock_a_spider / todo@stock_a_spider。适用：A 股在线统一帧 + 本地 SHM + 5 档录制
> （M5–M7）。依据 `docs/a-online-track-c.md` §7/§9、`docs/a-online-frame-contract.md`、
> `docs/a-online-recording.md`。**本文件只提供可直接执行的 runbook；本里程碑不部署、不 ssh、不改 cron。**
> **激活/验收状态与 ops 需求清单见 `docs/a-online-activation.md`（v3 失败复盘、S1–S3、OP-V4/S1/S2/S3）**。
> 用户澄清（2026-12-15）：**仅 `crypto_lob` 双跑**；Track C **开发完即切、不设多日影子**；旧线保留约 1 周回滚。
>
> **发布物 / 基线**：canonical 合并 head 含 M5+M6+M7（`0df2cd9e`，含 M5 `4e928c7`、M7 `912692c`）；
> leaf 部署目录 `/home/jas/apps/stock_a_spider`；新增/更新：二进制 `stock_a_spider`（v0.7.0）、
> `python/trade_cn_shm.py`、`scripts/trade_cn_book_recorder.py`；`start.sh`/`spider_watch.sh` 不变。
>
> **避免与构建打架**：在独立临时目录/干净副本中从上述 SHA 构建
> （`cargo build --release --locked`，standalone 于 `stock_a_spider/`；**不要**在
> `/Users/jasxu/Documents/trade_system/stock_a_spider` canonical 或 `/Users/jasxu/orca/workspaces/stock_a_spider/*`
> 已释放 lane 内运行 cargo/build），构建完记录二进制 sha256；plan/todo 本仓当前无活跃 lane/构建。

## 0.1 当前事实与前置核对（2026-12-15）

- [x] M5/M6/M7 已实现、verify（含 PG 集成）并合并 canonical：`7000996`（M5）、`2420a411`（M7）、`0df2cd9`（M6）；
      测试证据 `docs/evidence/{M5,M6,M7}.jsonl`；版本 0.7.0。
- [x] M7 录制器与 M6 SHM 兼容：同一 M5 `frame/shm` 布局 + `python/trade_cn_shm.py`；M6 不改 SHM 契约；28 Python tests 绿。
- [ ] **ops 只读复核**（`a-online-inventory.md` §8）：leaf config/watchlist、当前 crontab（12-10 快照后变化）、
      PG `ticks/quotes/klines` 行数/窗口、`/dev/shm` 余量、`ss -ltnp`、磁盘。
- [ ] **market_data**：`archive_daily` 每日导出恢复（不带 `--clean`）+ `quotes`/`klines_1d` 口径确认
      （`pg_retention` 保持 fail-closed 保行）；本仓不改其 cron/脚本。
- [ ] 切换窗口非交易时段（避开 01:30–07:00 UTC 之外的开盘时段）；旧二进制/配置备份物料就绪；
      确认 `/dev/shm/trade-cn` 不存在或为旧测试残留（可清理重建；不得与 `/dev/shm/qc-market-*` 混用）。
- [ ] `ex_monitor` Air 直连腾讯为 v1 例外（不动）；下游 console/factor_maker/factor-research 仍读 PG 不变。

## 0. 前置条件（全部满足才进入部署）

- [ ] M5–M7 测试绿：`python3 -m unittest discover -s tests/python -p 'test_*.py' -v`（M5 12 + M7 16，含 duckdb）；
      `cargo test --locked --all-targets`、`cargo fmt --all -- --check`、`cargo clippy --locked --all-targets -- -D warnings`。
- [ ] main/user 已批准 **read-only 复核结果**（ops 只读盘点 `/dev/shm`、cron、磁盘、进程、端口、PG 只读核对）。
- [ ] `market_data` 已确认/恢复 `archive_daily` 每日导出（**不带 `--clean`**），且 `quotes`/`klines_1d` canonical
      口径由 main / `market_data` 确认（`pg_retention` guard 保持 fail-closed）；本仓不改其脚本/cron。
- [ ] 切换窗口：非交易时段（避开 01:30–07:00 UTC 之外的开盘时段，建议盘后/盘前）。
- [ ] 明确：**不对 A 股做双跑/多日影子**（仅 `crypto_lob` 有双跑）；本切换当日一次性对齐。

## 1. 部署（非交易时段，ops 执行）

1. **确认发布物与哈希**：核对本仓合入 main 的提交/构建产物（含 `stock_a_spider` 新二进制、
   `python/trade_cn_shm.py`、`scripts/trade_cn_book_recorder.py`）sha256 与合入记录一致。
   leaf 路径：`/home/jas/apps/stock_a_spider/`（二进制与 `config.toml`/`start.sh`/`spider_watch.sh`）；
   记录 `sha256sum` 新二进制（旧二进制没有 `--version`，不要用参数探测版本，用 sha256 + 进程 + `ticks` 判据）。
2. **备份旧二进制/配置**（保留约 1 周）：

   ```sh
   cd /home/jas/apps/stock_a_spider
   TS=$(date -u +%Y%m%dT%H%M%SZ)
   cp -a stock_a_spider stock_a_spider.backup-$TS
   cp -a config.toml config.toml.backup-$TS 2>/dev/null || true
   sha256sum stock_a_spider.backup-$TS | tee /tmp/stock_a_spider.backup.$TS.sha256
   ```

3. **部署新二进制/配置**：安装新 `stock_a_spider`、`python/trade_cn_shm.py`、`scripts/trade_cn_book_recorder.py`
   （纯 Python 脚本，保持可执行/可读）。`config.toml` 可保持旧内容：新二进制自带 `[shm]` 默认
   （`enabled=true`、root 解析为 `/dev/shm/trade-cn`）并忽略旧 `[push]` 节；如需显式配置可加
   `[shm] enabled=true, root="/dev/shm/trade-cn", slot_count=4096, slot_size=2048`，旧二进制回滚时忽略该未知节。
   确认 `/dev/shm/trade-cn` 目录权限 `0700`、文件 `0600`，磁盘余量充足（leaf 约 764G 空闲；每次启动 ring 约 25MB，
   首日录制约数十 MB）。
4. **启动 fetcher**：`./start.sh`（pid 守卫幂等），并确认 `spider_watch.sh` 看护为绿。
5. **验证 SHM 发布**：确认 `/dev/shm/trade-cn/trade-cn-{quote,tick,bar}.shm` 与
   `trade-cn-symbols.json` 已创建；只读检查（用系统 python3 即可，stdlib 客户端；或 market_data venv）：

   ```sh
   cd /home/jas/apps/stock_a_spider
   python3 python/trade_cn_shm.py --selftest /dev/shm/trade-cn
   python3 python/trade_cn_shm.py --dump /dev/shm/trade-cn quote | head -c 400
   ls -l /dev/shm/trade-cn
   tail -30 spider.log | grep -E "shm|trade-cn|frame|cycle 完成|错误|WARN|ERROR"
   ```

   `write_count` 递增、`epoch` 正常、`latest age <` 阈值、`dropped=0`、无意外 seq gap、符号表 `symbols_sha`
   与文件一致。**不要手写/修改 SHM 文件。**
6. **启动 recorder**（独立只读进程，用市场侧带 duckdb 的 Python；配置示例见 `docs/a-online-recording.md` §2）：

   ```sh
   # 示例配置 /home/jas/etc/trade-cn/book-recorder.json:
   # {"shm_root":"/dev/shm/trade-cn","out_root":"/home/jas/data/online/trade_cn/book",
   #  "flush_secs":5,"retention_days":30,"poll_ms":200,"shard_rows":20000,"max_part_rows":20000}
   /home/jas/apps/market_data/.venv/bin/python \
     /home/jas/apps/stock_a_spider/scripts/trade_cn_book_recorder.py \
     --config /home/jas/etc/trade-cn/book-recorder.json &
   # 或按 ops 统一 unit 启动（见 docs/a-online-recording.md 示例 unit）；--status 只读摘要：
   /home/jas/apps/market_data/.venv/bin/python \
     /home/jas/apps/stock_a_spider/scripts/trade_cn_book_recorder.py \
     --config /home/jas/etc/trade-cn/book-recorder.json --status
   ```

   确认 `/home/jas/data/online/trade_cn/book/<当日>/` 出现 `part-*.parquet` / `manifest.json` / `_cursor.json`；
   **收盘前不应有 `_SUCCESS`**。
7. **停旧路径**：按 M6 合入内容确认 WS `push`/`ws://127.0.0.1:8080/ws` 与 spider 内部 retention（30d/365d）
   已移除/停用；无新入站端口（`ss -ltnp` 无新增 A 股相关监听）。

## 2. 当日对齐清单（切换当日一次性完成，不做多日影子）

- [ ] `/dev/shm/trade-cn/*.shm`：`write_count` 持续递增、latest age 正常、seq 无意外 gap、`dropped=0`；
      `trade-cn-symbols.json` 合法且 `symbols_sha` 与 header 一致。
- [ ] PG `ticks` / `klines`：行数、最新 ts、样本标的字段（价格定点×1e8、量股、金额、`total_vol` 与
      `in_vol`/`out_vol` **各自原样核对**（腾讯源 `f6≠f7+f8` 已知差异见 frame-contract §8，不把 sum_gap 当失败）、
      market 枚举）与旧逻辑一致；`quotes` 继续 upsert；`serial`/幂等事务正常。
- [ ] 下游读 PG 正常：`factor_maker`（1d 当日/尾差）、`console`（1m/实时价）、`factor-research`（1m）无报错；
      下游代码未改（仍读 PG）。
- [ ] recorder：`part-*.parquet`、`manifest.json`（rows/sha256/min-max ts/symbols）连续更新；
      `--status` 报告 rows/bytes；无写入错误告警；SHM 文件 mtime/bytes 未被 recorder 改写。
- [ ] 收盘后：`--finalize-date <当日>`（或次日首帧日期切换自动 finalize）写出 `_SUCCESS`，其
      `manifest_sha256` 与 `manifest.json` bytes SHA-256 一致、`total_rows` 一致；用 duckdb 抽查读回列/值。
- [ ] `market_data archive_daily` 正常产出当日 canonical（`cn/ticks`、`cn/bars_1m`、`cn/bars_5m` 及确认的
      `quotes`/`1d` 口径）；次日 `pg_retention` 无 `verify_failed`（fail-closed 保行）。
- [ ] 外部只有一个连续 A 股拉取点（`stock_a_spider`；除 `docs/a-online-track-c.md` §6 的 ex_monitor v1 例外）；
      WS 8080 不再有重连日志。
- [ ] 体积/保留：记录首日 `manifest.json`/`--status` 的 rows 与 bytes，按实测校准 `retention_days`（默认 30）。

## 3. 回滚（保留旧线约 1 周；1 周内异常随时可回）

> 前置：旧二进制 `stock_a_spider.backup-<TS>` 与旧 `config.toml.backup-<TS>` 仍在；PG 表结构未变。

1. 停 recorder（新增进程，可选）：停对应进程/unit（如 `systemctl stop trade-cn-book-recorder`；或 `pkill -TERM -f trade_cn_book_recorder.py`；已写 Parquet 保留可读）。
2. 停新 fetcher：`kill -TERM $(pgrep -x stock_a_spider)`，等待进程退出（本仓没有 stop.sh；**不要 `kill -9`**）；
   确认 `pgrep -x stock_a_spider` 为空。
3. 还原旧二进制与配置：

   ```sh
   cd /home/jas/apps/stock_a_spider
   cp -a stock_a_spider.backup-<TS> stock_a_spider
   cp -a config.toml.backup-<TS> config.toml 2>/dev/null || true
   ```

4. 启动旧线：`./start.sh`，确认 `spider_watch.sh` 为绿。
5. 验证 PG 继续写入：`ticks`/`quotes`/`klines` 行数与最新 ts 恢复增长、字段语义与切换前一致；下游读 PG 正常；
   无 WS 8080 依赖问题（旧二进制会继续尝试 8080 重连，属旧线已知空转）；旧配置忽略 `[shm]` 等新字段
   （已由 `tests/config_reload.rs` 锁定）。
6. 回滚后保留现场（日志、SHM 快照信息、recorder 输出）供复盘，向 main/plan 报告。

## 4. 停旧线清单（切换后确认无需回旧路径）

- [ ] WS 推送路径（`src/push.rs` / `[push]` 运行路径）已移除/停用；无 8080 监听/重连。
- [ ] spider 内部 retention（30d/365d）已移除/停用；7 天热库清理唯一 owner = `market_data pg_retention`。
- [ ] 旧 `keep_ticks_days` / `keep_klines_days` 配置忽略并 warn（不改变行为）。
- [ ] `archive_daily` 每日导出恢复（不带 `--clean`），canonical 产出与 `pg_retention` 校验闭环。
- [ ] 无新增入站端口；`/dev/shm/trade-cn/` 为唯一本地 SHM 命名空间，不与 `qc-market-*` 冲突。

## 5. 1 周后清理（切换稳定后）

- [ ] 删除旧二进制/旧配置备份 `stock_a_spider.backup-<TS>`、`config.toml.backup-<TS>`（确认无回滚需要后）。
- [ ] 清理旧 `push` 残留说明/配置项与未用依赖（按 M6 提交）。
- [ ] 更新 infra/ops inventory 与文档（`docs/a-online-track-c.md`、`docs/a-online-inventory.md` 由 plan 维护）。
- [ ] 复核 recorder 输出体积与保留（`--status` / `--prune` 正常运行），必要时调整 `retention_days`。

## 6. 常用只读排查命令

```sh
# SHM 自检（只读）
cd /home/jas/apps/stock_a_spider
python3 python/trade_cn_shm.py --selftest /dev/shm/trade-cn

# PG 新鲜度/行数（只读；容器名/库名与线上一致）
docker exec stock_a_spider_pg psql -U postgres -d stock_a_spider -Atc \
  "select 'ticks', count(*), max(ts) from ticks union all select 'quotes', count(*), max(ts) from quotes union all select 'klines', count(*), max(ts) from klines;"
pgrep -af stock_a_spider
tail -20 spider.log

# recorder 摘要（只读）
/home/jas/apps/market_data/.venv/bin/python \
  /home/jas/apps/stock_a_spider/scripts/trade_cn_book_recorder.py \
  --config /home/jas/etc/trade-cn/book-recorder.json --status

# 校验某日 manifest 与 part sha256（duckdb 读回）
python3 - <<'PY'
import hashlib, json, pathlib
d = pathlib.Path("/home/jas/data/online/trade_cn/book/2026-12-15")
m = json.loads((d / "manifest.json").read_text())
for f in m["files"]:
    b = (d / f["name"]).read_bytes()
    assert hashlib.sha256(b).hexdigest() == f["sha256"], f["name"]
print("ok", m["total_rows"], len(m["files"]))
PY

# 幂等 finalize（重复调用不改变 part，_SUCCESS 与 manifest 保持一致）
/home/jas/apps/market_data/.venv/bin/python \
  /home/jas/apps/stock_a_spider/scripts/trade_cn_book_recorder.py \
  --config /home/jas/etc/trade-cn/book-recorder.json --finalize-date 2026-12-15
```
