---
hide:
  - navigation
---

[← 返回 Rust 接口目录](../index.md?lang=rust){ .interface-detail-back }

# EX 历史分时

## 作用

读取扩展商品指定日期的分时。

## 示例

在 `Cargo.toml` 中启用 `etdx = { version = "=3.3.8", features = ["ex"] }`。示例函数接收调用方已配置的 EX 客户端。使用结束后调用方应关闭客户端。

客户端的服务器地址与连接步骤见 [连接配置](ex-connection.md)。 证券身份应取自同一服务器的市场和代码。[查看 EX 商品目录](ex-info.md)。

```rust
use etdx::{OperationOptions, Result, TradingDate};
use etdx::ex::{ExClient, ExInstrumentId, HistoryMinutesQuery};

fn query(client: &ExClient, id: ExInstrumentId) -> Result<()> {
    let options = OperationOptions::default();
    let result = client.history_minutes(&HistoryMinutesQuery::new(id, TradingDate::new(2025, 1, 2)?)?, &options)?;
    println!("返回 {} 条", result.len());
    Ok(())
}
```

## 参数

构造函数接收商品身份和交易日期。`options` 是本次操作选项，示例使用默认值。

`HistoryMinutesQuery` 接收证券身份和交易日。要切换日期，可使用 `with_date`。

## 返回

返回 `Vec<Minute>`。请求或参数错误通过 `Result` 返回。

每条记录可通过 `time()`、`price()`、`avg_price()`、`volume()` 读取时间和行情。查询中的交易日使用目标市场的日期。

[查看方法与类型](https://hony1233.github.io/Easy-tdxquant/rust-api/3.3.8/etdx/ex/struct.ExClient.html#method.history_minutes)
