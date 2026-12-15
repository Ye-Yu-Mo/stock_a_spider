# Track C — D103 切换 / 回滚 Runbook（ops 执行）

> 2026-12-15 · plan@stock_a_spider / todo@stock_a_spider。适用：A 股在线统一帧 + 本地 SHM + 5 档录制
> （M5–M7）。依据 `docs/a-online-track-c.md` §7/§9、`docs/a-online-frame-contract.md`、
> `docs/a-online-recording.md`。**本文件只提供可直接执行的 runbook；本里程碑不部署、不 ssh、不改 cron。**
> 用户澄清（2026-12-15）：**仅 `crypto_lob` 双跑**；Track C **开发完即切、不设多日影子**；旧线保留约 1 周回滚。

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
2. **备份旧二进制/配置**（保留约 1 周）：

   ```sh
   TS=$(date -u +%Y%m%dT%H%M%SZ)
   cp -a /path/to/stock_a_spider /path/to/stock_a_spider.backup-$TS
   cp -a /path/to/config.toml /path/to/config.toml.backup-$TS
   sha256sum /path/to/stock_a_spider.backup-$TS/bin/stock_a_spider | tee /tmp/backup.sha256
   ```

3. **部署新二进制/配置**：安装新 `stock_a_spider` 与配置（新增 `[shm]` 配置节，root 指向
   `/dev/shm/trade-cn`；旧二进制忽略未知字段，供回滚）。确认 `/dev/shm/trade-cn` 目录权限 `0700`、文件
   `0600`，磁盘余量充足（leaf 约 764G 空闲；首日录制约数十 MB）。
4. **启动 fetcher**：`./start.sh`（pid 守卫幂等），并确认 `spider_watch.sh` 看护为绿。
5. **验证 SHM 发布**：确认 `/dev/shm/trade-cn/trade-cn-{quote,tick,bar}.shm` 与
   `trade-cn-symbols.json` 已创建；只读检查：

   ```sh
   python3 python/trade_cn_shm.py --selftest /dev/shm/trade-cn
   python3 python/trade_cn_shm.py --dump /dev/shm/trade-cn quote | head -c 400
   ```

   `write_count` 递增、`epoch` 正常、`latest age <` 阈值、`dropped=0`、无意外 seq gap、符号表 `symbols_sha`
   与文件一致。**不要手写/修改 SHM 文件。**
6. **启动 recorder**（独立只读进程，建议用市场侧带 duckdb 的 Python）：

   ```sh
   # 配置 /etc/trade-cn/book-recorder.json，见 docs/a-online-recording.md §2
   systemctl start trade-cn-book-recorder     # 或 nohup/screen 按实际部署
   python3 scripts/trade_cn_book_recorder.py --config /etc/trade-cn/book-recorder.json --status
   ```

   确认输出根目录出现当日 `part-*.parquet` / `manifest.json` / `_cursor.json`；**收盘前不应有 `_SUCCESS`**。
7. **停旧路径**：按 M6 合入内容确认 WS `push`/`ws://127.0.0.1:8080/ws` 与 spider 内部 retention（30d/365d）
   已移除/停用；无新入站端口（`ss -ltnp` 无新增 A 股相关监听）。

## 2. 当日对齐清单（切换当日一次性完成，不做多日影子）

- [ ] `/dev/shm/trade-cn/*.shm`：`write_count` 持续递增、latest age 正常、seq 无意外 gap、`dropped=0`；
      `trade-cn-symbols.json` 合法且 `symbols_sha` 与 header 一致。
- [ ] PG `ticks` / `klines`：行数、最新 ts、样本标的字段（价格定点×1e8、量股、金额、`in_vol+out_vol=total_vol`、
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

1. 停 recorder（新增进程，可选）：`systemctl stop trade-cn-book-recorder`（已写 Parquet 保留可读）。
2. 停新 fetcher：按现有停止方式停 `stock_a_spider`（`./stop.sh` / systemd stop；确认 pid 已退出）。
3. 还原旧二进制与配置：

   ```sh
   cp -a /path/to/stock_a_spider.backup-<TS> /path/to/stock_a_spider
   cp -a /path/to/config.toml.backup-<TS> /path/to/config.toml
   ```

4. 启动旧线：`./start.sh`，确认 `spider_watch.sh` 为绿。
5. 验证 PG 继续写入：`ticks`/`quotes`/`klines` 行数与最新 ts 恢复增长、字段语义与切换前一致；下游读 PG 正常；
   无 WS 8080 依赖问题；旧配置忽略 `[shm]` 等新字段（已由测试锁定）。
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
python3 python/trade_cn_shm.py --selftest /dev/shm/trade-cn

# recorder 摘要（只读）
python3 scripts/trade_cn_book_recorder.py --config /etc/trade-cn/book-recorder.json --status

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
python3 scripts/trade_cn_book_recorder.py --config /etc/trade-cn/book-recorder.json --finalize-date 2026-12-15
```
