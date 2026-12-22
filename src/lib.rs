//! `stock_a_spider` —— A 股实时行情 spider。
//!
//! 数据源策略（已确认）：主源腾讯 `qt.gtimg.cn`（GBK），failover 新浪
//! `hq.sinajs.cn`（GBK，需 Referer），第三路兜底东财 push2 单只 JSON。
//!
//! 行情源抽象隔离在 [`source`] 模块：换源只换实现，fallback 在批量层面切换。
//! 非空批量成功结果必须完整且按请求 `Symbol` 顺序返回。

pub mod config;
pub mod db;
pub mod frame;
pub mod kline;
pub mod metrics;
pub mod pipeline;
pub mod publisher;
pub mod scheduler;
pub mod shm;
pub mod source;
pub mod symbol;
pub mod symbol_table;
