//! 交易时段调度：交易时段内按 poll_interval 触发，非交易时段长 sleep 待机。
//!
//! `in_trading_hours` 是纯函数，注入时钟可测。

use crate::config::TradingHours;
use chrono::{Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, Utc, Weekday};

/// A 股调度固定使用东八区，避免部署机系统时区影响交易时段判断。
const CN_TZ_OFFSET_SECS: i32 = 8 * 3600;

/// 主循环单次迭代的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopAction {
    /// 在交易时段执行一次行情 cycle。
    RunCycle,
    /// 执行收盘相关任务；布尔值表示该任务是否尚未成功完成。
    Close {
        day: NaiveDate,
        finalize_due: bool,
        retention_due: bool,
    },
    /// 等待到下一个交易时段。
    WaitUntil(NaiveDateTime),
}

/// 主循环的日任务状态。
#[derive(Debug, Default)]
pub struct TradingSession {
    last_finalize_day: Option<NaiveDate>,
    last_retention_day: Option<NaiveDate>,
}

impl TradingSession {
    /// 根据注入的当前时间决定主循环下一步动作。
    pub fn next_action(
        &self,
        now: NaiveDateTime,
        hours: &TradingHours,
        holidays: &[NaiveDate],
    ) -> LoopAction {
        if in_trading_hours(now, hours, holidays) {
            return LoopAction::RunCycle;
        }
        if !end_of_day_due(now, hours, holidays) {
            return LoopAction::WaitUntil(next_trading_start(now, hours, holidays));
        }

        let day = now.date();
        let finalize_due = self.last_finalize_day != Some(day);
        let retention_due = self.last_retention_day != Some(day);
        if finalize_due || retention_due {
            return LoopAction::Close {
                day,
                finalize_due,
                retention_due,
            };
        }
        LoopAction::WaitUntil(next_trading_start(now, hours, holidays))
    }

    /// 返回指定交易日是否还有失败或未执行的收盘任务。
    pub fn close_tasks_pending(&self, day: NaiveDate) -> bool {
        self.last_finalize_day != Some(day) || self.last_retention_day != Some(day)
    }

    /// 仅在 finalize 成功后调用；失败时不要调用，以便下一轮重试。
    pub fn mark_finalize_success(&mut self, day: NaiveDate) {
        self.last_finalize_day = Some(day);
    }

    /// 仅在 retention 成功后调用；失败时不要调用，以便下一轮重试。
    pub fn mark_retention_success(&mut self, day: NaiveDate) {
        self.last_retention_day = Some(day);
    }
}

/// 当前东八区本地时间（naive）。
pub fn cn_now() -> NaiveDateTime {
    let tz = FixedOffset::east_opt(CN_TZ_OFFSET_SECS).expect("+08:00 offset valid");
    Utc::now().with_timezone(&tz).naive_local()
}

/// 判断 `now`（东八区本地 naive 时间）是否处于交易时段。
///
/// 周末和 `holidays` 配置的日期直接排除；时段边界为左闭右开：
/// 09:30 属于交易，11:30/15:00 不属于。
pub fn in_trading_hours(now: NaiveDateTime, hours: &TradingHours, holidays: &[NaiveDate]) -> bool {
    if !is_trading_day(now.date(), holidays) {
        return false;
    }

    let time = now.time();
    (time >= hours.morning_open && time < hours.morning_close)
        || (time >= hours.afternoon_open && time < hours.afternoon_close)
}

/// 是否交易日：非周末且不在 holidays 列表中。
pub fn is_trading_day(date: NaiveDate, holidays: &[NaiveDate]) -> bool {
    if matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
        return false;
    }
    !holidays.contains(&date)
}

/// 判断交易日收盘任务是否到期。
///
/// 午休和下午开盘前都不应 finalize；只有交易日到达下午收盘边界后才到期。
pub fn end_of_day_due(now: NaiveDateTime, hours: &TradingHours, holidays: &[NaiveDate]) -> bool {
    is_trading_day(now.date(), holidays) && now.time() >= hours.afternoon_close
}

/// 下一个交易时段起点。若当前在交易时段内，返回下一个非交易时段的起点（即下午开盘或次日）。
pub fn next_trading_start(
    now: NaiveDateTime,
    hours: &TradingHours,
    holidays: &[NaiveDate],
) -> NaiveDateTime {
    let today = now.date();
    if is_trading_day(today, holidays) {
        if now.time() < hours.morning_open {
            return today.and_time(hours.morning_open);
        }
        if now.time() < hours.afternoon_open {
            return today.and_time(hours.afternoon_open);
        }
    }

    let mut day = today;
    loop {
        day += Duration::days(1);
        if is_trading_day(day, holidays) {
            return day.and_time(hours.morning_open);
        }
    }
}

/// 非交易时段待机的单段最长休眠：分段回到主循环顶部，以重查配置/重算下一步动作。
pub const IDLE_WAIT_SEGMENT: std::time::Duration = std::time::Duration::from_secs(30);

/// 本次待机应休眠的时长：距下一交易起点不超过一段时睡剩余时间；
/// 已到期/时钟回拨（`next <= now`）回退一段，避免忙等。
pub fn idle_wait_duration(next: NaiveDateTime, now: NaiveDateTime) -> std::time::Duration {
    match (next - now).to_std() {
        Ok(wait) if !wait.is_zero() => wait.min(IDLE_WAIT_SEGMENT),
        _ => IDLE_WAIT_SEGMENT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveTime;

    fn dt(date: &str, time: &str) -> NaiveDateTime {
        NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .unwrap()
            .and_time(NaiveTime::parse_from_str(time, "%H:%M:%S").unwrap())
    }

    fn hours() -> TradingHours {
        TradingHours::default()
    }

    #[test]
    fn trading_hours_boundaries() {
        let h = hours();
        assert!(in_trading_hours(dt("2026-08-28", "09:30:00"), &h, &[]));
        assert!(!in_trading_hours(dt("2026-08-28", "11:30:00"), &h, &[]));
        assert!(in_trading_hours(dt("2026-08-28", "13:00:00"), &h, &[]));
        assert!(!in_trading_hours(dt("2026-08-28", "15:00:00"), &h, &[]));
        assert!(!in_trading_hours(dt("2026-08-28", "12:00:00"), &h, &[]));
    }

    #[test]
    fn end_of_day_is_only_due_after_afternoon_close() {
        let h = hours();
        assert!(!end_of_day_due(dt("2026-08-28", "11:30:00"), &h, &[]));
        assert!(!end_of_day_due(dt("2026-08-28", "12:00:00"), &h, &[]));
        assert!(!end_of_day_due(dt("2026-08-28", "13:00:00"), &h, &[]));
        assert!(end_of_day_due(dt("2026-08-28", "15:00:00"), &h, &[]));
        assert!(!end_of_day_due(dt("2026-08-29", "15:00:00"), &h, &[]));
    }

    #[test]
    fn weekends_and_holidays_excluded() {
        let h = hours();
        // 2026-08-29 是周六。
        assert!(!in_trading_hours(dt("2026-08-29", "10:00:00"), &h, &[]));
        let holiday = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
        assert!(!in_trading_hours(
            dt("2026-10-01", "10:00:00"),
            &h,
            &[holiday]
        ));
        assert!(in_trading_hours(
            dt("2026-10-02", "10:00:00"),
            &h,
            &[holiday]
        ));
    }

    #[test]
    fn next_trading_start_after_close_skips_weekend() {
        let h = hours();
        // 2026-08-28 周五 15:00 后 -> 下周一 09:30。
        let next = next_trading_start(dt("2026-08-28", "15:00:01"), &h, &[]);
        assert_eq!(next, dt("2026-08-31", "09:30:00"));
        // 中午休市 -> 当天下午开盘。
        assert_eq!(
            next_trading_start(dt("2026-08-28", "11:31:00"), &h, &[]),
            dt("2026-08-28", "13:00:00")
        );
    }
}
