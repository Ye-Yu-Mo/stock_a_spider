//! 顺序 failover 链 + 源健康观测。
//!
//! 规则：空请求直接成功；非空请求只有完整、按请求顺序的 batch 才成功，数量不符按
//! `Unavailable` 处理并切换；任何其他 `SourceError` 也会切换。每个 cycle 用原子计数
//! 记录每源成功/失败，并用 tracing 落日志。
//!
//! 源级 Prometheus 指标名称仍作为后续扩展契约保留；当前 `/metrics` 只暴露 WS 推送指标。

use super::{QuoteData, QuoteSource, SourceError};
use market_protocol::v1::{Quote, Symbol};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 单个源的健康计数。
#[derive(Debug, Default)]
struct SourceStats {
    ok_cycles: AtomicU64,
    err_cycles: AtomicU64,
    last_error: Mutex<Option<String>>,
}

/// 源健康观测：按源名归档成功/失败次数与最近错误。
#[derive(Debug, Default)]
pub struct SourceHealth {
    stats: Mutex<HashMap<String, Arc<SourceStats>>>,
}

impl SourceHealth {
    fn stats_for(&self, source: &str) -> Arc<SourceStats> {
        let mut stats = self.stats.lock().expect("source health lock poisoned");
        stats
            .entry(source.to_string())
            .or_insert_with(|| Arc::new(SourceStats::default()))
            .clone()
    }

    /// 指定源的成功 cycle 数。
    pub fn ok_cycles(&self, source: &str) -> u64 {
        self.stats_for(source).ok_cycles.load(Ordering::Relaxed)
    }

    /// 指定源的失败 cycle 数。
    pub fn err_cycles(&self, source: &str) -> u64 {
        self.stats_for(source).err_cycles.load(Ordering::Relaxed)
    }

    /// 指定源的最近一次错误信息。
    pub fn last_error(&self, source: &str) -> Option<String> {
        self.stats_for(source)
            .last_error
            .lock()
            .expect("source health error lock poisoned")
            .clone()
    }

    fn record_ok(&self, source: &str) {
        let stats = self.stats_for(source);
        stats.ok_cycles.fetch_add(1, Ordering::Relaxed);
    }

    fn record_err(&self, source: &str, error: &SourceError) {
        let stats = self.stats_for(source);
        stats.err_cycles.fetch_add(1, Ordering::Relaxed);
        *stats
            .last_error
            .lock()
            .expect("source health error lock poisoned") = Some(error.to_string());
    }
}

/// 顺序 failover 链。
pub struct FallbackChain {
    sources: Vec<Box<dyn QuoteSource>>,
    health: Arc<SourceHealth>,
    /// 单个源的尝试预算；`None` 时与旧行为一致（等 HTTP 层自己超时）。
    source_timeout: Option<Duration>,
}

impl FallbackChain {
    /// 创建带独立健康计数的链。
    pub fn new(sources: Vec<Box<dyn QuoteSource>>) -> Self {
        Self::with_health(sources, Arc::new(SourceHealth::default()))
    }

    /// 创建链并注入共享健康计数（便于测试/观测复用）。
    pub fn with_health(sources: Vec<Box<dyn QuoteSource>>, health: Arc<SourceHealth>) -> Self {
        Self {
            sources,
            health,
            source_timeout: None,
        }
    }

    /// 设置单个源的尝试预算；超时按 `SourceError::Transport` 处理并切下一源。
    pub fn with_source_timeout(mut self, timeout: Duration) -> Self {
        self.source_timeout = Some(timeout);
        self
    }

    /// 返回健康观测句柄。
    pub fn health(&self) -> Arc<SourceHealth> {
        Arc::clone(&self.health)
    }

    /// 按序拉取：空请求直接成功；非空请求只有完整 batch 才停止切换。
    pub async fn fetch_quotes(&self, symbols: &[Symbol]) -> Result<Vec<Quote>, SourceError> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }

        let mut last_err = None;
        for source in &self.sources {
            let name = source.name();
            let result = match self.source_timeout {
                Some(budget) => {
                    match tokio::time::timeout(budget, source.fetch_quotes(symbols)).await {
                        Ok(result) => result,
                        Err(_) => Err(SourceError::Transport(format!(
                            "{name} 超时（{} ms）",
                            budget.as_millis()
                        ))),
                    }
                }
                None => source.fetch_quotes(symbols).await,
            };
            match result {
                Ok(quotes) if quotes.len() == symbols.len() => {
                    self.health.record_ok(name);
                    tracing::info!(
                        source = name,
                        result = "ok",
                        quotes = quotes.len(),
                        "行情源拉取成功"
                    );
                    return Ok(quotes);
                }
                Ok(quotes) => {
                    let err = SourceError::Unavailable(format!(
                        "{name} 返回数量不完整: got {}, want {}",
                        quotes.len(),
                        symbols.len()
                    ));
                    self.health.record_err(name, &err);
                    tracing::warn!(
                        source = name,
                        result = "error",
                        error = %err,
                        "行情源批量结果不完整，切换到下一源"
                    );
                    last_err = Some(err);
                }
                Err(err) => {
                    self.health.record_err(name, &err);
                    tracing::warn!(
                        source = name,
                        result = "error",
                        error = %err,
                        "行情源拉取失败，切换到下一源"
                    );
                    last_err = Some(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            SourceError::Unavailable("fallback 链为空，没有任何可用行情源".into())
        }))
    }

    /// 按序拉取成交与盘口快照，完整 batch 才停止切换。
    pub async fn fetch_quote_data(
        &self,
        symbols: &[Symbol],
    ) -> Result<Vec<QuoteData>, SourceError> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }

        let mut last_err = None;
        for source in &self.sources {
            let name = source.name();
            let result = match self.source_timeout {
                Some(budget) => {
                    match tokio::time::timeout(budget, source.fetch_quote_data(symbols)).await {
                        Ok(result) => result,
                        Err(_) => Err(SourceError::Transport(format!(
                            "{name} 超时（{} ms）",
                            budget.as_millis()
                        ))),
                    }
                }
                None => source.fetch_quote_data(symbols).await,
            };
            match result {
                Ok(data) if data.len() == symbols.len() => {
                    self.health.record_ok(name);
                    tracing::info!(
                        source = name,
                        result = "ok",
                        quotes = data.len(),
                        "行情源拉取成功"
                    );
                    return Ok(data);
                }
                Ok(data) => {
                    let err = SourceError::Unavailable(format!(
                        "{name} 返回数量不完整: got {}, want {}",
                        data.len(),
                        symbols.len()
                    ));
                    self.health.record_err(name, &err);
                    tracing::warn!(
                        source = name,
                        result = "error",
                        error = %err,
                        "行情源批量结果不完整，切换到下一源"
                    );
                    last_err = Some(err);
                }
                Err(err) => {
                    self.health.record_err(name, &err);
                    tracing::warn!(
                        source = name,
                        result = "error",
                        error = %err,
                        "行情源拉取失败，切换到下一源"
                    );
                    last_err = Some(err);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            SourceError::Unavailable("fallback 链为空，没有任何可用行情源".into())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::TencentSource;
    use market_protocol::v1::{Level, Market, QuoteSnapshot};
    use std::future::Future;
    use std::pin::Pin;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[derive(Clone)]
    struct MockSource {
        name: &'static str,
        result: Result<Vec<Quote>, SourceError>,
    }

    impl QuoteSource for MockSource {
        fn name(&self) -> &'static str {
            self.name
        }

        fn fetch_quotes(
            &self,
            _symbols: &[Symbol],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
            let result = self.result.clone();
            Box::pin(async move { result })
        }
    }

    fn quote() -> Quote {
        Quote {
            ts: Some(1_787_904_896_000),
            price: Some(3.208),
            open: Some(3.211),
            high: Some(3.245),
            low: Some(3.204),
            pre_close: Some(3.220),
            volume: Some(132_886_000.0),
            amount: Some(428_272_326.0),
            in_vol: Some(69_090_700.0),
            out_vol: Some(63_795_300.0),
        }
    }

    fn a_symbol() -> Symbol {
        crate::symbol::symbol(Market::A, "560010")
    }

    #[tokio::test]
    async fn switches_on_error_and_returns_second_ok() {
        let chain = FallbackChain::new(vec![
            Box::new(MockSource {
                name: "tencent",
                result: Err(SourceError::Transport("mock down".into())),
            }),
            Box::new(MockSource {
                name: "sina",
                result: Ok(vec![quote()]),
            }),
            Box::new(MockSource {
                name: "eastmoney",
                result: Err(SourceError::Parse("should not be reached".into())),
            }),
        ]);

        let quotes = chain.fetch_quotes(&[a_symbol()]).await.unwrap();
        assert_eq!(quotes, vec![quote()]);

        let health = chain.health();
        assert_eq!(health.err_cycles("tencent"), 1);
        assert_eq!(health.ok_cycles("sina"), 1);
        assert_eq!(health.err_cycles("eastmoney"), 0);
        assert!(health.last_error("tencent").is_some());
    }

    #[tokio::test]
    async fn switches_from_real_tencent_wiremock_500_to_sina_mock() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/q=sh560010"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&mock)
            .await;

        let chain = FallbackChain::new(vec![
            Box::new(TencentSource::new(mock.uri())),
            Box::new(MockSource {
                name: "sina",
                result: Ok(vec![quote()]),
            }),
        ]);

        let quotes = chain.fetch_quotes(&[a_symbol()]).await.unwrap();
        assert_eq!(quotes, vec![quote()]);

        let health = chain.health();
        assert_eq!(health.err_cycles("tencent"), 1);
        assert_eq!(health.ok_cycles("sina"), 1);
    }

    #[tokio::test]
    async fn first_source_empty_is_incomplete_and_switches() {
        let chain = FallbackChain::new(vec![
            Box::new(MockSource {
                name: "tencent",
                result: Ok(vec![]),
            }),
            Box::new(MockSource {
                name: "sina",
                result: Ok(vec![quote()]),
            }),
        ]);

        let quotes = chain.fetch_quotes(&[a_symbol()]).await.unwrap();
        assert_eq!(quotes, vec![quote()]);

        let health = chain.health();
        assert_eq!(health.err_cycles("tencent"), 1);
        assert_eq!(health.ok_cycles("sina"), 1);
    }

    #[tokio::test]
    async fn partial_source_result_switches_to_complete_source() {
        let mut second_quote = quote();
        second_quote.price = Some(4.0);
        let symbols = [a_symbol(), crate::symbol::symbol(Market::A, "000001")];
        let chain = FallbackChain::new(vec![
            Box::new(MockSource {
                name: "tencent",
                result: Ok(vec![quote()]),
            }),
            Box::new(MockSource {
                name: "sina",
                result: Ok(vec![quote(), second_quote]),
            }),
        ]);

        let quotes = chain.fetch_quotes(&symbols).await.unwrap();
        assert_eq!(quotes, vec![quote(), second_quote]);
        assert_eq!(chain.health().err_cycles("tencent"), 1);
        assert_eq!(chain.health().ok_cycles("sina"), 1);
    }

    #[tokio::test]
    async fn all_errors_returns_last_error() {
        let chain = FallbackChain::new(vec![
            Box::new(MockSource {
                name: "tencent",
                result: Err(SourceError::Transport("first".into())),
            }),
            Box::new(MockSource {
                name: "sina",
                result: Err(SourceError::Parse("second".into())),
            }),
        ]);

        let err = chain
            .fetch_quotes(&[a_symbol()])
            .await
            .expect_err("all err");
        assert!(matches!(err, SourceError::Parse(_)));

        let health = chain.health();
        assert_eq!(health.err_cycles("tencent"), 1);
        assert_eq!(health.err_cycles("sina"), 1);
    }

    #[tokio::test]
    async fn health_counts_accumulate_across_cycles() {
        let health = Arc::new(SourceHealth::default());
        let chain = FallbackChain::with_health(
            vec![Box::new(MockSource {
                name: "tencent",
                result: Ok(vec![quote()]),
            })],
            Arc::clone(&health),
        );

        chain.fetch_quotes(&[a_symbol()]).await.unwrap();
        chain.fetch_quotes(&[a_symbol()]).await.unwrap();

        assert_eq!(health.ok_cycles("tencent"), 2);
        assert_eq!(health.err_cycles("tencent"), 0);
    }

    #[tokio::test]
    async fn quote_data_falls_back_and_keeps_snapshot() {
        #[derive(Clone)]
        struct SnapshotSource {
            data: Result<Vec<QuoteData>, SourceError>,
        }

        impl QuoteSource for SnapshotSource {
            fn name(&self) -> &'static str {
                "snapshot"
            }

            fn fetch_quotes(
                &self,
                _symbols: &[Symbol],
            ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
                let data = self.data.clone();
                Box::pin(async move {
                    data.map(|items| items.into_iter().map(|item| item.quote).collect())
                })
            }

            fn fetch_quote_data(
                &self,
                _symbols: &[Symbol],
            ) -> Pin<Box<dyn Future<Output = Result<Vec<QuoteData>, SourceError>> + Send>>
            {
                let data = self.data.clone();
                Box::pin(async move { data })
            }
        }

        let snapshot = QuoteSnapshot {
            ts: quote().ts,
            bids: vec![Level {
                price: Some(3.207),
                volume: Some(35_500.0),
            }],
            asks: Vec::new(),
        };
        let chain = FallbackChain::new(vec![
            Box::new(MockSource {
                name: "tencent",
                result: Err(SourceError::Transport("down".into())),
            }),
            Box::new(SnapshotSource {
                data: Ok(vec![QuoteData {
                    quote: quote(),
                    snapshot: Some(snapshot.clone()),
                }]),
            }),
        ]);

        let data = chain.fetch_quote_data(&[a_symbol()]).await.unwrap();
        assert_eq!(data[0].snapshot, Some(snapshot));
        assert_eq!(chain.health().err_cycles("tencent"), 1);
        assert_eq!(chain.health().ok_cycles("snapshot"), 1);
    }

    #[tokio::test]
    async fn empty_chain_returns_unavailable() {
        let chain = FallbackChain::new(Vec::new());
        let err = chain.fetch_quotes(&[a_symbol()]).await.expect_err("empty");
        assert!(matches!(err, SourceError::Unavailable(_)));
        assert!(chain.fetch_quotes(&[]).await.unwrap().is_empty());
    }

    #[derive(Clone)]
    struct DelayedSource {
        name: &'static str,
        delay: Duration,
        result: Result<Vec<Quote>, SourceError>,
    }

    impl QuoteSource for DelayedSource {
        fn name(&self) -> &'static str {
            self.name
        }

        fn fetch_quotes(
            &self,
            _symbols: &[Symbol],
        ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
            let delay = self.delay;
            let result = self.result.clone();
            Box::pin(async move {
                tokio::time::sleep(delay).await;
                result
            })
        }
    }

    #[tokio::test]
    async fn slow_primary_times_out_and_falls_back() {
        let mut fast_quote = quote();
        fast_quote.price = Some(4.0);

        let chain = FallbackChain::new(vec![
            Box::new(DelayedSource {
                name: "tencent",
                delay: Duration::from_secs(1),
                result: Ok(vec![quote()]),
            }),
            Box::new(DelayedSource {
                name: "sina",
                delay: Duration::ZERO,
                result: Ok(vec![fast_quote]),
            }),
        ])
        .with_source_timeout(Duration::from_millis(50));

        let started = std::time::Instant::now();
        let quotes = chain.fetch_quotes(&[a_symbol()]).await.unwrap();
        let elapsed = started.elapsed();

        assert_eq!(quotes, vec![fast_quote]);
        assert!(
            elapsed < Duration::from_millis(500),
            "超时应立即取消慢源，而不是等它返回：{elapsed:?}"
        );
        let health = chain.health();
        assert_eq!(health.err_cycles("tencent"), 1);
        assert_eq!(health.ok_cycles("sina"), 1);
        assert!(
            health
                .last_error("tencent")
                .is_some_and(|e| e.contains("超时"))
        );
    }

    #[tokio::test]
    async fn all_sources_timeout_returns_error() {
        let chain = FallbackChain::new(vec![
            Box::new(DelayedSource {
                name: "tencent",
                delay: Duration::from_secs(1),
                result: Ok(vec![quote()]),
            }),
            Box::new(DelayedSource {
                name: "sina",
                delay: Duration::from_secs(1),
                result: Ok(vec![quote()]),
            }),
        ])
        .with_source_timeout(Duration::from_millis(30));

        let err = chain
            .fetch_quotes(&[a_symbol()])
            .await
            .expect_err("both timeout");
        assert!(matches!(err, SourceError::Transport(_)));
        assert!(err.to_string().contains("超时"), "错误信息应含超时: {err}");

        let health = chain.health();
        assert_eq!(health.err_cycles("tencent"), 1);
        assert_eq!(health.err_cycles("sina"), 1);
    }

    #[tokio::test]
    async fn source_timeout_does_not_apply_to_empty_request() {
        let chain = FallbackChain::new(vec![Box::new(DelayedSource {
            name: "tencent",
            delay: Duration::from_secs(1),
            result: Ok(vec![quote()]),
        })])
        .with_source_timeout(Duration::from_millis(1));

        let started = std::time::Instant::now();
        let quotes = chain.fetch_quotes(&[]).await.unwrap();
        assert!(quotes.is_empty());
        assert!(started.elapsed() < Duration::from_millis(100));
        assert_eq!(chain.health().err_cycles("tencent"), 0);
    }
}
