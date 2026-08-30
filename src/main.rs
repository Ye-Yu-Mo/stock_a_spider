//! `stock_a_spider` 二进制入口（骨架）。
//!
//! M1 已实现行情源抽象与腾讯主源；M2 已加入新浪/东财 failover 链与健康观测。
//! M3 将接入实时落库 + 协议推送。
//! 完整设计见 [`PLAN.md`](./PLAN.md)。

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    println!("stock_a_spider 骨架 —— M2 failover 链已就绪。");
}
