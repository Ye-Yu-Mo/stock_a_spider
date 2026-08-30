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
//! # fallback 链机制定案（M1）
//!
//! 使用 **trait object（`Vec<Box<dyn QuoteSource>>`）**，不用三源 enum。
//! 理由：
//!
//! - M2 验收要求“模拟腾讯失败→fallback 切新浪”，必须能注入可故障的 mock 源，
//!   enum 无法注入假实现；
//! - 源顺序可能配置化，`Box<dyn>` 天然支持；
//! - 换源只换实现、不换消费方。
//!
//! fallback 链语义（M2）：只有 **transport/parse 错误** 才切换源；
//! 业务级空数据不算错误（源活着但没这只股票）。每个 cycle 记录实际使用的源。
//!
//! `QuoteSource` 定义为**批量**接口，东财实现内部按单只循环请求——
//! fallback 在批量层面切换，不在单只混搭。
//!
//! 本模块的 [`QuoteSource`] 保持对象安全：`fetch_quotes` 返回 boxed future，
//! 因此 fallback 链可直接构造为 `Vec<Box<dyn QuoteSource>>`。

pub mod tencent;

pub use tencent::TencentSource;

use market_protocol::Symbol;
use market_protocol::types::Quote;
use std::future::Future;
use std::pin::Pin;

/// 行情源错误。
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceError;
    use market_protocol::types::Quote;

    /// 最小可故障 mock：M2 fallback 测试会注入这类实现。
    #[derive(Debug, Clone)]
    struct MockQuoteSource {
        result: Result<Vec<Quote>, SourceError>,
    }

    impl QuoteSource for MockQuoteSource {
        fn fetch_quotes(
            &self,
            _symbols: &[Symbol],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
            let result = self.result.clone();
            Box::pin(async move { result })
        }
    }

    #[tokio::test]
    async fn trait_object_fallback_chain_can_be_constructed_and_called() {
        let quote = Quote {
            ts: 1_787_904_896_000,
            price: 3.208,
            open: 3.211,
            high: 3.245,
            low: 3.204,
            pre_close: 3.220,
            volume: 132_886_000.0,
            amount: 428_272_326.0,
            in_vol: Some(69_090_700.0),
            out_vol: Some(63_795_300.0),
        };

        let chain: Vec<Box<dyn QuoteSource>> = vec![
            Box::new(MockQuoteSource {
                result: Ok(vec![quote.clone()]),
            }),
            Box::new(MockQuoteSource {
                result: Err(SourceError::Transport("mock down".into())),
            }),
        ];

        let quotes = chain[0].fetch_quotes(&[]).await.expect("mock ok");
        assert_eq!(quotes, vec![quote]);

        let err = chain[1].fetch_quotes(&[]).await.expect_err("mock err");
        assert!(matches!(err, SourceError::Transport(_)));
    }
}
