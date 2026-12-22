---
hide:
  - navigation
---

[← 返回接口目录](../index.md){ .interface-detail-back }

# MAC-EX 并发批量扩展市场K线

并发批量获取多个扩展市场品种的 K 线数据，每个工作线程使用独立连接并按主机轮询分配。

| 客户端 | 端口 | 协议 / 实现 | 返回类型 |
| --- | --- | --- | --- |
| MacExClient | 7727 | 0x122E / ThreadPoolExecutor | `dict[tuple[int, str], list[MacBar]]` |

## 调用签名

```text
MacExClient.goods_kline_batch(items: Iterable[tuple[int, str]], *, period: Period=Period.DAILY, start: int=0, count: int=800, adjust: Adjust=Adjust.NONE, max_workers: int=4, hosts: list[str] | None=None) -> dict[tuple[int, str], list[MacBar]]
```

## 参数

| 参数 | 类型 | 默认值 | 含义 |
| --- | --- | --- | --- |
| `items` | `Iterable[tuple[int, str]]` | 必填 | 待获取的 `(market, code)` 序列；`market` 为扩展市场号，`code` 为服务器代码；重复项按最后一次结果保留。 |
| `period` | `Period` | `Period.DAILY` | K 线周期，与 `goods_kline` 相同。 |
| `start` | `int` | `0` | 记录起始偏移，按请求值原样传给每个 `goods_kline` 调用。 |
| `count` | `int` | `800` | 单标的请求条数。 |
| `adjust` | `Adjust` | `Adjust.NONE` | 复权方式：`Adjust.NONE`、`Adjust.QFQ` 或 `Adjust.HFQ`。 |
| `max_workers` | `int` | `4` | 最大并发工作线程数与连接数，必须 `>= 1`；`1` 时复用当前客户端串行执行。 |
| `hosts` | `list[str] \| None` | `None` | 自定义主机池；`None` 时按当前客户端的 `_ordered_hosts()` 轮转，空主机池回退 `MAC_EX_HOSTS`。 |

## 使用示例

```python
from etdx.ex import MacExClient
from etdx.ex.mac_commands import Adjust, Period

with MacExClient() as client:
    result = client.goods_kline_batch(
        [(47, "IFL0"), (47, "ICL0"), (30, "RBL8")],
        period=Period.DAILY,
        count=100,
        adjust=Adjust.NONE,
        max_workers=2,
    )
    print(result[(47, "IFL0")])
```

## 分页、单位与限制

每个工作线程在独立 `MacExClient` 连接上调用 `goods_kline`，一个 `items` 中的标的对应一次底层 0x122E 请求，本方法本身不自动翻页。工作线程按 `worker_idx % len(host_pool)` 轮转主机池，因此多个连接可分摊到不同主机。`max_workers` 小于 1 时抛出 `ValueError`；空 `items` 直接返回空字典。返回字典按输入 `items` 顺序排列键，底层连接异常按原异常抛出，不吞错或降级为空列表。

价格、成交量、金额单位与 `goods_kline` / `MacBar` 完全一致；每个品种的 K 线模型字段见 [扩展市场K线](macex-goods_kline.md)。

## 返回字段

返回 `dict[tuple[int, str], list[MacBar]]`：键为输入的 `(market, code)`，值为对应 `goods_kline` 返回的 K 线列表（`list[MacBar]`）。

### MacBar

| 字段 | Python 类型 | 含义与口径 |
| --- | --- | --- |
| `datetime` | `datetime` | 服务器日期时间，无时区。 |
| `open` | `float` | 开盘/周期起值。 |
| `high` | `float` | 区间最高值。 |
| `low` | `float` | 区间最低值。 |
| `close` | `float` | 最新/周期结束值。 |
| `vol` | `float` | 服务端数量原值。 |
| `amount` | `float` | 服务端金额字段。 |
| `float_shares` | `float` | 协议流通量字段，保持原值。 |


## 来源与相关文档

实现依据 `src/etdx/ex/mac_client.py` 的 `MacExClient.goods_kline_batch`（上游 PR #36）；本页未标注实测的主机/品种覆盖不作线上成功承诺。

- [扩展市场K线](macex-goods_kline.md)
- [完整接口索引](README.md)
- [主机能力与通道概览](../EXTENDED_MARKET.md)
