//! 行情源抽象：主源 + failover 链。
//!
//! # 三源策略
//!
//! | 优先级 | 源 | 格式 | 说明 |
//! |---|---|---|---|
//! | 主 | 腾讯 `qt.gtimg.cn` | GBK 文本，`~` 分隔，批量 | md_monitor 已验证 |
//! | 备 1 | 新浪 `hq.sinajs.cn` | GBK 文本，`,` 分隔，批量 | 解析架构 90% 复用；需 `Referer` |
//! | 备 2 | 东财 push2 `/stock/get` | JSON，**单只** | 批量不稳，仅兜底 |
//!
//! fallback 链语义（M2）：只有 **transport/parse 错误** 才切换源；
//! 业务级空数据不算错误（源活着但没这只股票）。每个 cycle 记录实际使用的源。
//!
//! `QuoteSource` 定义为**批量**接口，东财实现内部按单只循环请求——
//! fallback 在批量层面切换，不在单只混搭。

use market_protocol::Symbol;
use market_protocol::types::Quote;
use std::future::Future;
use std::pin::Pin;

/// 行情源错误。
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("传输错误: {0}")]
    Transport(String),
    #[error("解析错误: {0}")]
    Parse(String),
    #[error("限流: {0}")]
    RateLimited(String),
    #[error("源不可用: {0}")]
    Unavailable(String),
}

/// 行情源：批量拉取多个标的最新行情。
///
/// 返回 boxed future 以保持对象安全，使 fallback 链可用 `Box<dyn QuoteSource>`。
pub trait QuoteSource: Send + Sync {
    fn fetch_quotes(
        &self,
        symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>>;
}
