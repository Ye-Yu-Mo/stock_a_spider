//! 东财行情源实现。
//!
//! 拉取链路：HTTP 单只 GET → JSON 解析 → [`Quote`] 映射。
//!
//! 东财批量接口不稳定，因此这里只使用单只 `/api/qt/stock/get`，内部对每个标的
//! 并发发起请求实现 [`QuoteSource`] 的批量接口，结果按请求顺序重排。批量请求必须
//! 全部成功并返回对应标的；任一标的 transport/parse/缺失失败，立即取消其余在途请求
//! 并返回错误（不等待慢请求），避免 partial 数据错配。

use super::{QuoteSource, SourceError, parse_f64};
use crate::symbol::code_of;
use market_protocol::v1::{Quote, Symbol};
use reqwest::Client;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use tokio::task::JoinSet;

/// 默认请求超时：5 秒。
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// 东财行情源。
#[derive(Debug, Clone)]
pub struct EastmoneySource {
    client: Client,
    base_url: String,
}

impl EastmoneySource {
    /// 创建东财源，内部 `reqwest::Client` 默认 5 秒超时。
    pub fn new(base_url: impl Into<String>) -> Self {
        let client = Client::builder()
            .timeout(DEFAULT_TIMEOUT)
            .build()
            .expect("failed to build reqwest client");
        Self::with_client(client, base_url)
    }

    /// 用外部 `Client` 创建东财源，便于测试注入短超时 / mock 客户端。
    pub fn with_client(client: Client, base_url: impl Into<String>) -> Self {
        Self {
            client,
            base_url: base_url.into(),
        }
    }

    async fn fetch_quotes_inner(&self, symbols: &[Symbol]) -> Result<Vec<Quote>, SourceError> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }

        let mut tasks = JoinSet::new();
        for (idx, symbol) in symbols.iter().enumerate() {
            let this = self.clone();
            let symbol = symbol.clone();
            tasks.spawn(async move { (idx, this.fetch_one(&symbol).await) });
        }

        // 每个下标对应其请求 symbol；并发完成乱序，但结果按原始下标落位。
        let mut quotes: Vec<Option<Quote>> = vec![None; symbols.len()];
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok((idx, Ok(Some(quote)))) => quotes[idx] = Some(quote),
                Ok((_, Ok(None))) => {
                    tasks.abort_all();
                    return Err(SourceError::Unavailable("东财批量响应缺少标的".into()));
                }
                Ok((_, Err(err))) => {
                    tasks.abort_all();
                    return Err(err);
                }
                Err(join_err) => {
                    tasks.abort_all();
                    return Err(SourceError::Transport(format!(
                        "东财请求任务失败: {join_err}"
                    )));
                }
            }
        }

        quotes
            .into_iter()
            .enumerate()
            .map(|(idx, quote)| {
                quote.ok_or_else(|| {
                    SourceError::Unavailable(format!("东财批量响应缺少标的（下标 {idx}）"))
                })
            })
            .collect()
    }

    async fn fetch_one(&self, symbol: &Symbol) -> Result<Option<Quote>, SourceError> {
        let url = build_url(&self.base_url, symbol);
        let response = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|e| SourceError::Transport(format!("东财请求失败: {e}")))?;

        if !response.status().is_success() {
            return Err(SourceError::Transport(format!(
                "东财 HTTP 状态异常: {}",
                response.status()
            )));
        }

        let body = response
            .text()
            .await
            .map_err(|e| SourceError::Transport(format!("读取东财响应失败: {e}")))?;
        let Some((code, quote)) = parse_eastmoney(&body)? else {
            return Ok(None);
        };
        if code != code_of(symbol) {
            return Err(SourceError::Parse(format!(
                "东财响应代码不匹配: got {code}, want {}",
                code_of(symbol)
            )));
        }
        Ok(Some(quote))
    }
}

impl QuoteSource for EastmoneySource {
    fn name(&self) -> &'static str {
        "eastmoney"
    }

    fn fetch_quotes(
        &self,
        symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
        let this = self.clone();
        let symbols = symbols.to_vec();
        Box::pin(async move { this.fetch_quotes_inner(&symbols).await })
    }
}

/// 按 `{base_url}/api/qt/stock/get?secid=...` 构造单只请求 URL。
///
/// 字段只保留东财 `/stock/get` 实际返回并会被解析使用的 key。
fn build_url(base_url: &str, symbol: &Symbol) -> String {
    let base = base_url.trim_end_matches('/');
    let code = code_of(symbol);
    let market = eastmoney_market(code);
    let fields = [
        "f43", "f44", "f45", "f46", "f47", "f48", "f49", "f57", "f58", "f60", "f86",
    ]
    .join(",");
    format!("{base}/api/qt/stock/get?secid={market}.{code}&fltt=2&fields={fields}")
}

/// 东财 secid 市场号：6/5 开头 → 沪市 `1`，其余 → 深市 `0`。
fn eastmoney_market(code: &str) -> &'static str {
    if code.starts_with('6') || code.starts_with('5') {
        "1"
    } else {
        "0"
    }
}

/// 解析东财单只 JSON 响应。
///
/// `data` 为 `null` 或 `f43`/`f57` 都不存在时返回 `Ok(None)`，表示源活着但没这只
/// 股票，不是错误。JSON 本身非法时返回 `SourceError::Parse`。
pub fn parse_eastmoney(body: &str) -> Result<Option<(String, Quote)>, SourceError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|e| SourceError::Parse(format!("东财 JSON 非法: {e}")))?;
    let Some(data) = value.get("data") else {
        return Ok(None);
    };
    if data.is_null() {
        return Ok(None);
    }
    let Some(obj) = data.as_object() else {
        return Err(SourceError::Parse("东财 data 不是对象".into()));
    };

    // 东财 `/stock/get` 实际返回 f43/f44/.../f86 形态，不维护未在真实响应中出现的 f2 形态。
    // f43（现价）缺失视为“源活着但没这只股票”。
    if !obj.contains_key("f43") {
        return Ok(None);
    }

    let code = json_str(obj, "f57").ok_or_else(|| SourceError::Parse("东财缺少代码字段".into()))?;
    let price = json_f64(obj, "f43", "price")?;
    let volume = json_f64(obj, "f47", "volume")? * 100.0;
    let amount = json_f64(obj, "f48", "amount")?;
    let high = json_f64(obj, "f44", "high")?;
    let low = json_f64(obj, "f45", "low")?;
    let open = json_f64(obj, "f46", "open")?;
    let pre_close = json_f64(obj, "f60", "pre_close")?;
    let ts = json_i64(obj, "f86", "ts")? * 1000;

    // f49 是东财外盘（手）。内盘没有直接字段时，对 A 股可安全用 volume - out_vol 推导；
    // 若 f49 缺失则内外盘都保持 None。
    let out_vol = if obj.contains_key("f49") {
        Some(json_f64(obj, "f49", "out_vol")? * 100.0)
    } else {
        None
    };
    let in_vol = out_vol.and_then(|ov| (volume >= ov).then_some(volume - ov));

    let quote = Quote {
        ts: Some(ts),
        price: Some(price),
        open: Some(open),
        high: Some(high),
        low: Some(low),
        pre_close: Some(pre_close),
        volume: Some(volume),
        amount: Some(amount),
        in_vol,
        out_vol,
    };

    Ok(Some((code.to_string(), quote)))
}

fn json_str<'a>(obj: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

fn json_f64(
    obj: &serde_json::Map<String, Value>,
    key: &str,
    field: &str,
) -> Result<f64, SourceError> {
    match obj.get(key) {
        Some(Value::Number(n)) => n
            .as_f64()
            .ok_or_else(|| SourceError::Parse(format!("字段 {field} 数值非法: {n}"))),
        Some(Value::String(s)) => parse_f64(s, field),
        _ => Err(SourceError::Parse(format!("东财缺少字段 {key}"))),
    }
}

fn json_i64(
    obj: &serde_json::Map<String, Value>,
    key: &str,
    field: &str,
) -> Result<i64, SourceError> {
    match obj.get(key) {
        Some(Value::Number(n)) => n
            .as_i64()
            .ok_or_else(|| SourceError::Parse(format!("字段 {field} 数值非法: {n}"))),
        Some(Value::String(s)) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| SourceError::Parse(format!("字段 {field} 数值非法: {s}"))),
        _ => Err(SourceError::Parse(format!("东财缺少字段 {key}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use market_protocol::v1::Market;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const REAL_TS_MS: i64 = 1_787_904_716_000; // 2026-08-28 16:11:56 +08:00

    fn a_symbol(code: &str) -> Symbol {
        crate::symbol::symbol(Market::A, code)
    }

    #[test]
    fn parses_real_560010_fixture() {
        let body = include_str!("../../tests/fixtures/eastmoney_560010.json");
        let (code, quote) = parse_eastmoney(body).unwrap().expect("fixture has data");
        assert_eq!(code, "560010");
        assert_eq!(quote.ts, Some(REAL_TS_MS));
        assert_eq!(quote.price, Some(3.208));
        assert_eq!(quote.open, Some(3.211));
        assert_eq!(quote.high, Some(3.245));
        assert_eq!(quote.low, Some(3.204));
        assert_eq!(quote.pre_close, Some(3.220));
        assert_eq!(quote.volume, Some(132_886_000.0));
        assert_eq!(quote.amount, Some(428_272_326.0));
        assert_eq!(quote.in_vol, Some(69_090_700.0)); // 1328860 手 - 637953 手 = 690907 手
        assert_eq!(quote.out_vol, Some(63_795_300.0)); // f49 = 637953 手 × 100
    }

    #[test]
    fn data_null_returns_ok_none() {
        assert!(matches!(parse_eastmoney(r#"{"data":null}"#), Ok(None)));
        assert!(matches!(parse_eastmoney(r#"{"rc":0}"#), Ok(None)));
    }

    #[test]
    fn missing_f43_returns_ok_none() {
        let body = r#"{"data":{"f57":"560010","f58":"中证1000ETF广发"}}"#;
        assert!(matches!(parse_eastmoney(body), Ok(None)));
    }

    #[test]
    fn invalid_json_is_parse_error() {
        assert!(matches!(
            parse_eastmoney("{not json"),
            Err(SourceError::Parse(_))
        ));
    }

    #[test]
    fn secid_market_mapping_6_and_5_is_sh_else_sz() {
        assert_eq!(eastmoney_market("560010"), "1");
        assert_eq!(eastmoney_market("600000"), "1");
        assert_eq!(eastmoney_market("000001"), "0");
        assert_eq!(eastmoney_market("300001"), "0");
    }

    #[test]
    fn build_url_includes_secid_and_real_fields() {
        let url = build_url("https://push2.eastmoney.com", &a_symbol("560010"));
        assert!(url.starts_with("https://push2.eastmoney.com/api/qt/stock/get?"));
        assert!(url.contains("secid=1.560010"));
        assert!(url.contains("fltt=2"));
        assert!(url.contains("fields=f43,f44,f45,f46,f47,f48,f49,f57,f58,f60,f86"));
        assert!(!url.contains("f2"));
        assert!(!url.contains("f50"));
    }

    #[tokio::test]
    async fn fetch_quotes_returns_empty_for_empty_symbols_without_request() {
        let mock = MockServer::start().await;
        let source = EastmoneySource::new(mock.uri());
        let quotes = source.fetch_quotes(&[]).await.unwrap();
        assert!(quotes.is_empty());
    }

    #[tokio::test]
    async fn fetch_quotes_mixed_failure_returns_error() {
        let mock = MockServer::start().await;
        let ok_body = r#"{"data":{"f43":3.208,"f44":3.245,"f45":3.204,"f46":3.211,"f47":1328860,"f48":428272326,"f49":637953,"f57":"560010","f58":"中证1000ETF广发","f60":3.22,"f86":1787904896}}"#;

        Mock::given(method("GET"))
            .and(path("/api/qt/stock/get"))
            .and(query_param("secid", "1.560010"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(ok_body, "application/json"))
            .mount(&mock)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/qt/stock/get"))
            .and(query_param("secid", "0.000001"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&mock)
            .await;

        let source = EastmoneySource::new(mock.uri());
        let symbols = [a_symbol("560010"), a_symbol("000001")];
        let err = source
            .fetch_quotes(&symbols)
            .await
            .expect_err("mixed batch must not return partial success");
        assert!(matches!(err, SourceError::Transport(_)));
    }

    #[tokio::test]
    async fn response_code_mismatch_is_parse_error() {
        let mock = MockServer::start().await;
        let body = r#"{"data":{"f43":3.208,"f44":3.245,"f45":3.204,"f46":3.211,"f47":1328860,"f48":428272326,"f49":637953,"f57":"000001","f58":"平安银行","f60":3.22,"f86":1787904896}}"#;
        Mock::given(method("GET"))
            .and(path("/api/qt/stock/get"))
            .and(query_param("secid", "1.560010"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/json"))
            .mount(&mock)
            .await;

        let source = EastmoneySource::new(mock.uri());
        let err = source
            .fetch_quotes(&[a_symbol("560010")])
            .await
            .expect_err("mismatched code must be rejected");
        assert!(matches!(err, SourceError::Parse(_)));
    }

    #[tokio::test]
    async fn fetch_quotes_all_fail_returns_last_error() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/qt/stock/get"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&mock)
            .await;

        let source = EastmoneySource::new(mock.uri());
        let err = source
            .fetch_quotes(&[a_symbol("560010")])
            .await
            .expect_err("all requests failed");
        assert!(matches!(err, SourceError::Transport(_)));
    }
}
