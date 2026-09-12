use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use market_protocol::v1::{Market, Period, Quote};
use stock_a_spider::kline::KlineAggregator;
use stock_a_spider::scheduler::{LoopAction, TradingSession};

fn dt(date: &str, time: &str) -> NaiveDateTime {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .unwrap()
        .and_time(NaiveTime::parse_from_str(time, "%H:%M:%S").unwrap())
}

fn quote(ts: i64, price: f64) -> Quote {
    Quote {
        ts: Some(ts),
        price: Some(price),
        open: Some(price),
        high: Some(price),
        low: Some(price),
        pre_close: Some(price),
        volume: Some(price * 100.0),
        amount: Some(price * 1_000.0),
        in_vol: None,
        out_vol: None,
    }
}

const DAY_START: i64 = 1_787_846_400_000; // 2026-08-28 00:00:00 +08:00
const NINE_THIRTY: i64 = DAY_START + 9 * 3_600_000 + 30 * 60_000;

#[test]
fn lunch_waits_and_afternoon_resumes_without_finalize() {
    let hours = stock_a_spider::config::TradingHours::default();
    let holidays = [];
    let session = TradingSession::default();
    let symbol = stock_a_spider::symbol::symbol(Market::A, "560010");
    let mut aggregator = KlineAggregator::new(vec![Period::D1]);

    aggregator.feed(&symbol, &quote(NINE_THIRTY, 10.0));
    assert_eq!(
        session.next_action(dt("2026-08-28", "11:30:00"), &hours, &holidays),
        LoopAction::WaitUntil(dt("2026-08-28", "13:00:00"))
    );

    // 午休不调用 finalize，下午样本仍更新同一根日线。
    aggregator.feed(
        &symbol,
        &quote(NINE_THIRTY + 3 * 3_600_000 + 30 * 60_000, 11.0),
    );
    assert_eq!(
        session.next_action(dt("2026-08-28", "13:00:00"), &hours, &holidays),
        LoopAction::RunCycle
    );
    let active = aggregator.active_klines_for_symbol(&symbol);
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].close, Some(11.0));

    assert_eq!(
        session.next_action(dt("2026-08-28", "15:00:00"), &hours, &holidays),
        LoopAction::Close {
            day: NaiveDate::from_ymd_opt(2026, 8, 28).unwrap(),
            finalize_due: true,
            retention_due: true,
        }
    );
    let finalized = aggregator.finalize_day(DAY_START);
    assert_eq!(finalized.len(), 1);
    assert_eq!(finalized[0].close, Some(11.0));
}

#[test]
fn failed_close_tasks_remain_due_until_success() {
    let hours = stock_a_spider::config::TradingHours::default();
    let holidays = [];
    let day = NaiveDate::from_ymd_opt(2026, 8, 28).unwrap();
    let mut session = TradingSession::default();

    assert!(matches!(
        session.next_action(dt("2026-08-28", "15:01:00"), &hours, &holidays),
        LoopAction::Close {
            finalize_due: true,
            retention_due: true,
            ..
        }
    ));
    // 模拟 finalize 失败：不记录成功，下一次仍必须 retry。
    assert!(matches!(
        session.next_action(dt("2026-08-28", "15:02:00"), &hours, &holidays),
        LoopAction::Close {
            finalize_due: true,
            retention_due: true,
            ..
        }
    ));

    session.mark_finalize_success(day);
    assert_eq!(
        session.next_action(dt("2026-08-28", "15:03:00"), &hours, &holidays),
        LoopAction::Close {
            day,
            finalize_due: false,
            retention_due: true,
        }
    );
    // 模拟 retention 失败：不记录成功，仍然 retry，且不会重复 finalize。
    assert_eq!(
        session.next_action(dt("2026-08-28", "15:04:00"), &hours, &holidays),
        LoopAction::Close {
            day,
            finalize_due: false,
            retention_due: true,
        }
    );

    session.mark_retention_success(day);
    assert_eq!(
        session.next_action(dt("2026-08-28", "15:05:00"), &hours, &holidays),
        LoopAction::WaitUntil(dt("2026-08-31", "09:30:00"))
    );
}

#[test]
fn weekend_and_holiday_skip_close_tasks() {
    let hours = stock_a_spider::config::TradingHours::default();
    let holiday = NaiveDate::from_ymd_opt(2026, 8, 31).unwrap();
    let session = TradingSession::default();

    assert_eq!(
        session.next_action(dt("2026-08-29", "15:01:00"), &hours, &[holiday]),
        LoopAction::WaitUntil(dt("2026-09-01", "09:30:00"))
    );
    assert_eq!(
        session.next_action(dt("2026-08-28", "15:01:00"), &hours, &[holiday]),
        LoopAction::Close {
            day: NaiveDate::from_ymd_opt(2026, 8, 28).unwrap(),
            finalize_due: true,
            retention_due: true,
        }
    );
}
