//! 行情源抽象：主源 + failover 链。
//!
//! # 三源策略
//!
//! | 优先级 | 源 | 格式 | 说明 |
//! |---|---|---|---|
//! | 主 | 腾讯 `qt.gtimg.cn` | GBK 文本，`~` 分隔，批量 | 由 `tests/fixtures/` 与 source 测试固化 |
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
//! fallback 链语义（M2）：任何 `SourceError` 变体都会切换源；只有满足批量契约的完整
//! `Ok` 才停止切换。非空请求的结果必须每项恰好一条、顺序与请求一致；空/部分结果
//! 视为 `Unavailable`。空请求直接返回空结果，不触发网络请求。
//!
//! `QuoteSource` 定义为**批量**接口，东财实现内部对每只并发请求、任一标的终态失败
//! 立即取消其余在途请求并保持返回顺序——fallback 在批量层面切换，不在单只混搭。
//!
//! 本模块的 [`QuoteSource`] 保持对象安全：`fetch_quotes` 返回 boxed future，
//! 因此 fallback 链可直接构造为 `Vec<Box<dyn QuoteSource>>`。
//!
//! # 共享解析工具
//!
//! 腾讯/新浪/东财共用的 GBK 解码、数值容错、引号载荷提取和东八区时间换算
//! 收敛在本模块，避免三份实现各写各的解析。

pub mod eastmoney;
pub mod fallback;
pub mod sina;
pub mod tencent;

pub use eastmoney::EastmoneySource;
pub use fallback::{FallbackChain, SourceHealth};
pub use sina::SinaSource;
pub use tencent::TencentSource;

use chrono::{FixedOffset, NaiveDate, TimeZone};
use encoding_rs::GBK;
use market_protocol::v1::{Quote, QuoteSnapshot, Symbol};
use std::future::Future;
use std::pin::Pin;

/// 同一行情源返回的成交快照与盘口快照。
///
/// `snapshot` 使用 `Option` 表示源能力差异；没有盘口的源不能伪造五档数据。
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteData {
    pub quote: Quote,
    pub snapshot: Option<QuoteSnapshot>,
}

/// A 股行情源固定使用东八区。
const CN_TZ_OFFSET_SECS: i32 = 8 * 3600;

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
/// 空请求必须返回 `Ok(Vec::new())` 且不发请求。非空请求成功时，返回值必须包含每个
/// 请求标的恰好一条行情，并严格保持请求顺序；缺失/部分/无匹配结果应返回
/// `SourceError::Unavailable`，不要返回 partial `Ok`。停牌标的只要返回对应记录，
/// 空值或 `-` 按源实现的数值容错规则处理。
///
/// 返回 boxed future 以保持对象安全，使 fallback 链可用 `Box<dyn QuoteSource>`。
pub trait QuoteSource: Send + Sync {
    /// 源标识，用于健康观测。
    fn name(&self) -> &'static str;

    fn fetch_quotes(
        &self,
        symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>>;

    /// 批量拉取成交与盘口快照。
    ///
    /// 默认实现把旧行情源返回的完整、有序 `Quote` 包装为无盘口记录，保证已有的
    /// `QuoteSource` 实现无需修改即可继续工作。提供盘口的源应覆盖此方法，以便在
    /// 一次 HTTP 请求中同时解析两类数据；其顺序和完整性契约与 `fetch_quotes` 相同。
    fn fetch_quote_data(
        &self,
        symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<QuoteData>, SourceError>> + Send>> {
        let future = self.fetch_quotes(symbols);
        Box::pin(async move {
            future.await.map(|quotes| {
                quotes
                    .into_iter()
                    .map(|quote| QuoteData {
                        quote,
                        snapshot: None,
                    })
                    .collect()
            })
        })
    }
}

/// GBK 解码。非法字节按 `U+FFFD` 替换，不中断整条响应解析。
pub(crate) fn decode_gbk(bytes: &[u8]) -> String {
    let (text, _, _) = GBK.decode(bytes);
    text.into_owned()
}

/// 数值字段容错解析：空串 / `-` 按 0 处理（与 ex_monitor 语义一致）。
pub(crate) fn parse_f64(s: &str, field: &str) -> Result<f64, SourceError> {
    let s = s.trim();
    if s.is_empty() || s == "-" {
        return Ok(0.0);
    }
    s.parse::<f64>()
        .map_err(|_| SourceError::Parse(format!("字段 {field} 数值非法: {s}")))
}

/// 取 `xxx="..."` 引号内载荷。腾讯 `v_` 与新浪 `hq_str_` 通用。
pub(crate) fn quoted_payload(line: &str) -> Result<&str, SourceError> {
    let start = line
        .find('"')
        .ok_or_else(|| SourceError::Parse("缺少开头引号".into()))?
        + 1;
    let rest = &line[start..];
    let close_rel = rest
        .find('"')
        .ok_or_else(|| SourceError::Parse("缺少结尾引号".into()))?;
    Ok(&rest[..close_rel])
}

/// 东八区日期时间 → epoch 毫秒。
pub(crate) fn cn_datetime_to_epoch_ms(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
) -> Result<i64, SourceError> {
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
    {
        return Err(SourceError::Parse(format!(
            "非法日期时间: {year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
        )));
    }

    let date = NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|d| d.and_hms_opt(hour, minute, second))
        .ok_or_else(|| {
            SourceError::Parse(format!("非法日期时间: {year:04}-{month:02}-{day:02}"))
        })?;
    let tz = FixedOffset::east_opt(CN_TZ_OFFSET_SECS).expect("+08:00 offset valid");
    tz.from_local_datetime(&date)
        .single()
        .map(|dt| dt.timestamp_millis())
        .ok_or_else(|| SourceError::Parse(format!("无法转换东八区时间: {date}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use market_protocol::v1::Quote;

    /// 最小可故障 mock：M2 fallback 测试会注入这类实现。
    #[derive(Debug, Clone)]
    struct MockQuoteSource {
        result: Result<Vec<Quote>, SourceError>,
    }

    impl QuoteSource for MockQuoteSource {
        fn name(&self) -> &'static str {
            "mock"
        }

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
        };

        let chain: Vec<Box<dyn QuoteSource>> = vec![
            Box::new(MockQuoteSource {
                result: Ok(vec![quote]),
            }),
            Box::new(MockQuoteSource {
                result: Err(SourceError::Transport("mock down".into())),
            }),
        ];

        assert_eq!(chain[0].name(), "mock");
        let quotes = chain[0].fetch_quotes(&[]).await.expect("mock ok");
        assert_eq!(quotes, vec![quote]);

        let err = chain[1].fetch_quotes(&[]).await.expect_err("mock err");
        assert!(matches!(err, SourceError::Transport(_)));
    }
}
