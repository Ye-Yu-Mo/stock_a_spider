//! 协议 `v1::Symbol`/`Market`/`Period` 的本地工具，收敛唯一转换点。
//!
//! prost 生成的 `Symbol` 字段是 `Option<i32>`/`Option<String>`，直接构造冗长且易错
//! （`Market::A as i32` 散落各处）；这里提供唯一构造点 [`symbol`] 和字段访问器，
//! 以及市场/周期与表内稳定字符串的双向映射（供 config 与 db 共用）。

use market_protocol::v1::{Market, Period, Symbol};

/// 构造一个 `v1::Symbol`。market 由调用方保证是有效枚举（config 已校验）。
pub fn symbol(market: Market, code: impl Into<String>) -> Symbol {
    Symbol {
        market: Some(market as i32),
        code: Some(code.into()),
    }
}

/// 从 `Symbol` 提取市场枚举；字段缺失或非法回退 `Unspecified`。
pub fn market_of(symbol: &Symbol) -> Market {
    symbol
        .market
        .and_then(|v| Market::try_from(v).ok())
        .unwrap_or(Market::Unspecified)
}

/// 从 `Symbol` 提取代码；字段缺失回退空串。
pub fn code_of(symbol: &Symbol) -> &str {
    symbol.code.as_deref().unwrap_or("")
}

/// 市场转表内/配置稳定字符串。
pub fn market_to_str(market: Market) -> &'static str {
    match market {
        Market::Unspecified => "UNSPECIFIED",
        Market::A => "A",
        Market::Tw => "Tw",
        Market::Crypto => "Crypto",
    }
}

/// 字符串转市场；`Unspecified` 不作为合法输入。
pub fn market_from_str(s: &str) -> Result<Market, String> {
    match s {
        "A" => Ok(Market::A),
        "Tw" => Ok(Market::Tw),
        "Crypto" => Ok(Market::Crypto),
        other => Err(format!("未知市场: {other}")),
    }
}

/// 周期转表内/配置稳定字符串。
pub fn period_to_str(period: Period) -> &'static str {
    match period {
        Period::Unspecified => "UNSPECIFIED",
        Period::M1 => "1m",
        Period::M5 => "5m",
        Period::M15 => "15m",
        Period::M30 => "30m",
        Period::M60 => "60m",
        Period::D1 => "1d",
        Period::W1 => "1w",
        Period::Month1 => "1M",
    }
}

/// 字符串转周期；`Unspecified` 不作为合法输入。
pub fn period_from_str(s: &str) -> Result<Period, String> {
    match s {
        "1m" => Ok(Period::M1),
        "5m" => Ok(Period::M5),
        "15m" => Ok(Period::M15),
        "30m" => Ok(Period::M30),
        "60m" => Ok(Period::M60),
        "1d" => Ok(Period::D1),
        "1w" => Ok(Period::W1),
        "1M" => Ok(Period::Month1),
        other => Err(format!("未知周期: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_round_trips_market_and_code() {
        let s = symbol(Market::A, "560010");
        assert_eq!(market_of(&s), Market::A);
        assert_eq!(code_of(&s), "560010");
    }

    #[test]
    fn period_strings_round_trip() {
        for (period, text) in [
            (Period::M1, "1m"),
            (Period::M5, "5m"),
            (Period::M15, "15m"),
            (Period::M30, "30m"),
            (Period::M60, "60m"),
            (Period::D1, "1d"),
            (Period::W1, "1w"),
            (Period::Month1, "1M"),
        ] {
            assert_eq!(period_to_str(period), text);
            assert_eq!(period_from_str(text).unwrap(), period);
        }
    }

    #[test]
    fn market_strings_round_trip() {
        for market in [Market::A, Market::Tw, Market::Crypto] {
            assert_eq!(market_from_str(market_to_str(market)).unwrap(), market);
        }
    }
}
