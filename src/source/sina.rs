//! 新浪行情源实现。
//!
//! 拉取链路：HTTP 批量 GET → GBK 解码 → `,` 字段解析 → [`Quote`] 映射。
//!
//! 新浪 `hq.sinajs.cn` 返回 GBK 编码的 `var hq_str_shxxxxxx="..."` 文本，
//! 字段按 `,` 分隔；载荷内没有代码字段，代码从行前缀 `hq_str_sh560010=` 抽取。
//! 请求必须携带 `Referer: https://finance.sina.com.cn`，否则会被源拒绝。

use super::{
    QuoteData, QuoteSource, SourceError, cn_datetime_to_epoch_ms, decode_gbk, parse_f64,
    quoted_payload,
};
use crate::symbol::code_of;
use market_protocol::v1::{Level, Quote, QuoteSnapshot, Symbol};
use reqwest::Client;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

/// 默认请求超时：5 秒。
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// 新浪必带的反爬/来源请求头。
const REFERER: &str = "https://finance.sina.com.cn";
/// 字段数下限：覆盖下标 31（时间）。
const MIN_SINA_FIELDS: usize = 32;

/// 新浪行情源。
#[derive(Debug, Clone)]
pub struct SinaSource {
    client: Client,
    base_url: String,
}

impl SinaSource {
    /// 创建新浪源，内部 `reqwest::Client` 默认 5 秒超时。
    pub fn new(base_url: impl Into<String>) -> Self {
        let client = Client::builder()
            .timeout(DEFAULT_TIMEOUT)
            .build()
            .expect("failed to build reqwest client");
        Self::with_client(client, base_url)
    }

    /// 用外部 `Client` 创建新浪源，便于测试注入短超时 / mock 客户端。
    pub fn with_client(client: Client, base_url: impl Into<String>) -> Self {
        Self {
            client,
            base_url: base_url.into(),
        }
    }

    async fn fetch_quote_data_inner(
        &self,
        symbols: &[Symbol],
    ) -> Result<Vec<QuoteData>, SourceError> {
        if symbols.is_empty() {
            return Ok(Vec::new());
        }

        let url = build_url(&self.base_url, symbols);
        let response = self
            .client
            .get(&url)
            .header("Referer", REFERER)
            .send()
            .await
            .map_err(|e| SourceError::Transport(format!("新浪请求失败: {e}")))?;

        if !response.status().is_success() {
            return Err(SourceError::Transport(format!(
                "新浪 HTTP 状态异常: {}",
                response.status()
            )));
        }

        let bytes = response
            .bytes()
            .await
            .map_err(|e| SourceError::Transport(format!("读取新浪响应失败: {e}")))?;
        let body = decode_gbk(&bytes);
        let parsed = parse_sina_with_snapshot(&body)?;

        correlate_quote_data(symbols, parsed)
    }

    async fn fetch_quotes_inner(&self, symbols: &[Symbol]) -> Result<Vec<Quote>, SourceError> {
        Ok(self
            .fetch_quote_data_inner(symbols)
            .await?
            .into_iter()
            .map(|data| data.quote)
            .collect())
    }
}

impl QuoteSource for SinaSource {
    fn name(&self) -> &'static str {
        "sina"
    }

    fn fetch_quotes(
        &self,
        symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Quote>, SourceError>> + Send>> {
        let this = self.clone();
        let symbols = symbols.to_vec();
        Box::pin(async move { this.fetch_quotes_inner(&symbols).await })
    }

    fn fetch_quote_data(
        &self,
        symbols: &[Symbol],
    ) -> Pin<Box<dyn Future<Output = Result<Vec<QuoteData>, SourceError>> + Send>> {
        let this = self.clone();
        let symbols = symbols.to_vec();
        Box::pin(async move { this.fetch_quote_data_inner(&symbols).await })
    }
}

/// 按 `{base_url}/list=sh560010,sz000001,...` 构造批量请求 URL。
fn build_url(base_url: &str, symbols: &[Symbol]) -> String {
    let base = base_url.trim_end_matches('/');
    let codes: Vec<String> = symbols.iter().map(|s| sina_code(code_of(s))).collect();
    format!("{base}/list={}", codes.join(","))
}

/// A 股代码转新浪前缀：6/5 开头 → 沪市，其余 → 深市。
fn sina_code(code: &str) -> String {
    if code.starts_with('6') || code.starts_with('5') {
        format!("sh{code}")
    } else {
        format!("sz{code}")
    }
}

/// 解析新浪批量响应正文。
///
/// 返回 `(代码, Quote)` 列表；批量关联时由调用方校验请求标的是否完整。
pub fn parse_sina(body: &str) -> Result<Vec<(String, Quote)>, SourceError> {
    Ok(parse_sina_with_snapshot(body)?
        .into_iter()
        .map(|(code, quote, _)| (code, quote))
        .collect())
}

/// 解析新浪批量响应，并同时返回每个标的的盘口快照。
pub fn parse_sina_with_snapshot(
    body: &str,
) -> Result<Vec<(String, Quote, QuoteSnapshot)>, SourceError> {
    let mut quotes = Vec::new();
    let mut saw_any = false;

    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        saw_any = true;
        quotes.push(parse_sina_line(line)?);
    }

    if !saw_any {
        return Err(SourceError::Parse("新浪响应为空".into()));
    }

    Ok(quotes)
}

fn parse_sina_line(line: &str) -> Result<(String, Quote, QuoteSnapshot), SourceError> {
    if !line.contains("hq_str_") {
        return Err(SourceError::Parse(format!("非 hq_str_ 行: {line:?}")));
    }

    let code = sina_code_from_prefix(line)?;
    let payload = quoted_payload(line)?;
    let fields: Vec<&str> = payload.split(',').collect();
    if fields.len() < MIN_SINA_FIELDS {
        return Err(SourceError::Parse(format!(
            "新浪字段数不足: got {}, need at least {}",
            fields.len(),
            MIN_SINA_FIELDS
        )));
    }

    let ts = parse_sina_datetime(fields[30], fields[31])?;
    let quote = Quote {
        ts: Some(ts),
        price: Some(parse_f64(fields[3], "price")?),
        open: Some(parse_f64(fields[1], "open")?),
        high: Some(parse_f64(fields[4], "high")?),
        low: Some(parse_f64(fields[5], "low")?),
        pre_close: Some(parse_f64(fields[2], "pre_close")?),
        volume: Some(parse_f64(fields[8], "volume")?),
        amount: Some(parse_f64(fields[9], "amount")?),
        in_vol: None,
        out_vol: None,
    };

    let extended_layout = is_extended_sina_layout(&fields);
    let (ask_prices, ask_volumes) = if extended_layout {
        // 部分新浪响应在五档后还带第六档价格：第六档价格位于买一/卖一
        // 价格序列的末端，不能把它当作数量字段；本分支按 34 字段样本对齐。
        ([7, 21, 23, 25, 27], [20, 22, 24, 26, 28])
    } else {
        ([7, 20, 22, 24, 26], [19, 21, 23, 25, 27])
    };
    let snapshot = QuoteSnapshot {
        ts: Some(ts),
        bids: parse_book_levels(&fields, [6, 11, 13, 15, 17], [10, 12, 14, 16, 18], "买")?,
        asks: parse_book_levels(&fields, ask_prices, ask_volumes, "卖")?,
    };

    Ok((code, quote, snapshot))
}

fn is_extended_sina_layout(fields: &[&str]) -> bool {
    fields.len() >= 34
        && fields[19].contains('.')
        && fields[20].parse::<f64>().is_ok()
        && !fields[20].contains('.')
        && fields[29].contains('.')
}

fn parse_book_levels(
    fields: &[&str],
    price_indexes: [usize; 5],
    volume_indexes: [usize; 5],
    side: &str,
) -> Result<Vec<Level>, SourceError> {
    let mut levels = Vec::new();
    for level in 0..5 {
        let price_field = fields.get(price_indexes[level]).copied().unwrap_or("");
        let volume_field = fields.get(volume_indexes[level]).copied().unwrap_or("");
        if price_field.trim().is_empty() || price_field.trim() == "-" {
            continue;
        }

        levels.push(Level {
            price: Some(parse_f64(price_field, &format!("{side}{}价格", level + 1))?),
            volume: Some(parse_f64(
                volume_field,
                &format!("{side}{}数量", level + 1),
            )?),
        });
    }
    Ok(levels)
}

/// 从 `var hq_str_sh560010="..."` 行前缀抽取 A 股代码，返回 `560010`。
fn sina_code_from_prefix(line: &str) -> Result<String, SourceError> {
    let marker = "hq_str_";
    let start = line
        .find(marker)
        .ok_or_else(|| SourceError::Parse(format!("缺少 hq_str_ 前缀: {line:?}")))?
        + marker.len();
    let after = &line[start..];
    let end = after
        .find('=')
        .ok_or_else(|| SourceError::Parse(format!("缺少 = 分隔: {line:?}")))?;
    let raw = after[..end].trim();
    if raw.is_empty() {
        return Err(SourceError::Parse("新浪行前缀缺少代码".into()));
    }

    let code = raw
        .strip_prefix("sh")
        .or_else(|| raw.strip_prefix("sz"))
        .unwrap_or(raw);
    Ok(code.to_string())
}

fn parse_sina_datetime(date: &str, time: &str) -> Result<i64, SourceError> {
    let date = date.trim();
    let time = time.trim();
    let date_parts: Vec<&str> = date.split('-').collect();
    let time_parts: Vec<&str> = time.split(':').collect();
    if date_parts.len() != 3 || time_parts.len() != 3 {
        return Err(SourceError::Parse(format!(
            "新浪日期时间格式非法: {date} {time}"
        )));
    }

    let year = parse_component(date_parts[0], "日期年份")?;
    let month = parse_component(date_parts[1], "日期月份")?;
    let day = parse_component(date_parts[2], "日期日")?;
    let hour = parse_component(time_parts[0], "时间小时")?;
    let minute = parse_component(time_parts[1], "时间分钟")?;
    let second = parse_component(time_parts[2], "时间秒")?;

    cn_datetime_to_epoch_ms(
        year,
        month as u32,
        day as u32,
        hour as u32,
        minute as u32,
        second as u32,
    )
}

fn parse_component(s: &str, field: &str) -> Result<i32, SourceError> {
    s.parse::<i32>()
        .map_err(|_| SourceError::Parse(format!("{field}非法: {s}")))
}

/// 把解析结果按请求 `Symbol` 顺序关联；缺失或重复代码均拒绝，避免错绑行情。
fn correlate_quote_data(
    symbols: &[Symbol],
    parsed: Vec<(String, Quote, QuoteSnapshot)>,
) -> Result<Vec<QuoteData>, SourceError> {
    let mut by_code = HashMap::new();
    let mut seen = HashSet::new();
    for (code, quote, snapshot) in parsed {
        if !seen.insert(code.clone()) {
            return Err(SourceError::Parse(format!("新浪响应重复代码: {code}")));
        }
        by_code.insert(
            code,
            QuoteData {
                quote,
                snapshot: Some(snapshot),
            },
        );
    }

    symbols
        .iter()
        .map(|symbol| {
            by_code.get(code_of(symbol)).cloned().ok_or_else(|| {
                SourceError::Unavailable(format!("新浪响应缺少标的: {}", code_of(symbol)))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use market_protocol::v1::Market;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const FIXTURE_TS: i64 = 1_787_902_498_000; // 2026-08-28 15:34:58 +08:00

    fn a_symbol(code: &str) -> Symbol {
        crate::symbol::symbol(Market::A, code)
    }

    /// 构造一条最少 32 个字段的新浪响应行。
    #[allow(clippy::too_many_arguments)]
    fn sina_line(
        code: &str,
        open: &str,
        pre_close: &str,
        price: &str,
        high: &str,
        low: &str,
        volume: &str,
        amount: &str,
        date: &str,
        time: &str,
    ) -> String {
        let mut fields = vec![String::new(); 32];
        fields[0] = "测试ETF".into();
        fields[1] = open.into();
        fields[2] = pre_close.into();
        fields[3] = price.into();
        fields[4] = high.into();
        fields[5] = low.into();
        fields[8] = volume.into();
        fields[9] = amount.into();
        fields[30] = date.into();
        fields[31] = time.into();
        format!("var hq_str_{code}=\"{}\";", fields.join(","))
    }

    #[test]
    fn parses_real_560010_fixture() {
        let bytes = include_bytes!("../../tests/fixtures/sina_560010.gbk");
        let body = decode_gbk(bytes);
        let parsed = parse_sina(&body).expect("fixture parse");
        assert_eq!(parsed.len(), 1);

        let (code, quote) = &parsed[0];
        assert_eq!(code, "560010");
        assert_eq!(quote.ts, Some(FIXTURE_TS));
        assert_eq!(quote.price, Some(3.208));
        assert_eq!(quote.open, Some(3.211));
        assert_eq!(quote.high, Some(3.245));
        assert_eq!(quote.low, Some(3.204));
        assert_eq!(quote.pre_close, Some(3.220));
        assert_eq!(quote.volume, Some(132_885_972.0)); // 新浪直接给股，不乘 100
        assert_eq!(quote.amount, Some(428_272_326.0)); // 新浪直接给元，不乘 10000
        assert_eq!(quote.in_vol, None);
        assert_eq!(quote.out_vol, None);
    }

    #[test]
    fn parses_synthetic_line_uses_direct_units() {
        let body = sina_line(
            "sh560010",
            "3.211",
            "3.220",
            "3.208",
            "3.245",
            "3.204",
            "132886000",
            "428272326",
            "2026-08-28",
            "15:34:58",
        );
        let (code, quote) = parse_sina(&body).unwrap().remove(0);
        assert_eq!(code, "560010");
        assert_eq!(quote.volume, Some(132_886_000.0));
        assert_eq!(quote.amount, Some(428_272_326.0));
        assert_eq!(quote.in_vol, None);
    }

    #[test]
    fn sina_code_from_prefix_strips_sh_sz() {
        assert_eq!(
            sina_code_from_prefix(r#"var hq_str_sh560010="...";"#).unwrap(),
            "560010"
        );
        assert_eq!(
            sina_code_from_prefix(r#"var hq_str_sz000001="...";"#).unwrap(),
            "000001"
        );
        assert!(sina_code_from_prefix(r#"var other="...";"#).is_err());
    }

    #[test]
    fn too_few_fields_is_parse_error() {
        let body = r#"var hq_str_sh560010="中证1000ETF广发,3.211,3.220,3.208";"#;
        assert!(matches!(parse_sina(body), Err(SourceError::Parse(_))));
    }

    #[test]
    fn empty_response_is_parse_error() {
        assert!(matches!(parse_sina(""), Err(SourceError::Parse(_))));
        assert!(matches!(parse_sina("  \n  \n"), Err(SourceError::Parse(_))));
    }

    #[test]
    fn non_hq_str_line_is_parse_error() {
        assert!(matches!(parse_sina("hello"), Err(SourceError::Parse(_))));
    }

    #[test]
    fn prefix_mapping_sh_for_6_and_5_sz_otherwise() {
        assert_eq!(sina_code("560010"), "sh560010");
        assert_eq!(sina_code("600000"), "sh600000");
        assert_eq!(sina_code("000001"), "sz000001");
        assert_eq!(sina_code("300001"), "sz300001");
    }

    #[test]
    fn build_url_joins_prefixed_codes() {
        let symbols = [a_symbol("560010"), a_symbol("000001")];
        assert_eq!(
            build_url("https://hq.sinajs.cn", &symbols),
            "https://hq.sinajs.cn/list=sh560010,sz000001"
        );
        assert_eq!(
            build_url("https://hq.sinajs.cn/", &symbols),
            "https://hq.sinajs.cn/list=sh560010,sz000001"
        );
    }

    #[tokio::test]
    async fn fetch_quotes_returns_empty_for_empty_symbols_without_request() {
        let mock = MockServer::start().await;
        let source = SinaSource::new(mock.uri());
        let quotes = source.fetch_quotes(&[]).await.unwrap();
        assert!(quotes.is_empty());
    }

    #[tokio::test]
    async fn fetch_quotes_batch_success_requires_referer_and_parses() {
        let mock = MockServer::start().await;
        let body = sina_line(
            "sh560010",
            "3.211",
            "3.220",
            "3.208",
            "3.245",
            "3.204",
            "132886000",
            "428272326",
            "2026-08-28",
            "15:34:58",
        );

        Mock::given(method("GET"))
            .and(path("/list=sh560010"))
            .and(header("Referer", REFERER))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/plain"))
            .expect(1)
            .mount(&mock)
            .await;

        let source = SinaSource::new(mock.uri());
        let quotes = source.fetch_quotes(&[a_symbol("560010")]).await.unwrap();
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].price, Some(3.208));
        mock.verify().await;
    }

    #[tokio::test]
    async fn fetch_quotes_http_500_maps_to_transport() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/list=sh560010"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&mock)
            .await;

        let source = SinaSource::new(mock.uri());
        let err = source
            .fetch_quotes(&[a_symbol("560010")])
            .await
            .expect_err("500 should be transport error");
        assert!(matches!(err, SourceError::Transport(_)));
    }

    #[test]
    fn duplicate_response_code_is_parse_error() {
        let line = sina_line(
            "sh560010",
            "3.211",
            "3.220",
            "3.208",
            "3.245",
            "3.204",
            "100",
            "320",
            "2026-08-28",
            "15:34:58",
        );
        let parsed = parse_sina_with_snapshot(&format!("{line}\n{line}")).unwrap();
        let symbols = [a_symbol("560010")];
        assert!(matches!(
            correlate_quote_data(&symbols, parsed),
            Err(SourceError::Parse(_))
        ));
    }

    #[test]
    fn missing_response_code_is_unavailable() {
        let line = sina_line(
            "sh560010",
            "3.211",
            "3.220",
            "3.208",
            "3.245",
            "3.204",
            "100",
            "320",
            "2026-08-28",
            "15:34:58",
        );
        let parsed = parse_sina_with_snapshot(&line).unwrap();
        let symbols = [a_symbol("560010"), a_symbol("000001")];
        assert!(matches!(
            correlate_quote_data(&symbols, parsed),
            Err(SourceError::Unavailable(_))
        ));
    }

    #[test]
    fn response_order_is_correlated_to_request_order() {
        let first = sina_line(
            "sh560010",
            "3.211",
            "3.220",
            "3.208",
            "3.245",
            "3.204",
            "100",
            "320",
            "2026-08-28",
            "15:34:58",
        );
        let second = sina_line(
            "sz000001",
            "10.10",
            "10.00",
            "10.50",
            "10.60",
            "9.90",
            "100",
            "1000",
            "2026-08-28",
            "09:30:00",
        );
        let parsed = parse_sina_with_snapshot(&format!("{second}\n{first}")).unwrap();
        let symbols = [a_symbol("560010"), a_symbol("000001")];
        let data = correlate_quote_data(&symbols, parsed).unwrap();
        assert_eq!(data[0].quote.price, Some(3.208));
        assert_eq!(data[1].quote.price, Some(10.50));
    }
}
