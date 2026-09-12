//! 腾讯行情源实现。
//!
//! 拉取链路：HTTP 批量 GET → GBK 解码 → `~` 字段解析 → [`Quote`] 映射。
//!
//! # 字段映射说明
//!
//! 腾讯 `qt.gtimg.cn` 返回 GBK 编码的 `v_shxxxxxx="..."` 文本，字段按 `~` 分隔。
//! 解析按列位置容错，只检查字段数下限，腾讯加列不会破坏解析。
//!
//! 真实 560010 响应中，下标 37 是“成交额（万元）”的整数展示，而下标 57 是
//! 带小数的精确“成交额（万元）”。为了与 `market_protocol` 的 560010 fixture
//! 精确一致（`amount = 428272326`），这里优先使用下标 57；旧格式或字段不足时
//! 回退到下标 37。

use super::{
    QuoteData, QuoteSource, SourceError, cn_datetime_to_epoch_ms, decode_gbk, parse_f64,
    quoted_payload,
};
use crate::symbol::code_of;
use chrono::{FixedOffset, TimeZone, Utc};
use market_protocol::v1::{Level, Quote, QuoteSnapshot, Symbol};
use reqwest::Client;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

/// 默认请求超时：5 秒。
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// 字段数下限：覆盖下标 37（成交额展示值）。
const MIN_TENCENT_FIELDS: usize = 38;
/// 精确成交额所在下标（万元，带小数）。
const EXACT_AMOUNT_FIELD: usize = 57;
/// A 股行情源固定使用东八区。
const CN_TZ_OFFSET_SECS: i32 = 8 * 3600;

/// 腾讯行情源。
#[derive(Debug, Clone)]
pub struct TencentSource {
    client: Client,
    base_url: String,
}

impl TencentSource {
    /// 创建腾讯源，内部 `reqwest::Client` 默认 5 秒超时。
    pub fn new(base_url: impl Into<String>) -> Self {
        let client = Client::builder()
            .timeout(DEFAULT_TIMEOUT)
            .build()
            .expect("failed to build reqwest client");
        Self::with_client(client, base_url)
    }

    /// 用外部 `Client` 创建腾讯源，便于测试注入短超时 / mock 客户端。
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
            .send()
            .await
            .map_err(|e| SourceError::Transport(format!("腾讯请求失败: {e}")))?;

        if !response.status().is_success() {
            return Err(SourceError::Transport(format!(
                "腾讯 HTTP 状态异常: {}",
                response.status()
            )));
        }

        let bytes = response
            .bytes()
            .await
            .map_err(|e| SourceError::Transport(format!("读取腾讯响应失败: {e}")))?;
        let body = decode_gbk(&bytes);
        let parsed = parse_tencent_with_snapshot(&body, today_start_epoch_ms())?;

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

impl QuoteSource for TencentSource {
    fn name(&self) -> &'static str {
        "tencent"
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

/// 按 `{base_url}/q=sh560010,sz000001,...` 构造批量请求 URL。
fn build_url(base_url: &str, symbols: &[Symbol]) -> String {
    let base = base_url.trim_end_matches('/');
    let codes: Vec<String> = symbols.iter().map(|s| tencent_code(code_of(s))).collect();
    format!("{base}/q={}", codes.join(","))
}

/// A 股代码转腾讯前缀：6/5 开头 → 沪市，其余 → 深市。
fn tencent_code(code: &str) -> String {
    if code.starts_with('6') || code.starts_with('5') {
        format!("sh{code}")
    } else {
        format!("sz{code}")
    }
}

/// 解析腾讯批量响应正文。
///
/// 入参 `day_start_epoch_ms` 是交易日零点（东八区 epoch 毫秒），用于兼容
/// 只返回 `HH:MM:SS` 的时间格式；真实腾讯响应返回 `YYYYMMDDHHMMSS` 时，
/// 直接解析为东八区 epoch 毫秒，此时 `day_start_epoch_ms` 不参与计算。
///
/// 返回 `(代码, Quote)` 列表；批量关联时由调用方校验请求标的是否完整。
pub fn parse_tencent(
    body: &str,
    day_start_epoch_ms: i64,
) -> Result<Vec<(String, Quote)>, SourceError> {
    Ok(parse_tencent_with_snapshot(body, day_start_epoch_ms)?
        .into_iter()
        .map(|(code, quote, _)| (code, quote))
        .collect())
}

/// 解析腾讯批量响应，并同时返回每个标的的盘口快照。
pub fn parse_tencent_with_snapshot(
    body: &str,
    day_start_epoch_ms: i64,
) -> Result<Vec<(String, Quote, QuoteSnapshot)>, SourceError> {
    let mut quotes = Vec::new();
    let mut saw_any = false;

    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        saw_any = true;
        quotes.push(parse_tencent_line(line, day_start_epoch_ms)?);
    }

    if !saw_any {
        return Err(SourceError::Parse("腾讯响应为空".into()));
    }

    Ok(quotes)
}

fn parse_tencent_line(
    line: &str,
    day_start_epoch_ms: i64,
) -> Result<(String, Quote, QuoteSnapshot), SourceError> {
    if !line.starts_with("v_") {
        return Err(SourceError::Parse(format!("非 v_ 行: {line:?}")));
    }

    let payload = quoted_payload(line)?;

    let fields: Vec<&str> = payload.split('~').collect();
    if fields.len() < MIN_TENCENT_FIELDS {
        return Err(SourceError::Parse(format!(
            "腾讯字段数不足: got {}, need at least {}",
            fields.len(),
            MIN_TENCENT_FIELDS
        )));
    }

    let code = fields[2].trim().to_string();
    if code.is_empty() {
        return Err(SourceError::Parse("腾讯响应缺少代码字段".into()));
    }

    let ts = parse_tencent_time(fields[30], day_start_epoch_ms)?;
    let amount =
        if fields.len() > EXACT_AMOUNT_FIELD && !fields[EXACT_AMOUNT_FIELD].trim().is_empty() {
            // 下标 57 是“万元”且精确到 4 位小数，乘以 10000 后就是整数元；
            // round 消除二进制浮点尾差（42827.2326 * 10000 = 428272326.00000006）。
            (parse_f64(fields[EXACT_AMOUNT_FIELD], "amount")? * 10_000.0).round()
        } else {
            parse_f64(fields[37], "amount")? * 10_000.0
        };

    let quote = Quote {
        ts: Some(ts),
        price: Some(parse_f64(fields[3], "price")?),
        open: Some(parse_f64(fields[5], "open")?),
        high: Some(parse_f64(fields[33], "high")?),
        low: Some(parse_f64(fields[34], "low")?),
        pre_close: Some(parse_f64(fields[4], "pre_close")?),
        volume: Some(parse_f64(fields[6], "volume")? * 100.0),
        amount: Some(amount),
        in_vol: Some(parse_f64(fields[8], "in_vol")? * 100.0),
        out_vol: Some(parse_f64(fields[7], "out_vol")? * 100.0),
    };

    let snapshot = QuoteSnapshot {
        ts: Some(ts),
        bids: parse_book_levels(&fields, 9, "买")?,
        asks: parse_book_levels(&fields, 19, "卖")?,
    };

    Ok((code, quote, snapshot))
}

fn parse_book_levels(fields: &[&str], start: usize, side: &str) -> Result<Vec<Level>, SourceError> {
    let mut levels = Vec::new();
    for level in 0..5 {
        let price_field = fields.get(start + level * 2).copied().unwrap_or("");
        let volume_field = fields.get(start + level * 2 + 1).copied().unwrap_or("");
        if price_field.trim().is_empty() || price_field.trim() == "-" {
            continue;
        }

        levels.push(Level {
            price: Some(parse_f64(price_field, &format!("{side}{}价格", level + 1))?),
            volume: Some(parse_f64(volume_field, &format!("{side}{}数量", level + 1))? * 100.0),
        });
    }
    Ok(levels)
}

/// 解析腾讯时间字段。
///
/// 真实格式 `YYYYMMDDHHMMSS`（东八区）直接换算；兼容 `HH:MM:SS` 和 `HHMMSS`，
/// 此时用 `day_start_epoch_ms` 合成当天时间戳。
fn parse_tencent_time(raw: &str, day_start_epoch_ms: i64) -> Result<i64, SourceError> {
    let raw = raw.trim();

    if raw.len() == 14 && raw.bytes().all(|b| b.is_ascii_digit()) {
        let year = parse_component(&raw[0..4], "时间年份")?;
        let month = parse_component(&raw[4..6], "时间月份")?;
        let day = parse_component(&raw[6..8], "时间日")?;
        let hour = parse_component(&raw[8..10], "时间小时")?;
        let minute = parse_component(&raw[10..12], "时间分钟")?;
        let second = parse_component(&raw[12..14], "时间秒")?;

        return cn_datetime_to_epoch_ms(
            year,
            month as u32,
            day as u32,
            hour as u32,
            minute as u32,
            second as u32,
        );
    }

    let (hour, minute, second) = if raw.len() == 8
        && raw.as_bytes().get(2) == Some(&b':')
        && raw.as_bytes().get(5) == Some(&b':')
    {
        (
            parse_component(&raw[0..2], "时间小时")?,
            parse_component(&raw[3..5], "时间分钟")?,
            parse_component(&raw[6..8], "时间秒")?,
        )
    } else if raw.len() == 6 && raw.bytes().all(|b| b.is_ascii_digit()) {
        (
            parse_component(&raw[0..2], "时间小时")?,
            parse_component(&raw[2..4], "时间分钟")?,
            parse_component(&raw[4..6], "时间秒")?,
        )
    } else {
        return Err(SourceError::Parse(format!("无法识别腾讯时间字段: {raw:?}")));
    };

    if hour > 23 || minute > 59 || second > 59 {
        return Err(SourceError::Parse(format!("非法腾讯时间: {raw}")));
    }

    Ok(day_start_epoch_ms
        + i64::from(hour) * 3_600_000
        + i64::from(minute) * 60_000
        + i64::from(second) * 1_000)
}

fn parse_component(s: &str, field: &str) -> Result<i32, SourceError> {
    s.parse::<i32>()
        .map_err(|_| SourceError::Parse(format!("{field}非法: {s}")))
}

/// 当前东八区零点（epoch 毫秒），供 `HH:MM:SS` 时间格式回退使用。
fn today_start_epoch_ms() -> i64 {
    let tz = FixedOffset::east_opt(CN_TZ_OFFSET_SECS).expect("+08:00 offset valid");
    let now = Utc::now().with_timezone(&tz);
    let midnight = now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .expect("midnight is valid");
    tz.from_local_datetime(&midnight)
        .single()
        .expect("midnight maps to exactly one timestamp")
        .timestamp_millis()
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
            return Err(SourceError::Parse(format!("腾讯响应重复代码: {code}")));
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
                SourceError::Unavailable(format!("腾讯响应缺少标的: {}", code_of(symbol)))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use market_protocol::v1::Market;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const DAY_START_560010: i64 = 1_787_846_400_000; // 2026-08-28 00:00:00 +08:00
    const FIXTURE_TS: i64 = 1_787_904_896_000; // 2026-08-28 16:14:56 +08:00

    fn a_symbol(code: &str) -> Symbol {
        crate::symbol::symbol(Market::A, code)
    }

    /// 构造一条最少 38 个字段的腾讯响应行。
    #[allow(clippy::too_many_arguments)]
    fn tencent_line(
        code: &str,
        price: &str,
        pre_close: &str,
        open: &str,
        volume_hand: &str,
        out_vol_hand: &str,
        in_vol_hand: &str,
        time: &str,
        high: &str,
        low: &str,
        amount_wan: &str,
    ) -> String {
        let mut fields = vec![String::new(); 38];
        fields[1] = "测试ETF".into();
        fields[2] = code.into();
        fields[3] = price.into();
        fields[4] = pre_close.into();
        fields[5] = open.into();
        fields[6] = volume_hand.into();
        fields[7] = out_vol_hand.into();
        fields[8] = in_vol_hand.into();
        fields[30] = time.into();
        fields[33] = high.into();
        fields[34] = low.into();
        fields[36] = volume_hand.into();
        fields[37] = amount_wan.into();
        format!("v_sh{code}=\"{}\";", fields.join("~"))
    }

    #[test]
    fn parses_real_560010_fixture_matching_market_protocol() {
        let bytes = include_bytes!("../../tests/fixtures/tencent_560010.gbk");
        let body = decode_gbk(bytes);
        let parsed = parse_tencent(&body, DAY_START_560010).expect("fixture parse");
        assert_eq!(parsed.len(), 1);

        let (code, quote) = &parsed[0];
        assert_eq!(code, "560010");
        assert_eq!(quote.ts, Some(FIXTURE_TS));
        assert_eq!(quote.price, Some(3.208));
        assert_eq!(quote.open, Some(3.211));
        assert_eq!(quote.high, Some(3.245));
        assert_eq!(quote.low, Some(3.204));
        assert_eq!(quote.pre_close, Some(3.220));
        assert_eq!(quote.volume, Some(132_886_000.0));
        assert_eq!(quote.amount, Some(428_272_326.0));
        assert_eq!(quote.in_vol, Some(69_090_700.0));
        assert_eq!(quote.out_vol, Some(63_795_300.0));
        assert_eq!(
            quote.in_vol.unwrap() + quote.out_vol.unwrap(),
            quote.volume.unwrap()
        );
    }

    #[test]
    fn parses_synthetic_line_with_unit_conversions_and_hhmmss() {
        let body = tencent_line(
            "560010", "3.208", "3.220", "3.211", "1328860", "637953", "690907", "16:14:56",
            "3.245", "3.204", "42827",
        );
        let parsed = parse_tencent(&body, DAY_START_560010).unwrap();
        let (code, quote) = &parsed[0];
        assert_eq!(code, "560010");
        assert_eq!(quote.ts, Some(FIXTURE_TS));
        assert_eq!(quote.volume, Some(132_886_000.0));
        assert_eq!(quote.in_vol, Some(69_090_700.0));
        assert_eq!(quote.out_vol, Some(63_795_300.0));
        assert_eq!(quote.amount, Some(428_270_000.0)); // 38 字段回退到展示值 42827 万
    }

    #[test]
    fn parses_multiple_lines_in_one_batch() {
        let body = format!(
            "{}\n{}",
            tencent_line(
                "560010", "3.208", "3.220", "3.211", "1328860", "637953", "690907", "16:14:56",
                "3.245", "3.204", "42827"
            ),
            tencent_line(
                "000001", "10.50", "10.00", "10.10", "100", "60", "40", "09:30:00", "10.60",
                "9.90", "1234"
            ),
        );
        let parsed = parse_tencent(&body, DAY_START_560010).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, "560010");
        assert_eq!(parsed[1].0, "000001");
        assert_eq!(parsed[1].1.price, Some(10.50));
    }

    #[test]
    fn empty_response_is_parse_error() {
        assert!(matches!(
            parse_tencent("", DAY_START_560010),
            Err(SourceError::Parse(_))
        ));
        assert!(matches!(
            parse_tencent("   \n  \n", DAY_START_560010),
            Err(SourceError::Parse(_))
        ));
    }

    #[test]
    fn non_v_line_is_parse_error() {
        assert!(matches!(
            parse_tencent("hello", DAY_START_560010),
            Err(SourceError::Parse(_))
        ));
        assert!(matches!(
            parse_tencent("v_sh560010=\"1~测试~560010~3.2~...\"", DAY_START_560010),
            Err(SourceError::Parse(_))
        ));
    }

    #[test]
    fn too_few_fields_is_parse_error() {
        let body = "v_sh560010=\"1~测试~560010~3.208~3.220~3.211\";";
        assert!(matches!(
            parse_tencent(body, DAY_START_560010),
            Err(SourceError::Parse(_))
        ));
    }

    #[test]
    fn invalid_numeric_field_is_parse_error() {
        let body = tencent_line(
            "560010", "abc", "3.220", "3.211", "1328860", "637953", "690907", "16:14:56", "3.245",
            "3.204", "42827",
        );
        assert!(matches!(
            parse_tencent(&body, DAY_START_560010),
            Err(SourceError::Parse(_))
        ));
    }

    #[test]
    fn empty_or_dash_price_parses_as_zero() {
        for price in ["", "-"] {
            let body = tencent_line(
                "560010", price, "3.220", "3.211", "0", "0", "0", "16:14:56", "3.245", "3.204",
                "42827",
            );
            let (_, quote) = parse_tencent(&body, DAY_START_560010).unwrap().remove(0);
            assert_eq!(quote.price, Some(0.0));
            assert_eq!(quote.volume, Some(0.0)); // 停牌 / 无成交
        }
    }

    #[test]
    fn decode_gbk_replaces_bad_bytes_with_fffd() {
        let good = "v_sh560010=\"1~测试~560010\";";
        let mut bytes = good.as_bytes().to_vec();
        // 把一个合法 GBK 中文字节改成非法字节，解码后应出现 U+FFFD。
        bytes[18] = 0xFF;
        let body = decode_gbk(&bytes);
        assert!(body.contains('\u{FFFD}'));

        // 若坏字节落在数值字段，解析应报 Parse，而不是静默产出错误数值。
        let bad_numeric = b"v_sh560010=\"1~name~560010~3.2\xff8~3.220~3.211~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~0~00:00:00~0~0~3.245~3.204~0~0~0\";";
        assert!(matches!(
            parse_tencent(&decode_gbk(bad_numeric), DAY_START_560010),
            Err(SourceError::Parse(_))
        ));
    }

    #[test]
    fn prefix_mapping_sh_for_6_and_5_sz_otherwise() {
        assert_eq!(tencent_code("560010"), "sh560010");
        assert_eq!(tencent_code("600000"), "sh600000");
        assert_eq!(tencent_code("000001"), "sz000001");
        assert_eq!(tencent_code("300001"), "sz300001");
    }

    #[test]
    fn build_url_joins_prefixed_codes() {
        let symbols = [a_symbol("560010"), a_symbol("000001")];
        assert_eq!(
            build_url("https://qt.gtimg.cn", &symbols),
            "https://qt.gtimg.cn/q=sh560010,sz000001"
        );
        assert_eq!(
            build_url("https://qt.gtimg.cn/", &symbols),
            "https://qt.gtimg.cn/q=sh560010,sz000001"
        );
    }

    #[tokio::test]
    async fn fetch_quotes_returns_empty_for_empty_symbols_without_request() {
        let mock = MockServer::start().await;
        let source = TencentSource::new(mock.uri());
        let quotes = source.fetch_quotes(&[]).await.unwrap();
        assert!(quotes.is_empty());
        // 没有 mount 任何 mock：如果发了请求会 404，但这里应直接短路。
    }

    #[tokio::test]
    async fn fetch_quotes_batch_missing_symbol_is_unavailable() {
        let mock = MockServer::start().await;
        let body = format!(
            "{}\n{}",
            tencent_line(
                "560010",
                "3.208",
                "3.220",
                "3.211",
                "1328860",
                "637953",
                "690907",
                "20260828161456",
                "3.245",
                "3.204",
                "42827"
            ),
            tencent_line(
                "000001",
                "10.50",
                "10.00",
                "10.10",
                "100",
                "60",
                "40",
                "20260828093000",
                "10.60",
                "9.90",
                "1234"
            ),
        );

        Mock::given(method("GET"))
            .and(path("/q=sh560010,sz999999,sz000001"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/plain"))
            .expect(1)
            .mount(&mock)
            .await;

        let source = TencentSource::new(mock.uri());
        let symbols = [a_symbol("560010"), a_symbol("999999"), a_symbol("000001")];
        let err = source
            .fetch_quotes(&symbols)
            .await
            .expect_err("partial batch must be unavailable");
        assert!(matches!(err, SourceError::Unavailable(_)));
        mock.verify().await;
    }

    #[test]
    fn duplicate_response_code_is_parse_error() {
        let line = tencent_line(
            "560010",
            "3.208",
            "3.220",
            "3.211",
            "100",
            "60",
            "40",
            "20260828161456",
            "3.245",
            "3.204",
            "42827",
        );
        let body = format!("{line}\n{line}");
        let parsed = parse_tencent_with_snapshot(&body, DAY_START_560010).unwrap();
        assert!(matches!(
            correlate_quote_data(&[a_symbol("560010")], parsed),
            Err(SourceError::Parse(_))
        ));
    }

    #[test]
    fn response_order_is_correlated_to_request_order() {
        let first = tencent_line(
            "560010",
            "3.208",
            "3.220",
            "3.211",
            "100",
            "60",
            "40",
            "20260828161456",
            "3.245",
            "3.204",
            "42827",
        );
        let second = tencent_line(
            "000001",
            "10.50",
            "10.00",
            "10.10",
            "100",
            "60",
            "40",
            "20260828093000",
            "10.60",
            "9.90",
            "1234",
        );
        let mock_symbols = [a_symbol("560010"), a_symbol("000001")];
        let parsed =
            parse_tencent_with_snapshot(&format!("{second}\n{first}"), DAY_START_560010).unwrap();
        let data = correlate_quote_data(&mock_symbols, parsed).unwrap();
        assert_eq!(data[0].quote.price, Some(3.208));
        assert_eq!(data[1].quote.price, Some(10.50));
    }

    #[tokio::test]
    async fn fetch_quotes_http_500_maps_to_transport() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/q=sh560010"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&mock)
            .await;

        let source = TencentSource::new(mock.uri());
        let err = source
            .fetch_quotes(&[a_symbol("560010")])
            .await
            .expect_err("500 should be transport error");
        assert!(matches!(err, SourceError::Transport(_)));
    }

    #[tokio::test]
    async fn fetch_quotes_timeout_maps_to_transport() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/q=sh560010"))
            .respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(2)))
            .mount(&mock)
            .await;

        let client = Client::builder()
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        let source = TencentSource::with_client(client, mock.uri());
        let err = source
            .fetch_quotes(&[a_symbol("560010")])
            .await
            .expect_err("timeout should be transport error");
        assert!(matches!(err, SourceError::Transport(_)));
    }

    #[test]
    fn full_datetime_field_wins_over_day_start() {
        let body = tencent_line(
            "560010",
            "3.208",
            "3.220",
            "3.211",
            "1328860",
            "637953",
            "690907",
            "20260828161456",
            "3.245",
            "3.204",
            "42827",
        );
        let (_, quote) = parse_tencent(&body, 0).unwrap().remove(0);
        assert_eq!(quote.ts, Some(FIXTURE_TS));
    }
}
