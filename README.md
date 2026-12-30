<h1 align="center">easy-tdxquant</h1>

<p align="center">
  <strong>面向通达信行情与资料数据的本地量化数据工具：Python、Rust、CLI、HTTP 网关、MCP 与 Linux 控制台共用同一套 Rust 核心</strong>
</p>

<p align="center">
  <a href="https://hony1233.github.io/Easy-tdxquant/"><strong>接口目录</strong></a>
  ·
  <a href="https://github.com/HONY1233/Easy-tdxquant">GitHub</a>
  ·
  <a href="https://pypi.org/project/easy-tdxquant/">PyPI</a>
</p>

<p align="center">
  <a href="https://github.com/HONY1233/Easy-tdxquant/actions/workflows/ci.yml"><img alt="构建状态" src="https://img.shields.io/github/actions/workflow/status/HONY1233/Easy-tdxquant/ci.yml?branch=main&amp;label=%E6%A3%80%E6%9F%A5"></a>
  <a href="https://pypi.org/project/easy-tdxquant/"><img alt="PyPI easy-tdxquant" src="https://img.shields.io/pypi/v/easy-tdxquant?label=PyPI&amp;color=0969da"></a>
  <a href="https://hony1233.github.io/Easy-tdxquant/"><img alt="文档站" src="https://img.shields.io/github/actions/workflow/status/HONY1233/Easy-tdxquant/pages.yml?branch=main&amp;label=%E6%96%87%E6%A1%A3"></a>
  <img alt="Python 3.10+" src="https://img.shields.io/badge/Python-3.10%2B-3776AB?logo=python&amp;logoColor=white">
  <a href="./LICENSE"><img alt="非商业学习与数据研究许可" src="https://img.shields.io/badge/%E8%AE%B8%E5%8F%AF-%E9%9D%9E%E5%95%86%E4%B8%9A%E5%AD%A6%E4%B9%A0%E4%B8%8E%E6%95%B0%E6%8D%AE%E7%A0%94%E7%A9%B6-6f42c1"></a>
</p>

<a href="https://hony1233.github.io/Easy-tdxquant/">
  <img alt="easy-tdxquant 接口目录预览" src=".github/assets/etdx-readme-banner-v3.3.8.png">
</a>

easy-tdxquant 是一套本地化的通达信行情与数据工具。协议解析、连接池、缓存和运行时由 Rust 实现，向上提供 Python API、Rust SDK、命令行工具、HTTP/WebSocket 网关、MCP 服务、Android 客户端以及 Linux 本地控制台。行情、F10 资料、资讯、采集、检索和决策辅助都在本机完成，不依赖远程后台。

当前版本：**v3.3.8**。分发包名为 `easy-tdxquant`，Python 导入名为 `etdx`。

> 本项目仅供个人学习、数据接口与格式研究及非商业用途使用。禁止将本项目、衍生作品或通过本项目获取的数据用于商业活动、付费服务、生产服务、转售、营利性数据服务、自动化交易服务，或违反适用法律法规、交易所规则、第三方服务协议及他人权益的用途。使用者对第三方服务、获取的数据及相关后果自行负责。完整条款以 [LICENSE](LICENSE) 为准。
>
> 本项目不提供券商交易或下单通道；本地控制台中的规则诊断、研判、回放和纸面组合均为本地只读研究工具。

## 交付形态

| 形态 | 说明 | 入口 |
| --- | --- | --- |
| Python 包 | `easy-tdxquant`，导入名 `etdx`；同步 API 与模块化 Helper | [安装](#安装) |
| Rust SDK 与原生工具 | `etdx`、`etdx-http`、`etdx-mcp` 等二进制 | [Rust SDK 文档](docs/rust-sdk/index.md) |
| Linux 本地控制台 | 单文件前端嵌入 `etdx-console`，本地 SQLite 持久化与浏览器访问 | [本地控制台](docs/CONSOLE.md) |
| 跨语言网关 | HTTP JSON、WebSocket RPC 与实时行情订阅 | [HTTP / WebSocket 网关](docs/HTTP_GATEWAY.md) |
| MCP 工具服务 | stdio 方式向 MCP 客户端提供行情、F10 与本地数据能力 | [MCP 文档](docs/MCP.md) |
| Android 客户端 | 原生 APK，内嵌 Rust 核心直连行情与 F10 主站 | [Android 文档](docs/ANDROID.md) |

## 主要能力

### 行情与数据

- A 股代码表、市场统计、批量行情快照、完整五档与旧版批量行情
- 分钟、日、周、月、季、年 K 线，自动分页，前/后复权与定点复权
- 当日分时、指定日期历史分时、近期历史分时、分时副图与小走势图
- 当日与历史成交明细、09:25 正式撮合、集合竞价过程快照
- 股本变迁（GBBQ）、本地复权系数、财务基础信息、特殊品种涨跌停限制
- 服务器文件读取、整文件下载、统计文件解析
- 扩展行情（EX）、MAC / MAC-EX、场外基金网络查询与离线行情文件
- 短线指标、常用榜单、股票信息汇总与题材概念等 Helper 组合

### F10 与资料数据

- 公司概况、主营构成、财务报表、财务诊断、个股总评、盈利预测与估值
- 股东增减持、分红融资、增发获配、沪深股通持仓与资本运作治理
- 热点题材、题材内对比、市场/行业排名、涨跌停列表与连板天梯
- 公司资讯、研报、公告、路演、商品/市场新闻与 84 个资讯频道
- 按记录 ID 读取详情正文，也支持通用 Entry 高级调用

### 本地控制台

Linux 本地控制台是一个只监听回环地址的单进程服务，前端页面与静态资源全部嵌入二进制，数据保存在 `--db` 指定的 SQLite 文件中。启动后在浏览器打开终端打印的地址即可使用。

主要页面与功能：

| 页面 | 能力 | 文档 |
| --- | --- | --- |
| 首页 / 设置 | 数据集健康与阶段门控、LLM 增强设置、备份恢复、自检与修复 | [本地控制台](docs/CONSOLE.md) |
| 采集 | 任务编排、调度、运行记录、数据状态、覆盖率与保留清理 | [本地控制台](docs/CONSOLE.md) |
| 我的数据 / 个股 | 个股画像、财务、估值、F10 投影、K 线、分时、公告与新闻关联 | [本地控制台](docs/CONSOLE.md) |
| 自选与选股 | 基于本地投影的研究分组、筛选与批量比较 | [本地控制台](docs/CONSOLE.md) |
| 市场雷达 | 市场情绪、涨停池、板块热度、盘口异动、人气榜与历史复盘 | [市场雷达](docs/MARKET_RADAR.md) |
| 板块中心 | 板块目录、七日总览、资金流、成员、观察列表与别名 | [板块中心](docs/SECTOR_CENTER.md) |
| 电报 / 巨潮资讯 | 财联社与新浪 7×24 电报、全文检索、巨潮公告/PDF/互动易/数据中心 | [巨潮资讯](docs/CNINFO.md) |
| 决策台 | P0 规则结果、本地研判、回放、简报、规则事件提醒与纸面组合 | [交易决策台](docs/DECISION_CONSOLE.md) |

控制台与数据源访问默认遵循各模块的独立限流、重试与冷却策略。可选的大模型增强默认关闭，API Key 仅从 `ETDX_LLM_API_KEY` 环境变量读取；启用后也不会修改规则、事实、门控或参数。

## 安装

```bash
pip install easy-tdxquant
```

> 若当前环境的 PyPI 尚未提供该分发包，请使用下方的源码安装方式。

Python 包为 CPython 3.10–3.14 提供 Windows x64、manylinux x64/ARM64、macOS x64/ARM64 五个 `cp310-abi3` wheel；匹配 wheel 时不需要安装 Rust。没有匹配 wheel 的平台会从 sdist 编译，需要 Rust 1.89。项目不提供纯 Python 7709 fallback；PyPy、free-threaded CPython、musllinux 和其他未列出的组合不在当前支持范围。

需要 MCP stdio 工具服务时安装可选依赖：

```bash
pip install "easy-tdxquant[mcp]"
```

需要通过 HTTP 或 WebSocket 向其他语言提供数据时安装网关依赖：

```bash
pip install "easy-tdxquant[http]"
etdx-http
```

默认的 `pip install easy-tdxquant` 不会安装 FastAPI 或 Uvicorn，也不会启动额外服务。网关用法见 [跨语言 HTTP / WebSocket 网关](docs/HTTP_GATEWAY.md)。

### 源码安装

```bash
python -m venv .venv
source .venv/bin/activate     # Windows: .\.venv\Scripts\Activate.ps1
python -m pip install -U pip
pip install -e ".[dev,mcp]"
```

源码安装会编译私有扩展 `etdx._native`。Python 文件与 native 二进制 ABI 不一致时，导入会立即失败，不会静默切换到旧实现。开发时建议始终把当前源码安装到当前虚拟环境，避免导入到系统中已有的旧版 `etdx`。

安装后可以先查看命令帮助和运行自测：

```bash
etdx-smoke --help
etdx-f10-smoke --help
python -m pytest
```

MCP 工具服务以 stdio 方式占用当前终端：

```bash
etdx-mcp
```

### 构建 Rust 原生工具

需要 Rust 1.89 或更新版本。在仓库根目录运行：

```bash
cargo build --locked --release -p etdx-app
./target/release/etdx --help
./target/release/etdx-http --host 127.0.0.1 --port 8000
```

MCP 客户端配置中的 `command` 使用 `target/release/etdx-mcp` 的绝对路径。Linux、macOS 与 Windows 均可从源码构建这些工具；Windows 产物带 `.exe` 后缀。CLI、HTTP 网关与 MCP 直接调用 Rust SDK，运行时不需要 Python。

### Linux x86_64 本地控制台

发布流水线提供 Linux x86_64 原生控制台压缩包，要求 glibc 2.34 或更新版本（适用于 Ubuntu 22.04+、Debian 12+、RHEL 9+ 等发行版，不绑定特定发行版）。制品包含：

- `etdx-console`：本地控制台服务，已内嵌完整前端页面
- `etdx-maintain`：离线维护工具
- `RUNNING.txt`：启动命令与参数说明

本地构建与打包：

```bash
python3 scripts/release/build_console.py
python3 scripts/release/package_console.py
```

输出为 `dist/etdx-console-<版本>-linux-x86_64.tar.gz` 与 `dist/SHA256SUMS-console.txt`。运行：

```bash
mkdir -p ~/.local/share/easy-tdxquant
./etdx-console-<版本>-linux-x86_64/etdx-console --bind 127.0.0.1 --port 8787 \
  --db ~/.local/share/easy-tdxquant/console.db
```

然后在本机浏览器打开终端打印的地址（默认 `http://127.0.0.1:8787/`）。控制台只接受回环地址绑定，不自行打开浏览器窗口；完整参数、离线维护、备份恢复与接口见 [本地控制台](docs/CONSOLE.md)。

使用 MAC-EX、场外基金网络查询或 MCP 宏观数据工具前，设置 `ETDX_MAC_EX_LOGIN_RULES` 指向经验证的登录规则 JSON 文件。文件需要提供字符串 `evidence` 和非空数组 `accepted_hex`，可选数组 `rejected_hex`；数组中每项是完整登录响应载荷的十六进制字符串。

## 快速开始

查行情使用 `TdxClient`：

```python
from etdx import TdxClient

with TdxClient(timeout=3) as client:
    quote = client.quotes.get_snapshots(["sz000001", "sh600000"])
    bars = client.bars.get("sz000001", period="day", count=30)
    minute = client.minutes.today("sz000001")
    ticks = client.trades.all_history("sz000001", "2026-05-20")
    bulk = client.trades.all_history_batch("sz000001", "2026-05-20")

print(quote[0])
print(bars.bars[-1])
```

查 F10 资料可以使用 `TdxClient.f10` 或轻量 `F10Client`：

```python
from etdx import F10Client

f10 = F10Client(timeout=3)
print(f10.company_profile("000034").rows[0])
print(f10.hot_topics("000034").rows[:3])
print(f10.announcements("000034").rows[:3])
```

调用返回的模型可以直接转为 JSON：

```python
from etdx import to_json, to_jsonable

data = to_jsonable(client.helpers.full_quotes("sz000001"))
text = to_json(data, indent=2)
```

## 常用调用

### K 线与复权

```python
client.bars.get("sz000001", period="day", count=200)
client.bars.get("sz000001", period="week", count=100)
client.bars.get("sz000001", period="1m", count=240)
client.bars.get("sz000001", period="day", adjust="qfq", count=200)
client.bars.get("sz000001", period="day", adjust="hfq", count=200)
client.bars.get("sz000001", period="day", adjust="fixed_qfq", anchor_date="2024-06-03")
client.bars.get("sz000001", period="day", all_pages=True, page_size=800)
```

| 参数 | 可选值 | 含义 |
| --- | --- | --- |
| `period` | `1m`, `5m`, `15m`, `30m`, `60m` | 分钟 K 线 |
| `period` | `day`, `week`, `month`, `quarter`, `year` | 日、周、月、季、年 K 线 |
| `period` | `10m`, `2d`, `5s` 等形式 | 自定义周期；实际返回以服务端支持为准 |
| `adjust` | `None` / `none` | 不复权 |
| `adjust` | `qfq` / `front`；`hfq` / `back` | 前复权；后复权 |
| `adjust` | `fixed_qfq` / `fixed_hfq` | 定点复权，需要配合 `anchor_date` |
| `anchor_date` | `YYYY-MM-DD`、`YYYYMMDD`、`date` | 定点复权基准日期 |

已有不复权 K 线、需要本地计算或审计复权系数时，使用 `client.corporate.adjustment_factors()`。本地计算与服务端复权价格可能存在差异；将本地系数应用到一段完整不复权 K 线时，应把第一根 K 线日期传给 `start_date`，并建议把最后一根日期传给 `anchor_date`。需要服务端口径时直接使用 `bars.get(adjust=...)`。

### 行情与 Helper 常用入口

| 任务 | 调用 |
| --- | --- |
| 代码数量与代码表 | `client.codes.count(market)`、`client.codes.all_a_shares()`、`client.codes.all(market)` |
| 批量快照与完整五档 | `client.quotes.get_snapshots()`、`client.helpers.full_quotes()` |
| 分类行情与行情订阅 | `client.quotes.list_by_category()`、`client.quotes.subscribe(codes, callback)` |
| 退市 K 线 | `client.delisted_bars.get(code, ...)` |
| 分时与分时副图 | `client.minutes.today()`、`history()`、`recent()`、`aux()`、`sparkline()` |
| 成交明细与 09:25 撮合 | `client.trades.all_today()`、`all_history()`、`opening_match_today()`、`opening_match_history()` |
| 集合竞价 | `client.auctions.series(code, date=None)` |
| 股本与财务 | `client.corporate.capital_changes()`、`finance_batch()`、`adjustment_factors()` |
| 板块与成分股 | `client.helpers.board_quotes()`、`board_member_quotes()` |
| 股票信息与短线指标 | `client.helpers.stock_profile_table()`、`shortline_indicators()` |
| 题材与竞价 Helper | `client.helpers.stock_topics()`、`topic_stocks()`、`auction_data()` |
| 服务器文件 | `client.resources.read()`、`download_file()`、`read_stats()` |

完整方法、参数与返回字段见 [METHOD_REFERENCE.md](docs/METHOD_REFERENCE.md)、[API_REFERENCE.md](docs/API_REFERENCE.md)、[COMMANDS_7709.md](docs/COMMANDS_7709.md) 和 [Helpers 文档](docs/helpers/README.md)。

### F10 常用入口

| 任务 | 调用 | 文档 |
| --- | --- | --- |
| 公司概况 | `client.f10.company_profile()` | [公司概况](docs/methods/F10-公司概况.md) |
| 主营构成 | `client.f10.business_composition()` | [主营构成](docs/methods/F10-主营构成.md) |
| 财务报表与诊断 | `client.f10.finance_report()`、`finance_diagnosis()` | [财务报表](docs/methods/F10-财务报表.md) |
| 估值与盈利预测 | `client.f10.valuation()`、`profit_forecast()` | [估值数据](docs/methods/F10-估值市场数据.md) |
| 股东、分红与治理 | `client.f10.shareholder_change_plans()`、`dividend_financing()`、`governance()` | [F10 文档](docs/F10_7615.md) |
| 题材与排名 | `client.f10.hot_topics()`、`topic_compare()`、`ranking_detail()` | [热点题材](docs/methods/F10-热点题材.md) |
| 涨跌停与连板 | `client.f10.limit_up_down_list()`、`limit_board_ladder()` | [涨跌停列表](docs/methods/F10-涨跌停列表.md) |
| 资讯、公告与路演 | `client.f10.company_news()`、`news()`、`announcements()`、`roadshows()` | [新闻公告路演](docs/methods/F10-新闻公告路演.md) |
| 市场新闻与频道 | `client.f10.market_news()`、`channel_news()`、`news_channels()` | [市场资讯](docs/methods/F10-市场资讯.md) |
| 详情正文与通用调用 | `client.f10.detail()`、`client.f10.call(entry, body/params)` | [F10 7615](docs/F10_7615.md) |

常规 F10 调用返回 `F10Response`，常用结果位于 `response.rows`；`limit_board_ladder()` 返回 `LimitBoardLadder`。

## 连接、并发与缓存

默认 `TdxClient()` 使用真实 7709 行情主站，以单连接、关闭自动测速的保守配置启动。需要多节点或并发请求时，显式配置服务器数、连接数与建连并发。

> `服务器数 × 每台 TCP 连接数 = Slot 总数`。默认只有 1 个 Slot；需要并行处理多个请求时，由调用方显式配置。

| 场景 | 配置 | 实际含义 |
| --- | --- | --- |
| 默认，适合普通查询 | `TdxClient()` | 1 台 × 1 TCP = 1 Slot；不自动测速 |
| 显式并发 | `TdxClient(server_count=2, connections_per_server=4)` | 自定义主站数与连接数 |
| 限制建连并发 | `TdxClient(pool_size=8, connect_concurrency=2)` | 最多同时进行 2 个握手 |
| 限制 CPU 线程 | `TdxClient(server_count=4, connections_per_server=8, runtime_workers=8)` | 32 Slot，Rust Runtime 用 8 个 worker |
| 兼容旧配置 | `TdxClient(pool_size=16)` | `pool_size` 为 TCP/Slot 总数，在主站间尽量平均分配 |

| 参数 | 默认 | 控制内容 |
| --- | --- | --- |
| `server_count` / `connections_per_server` / `pool_size` | `1` / `1` / `1` | 主站数量、每站连接数与 TCP/Slot 总数 |
| `runtime_workers` | 按 Slot 和逻辑 CPU 自动 | Tokio Runtime 工作线程数 |
| `max_connections_per_host` | 按初始分布自动 | 单台服务器的活动连接上限 |
| `connect_concurrency` / `connect_concurrency_per_host` | `1` | 建连与握手阶段并发 |
| `probe_hosts` | `False` | 是否测速并缓存候选主站排名 |
| `heartbeat_interval` | `30.0` | 后台心跳秒数；`None` 表示关闭 |
| `max_pending_requests` | `256` | Slot 全忙时等待队列上限 |
| `push_queue_size` / `push_queue_bytes` | `1024` 帧 / `64 MiB` | push 缓冲上限 |
| `global_raw_bytes` / `global_decoded_bytes` | 按 Slot 自动 | Engine 全局内存预算，最高 `256 MiB` / `2 GiB` |

需要测速时设置 `probe_hosts=True`，或调用 `etdx.hosts.refresh_server_ranking()`。测速只检查候选主站的 TCP connect 延迟，不创建业务连接、不做协议握手；结果写入用户数据目录的 `tdx_server_ranking.json`。也可以直接指定主站：

```python
from etdx import TdxClient

with TdxClient(host="HOST:PORT", timeout=3) as client:
    print(client.helpers.full_quotes("sz000001"))
```

建议始终使用 `with TdxClient(...) as client:`；退出时会清理 pin/push、关闭连接并等待 Runtime 结束。手动创建客户端时，需要在 `finally` 中调用 `client.close()`。Helper 会缓存 `stock_profile_table()` 使用的财务批次、证券表和已验证的短线统计资源；代码表、实时行情、分时、成交明细与 K 线不缓存。

```python
client.helpers.shortline_indicators("sz000001", refresh_stats=True)
client.clear_cache()
```

## 调试与导出

部分接口支持 `include_raw=True` 保留原始 payload 或单条记录十六进制数据：

```python
gbbq = client.corporate.capital_changes("sz000001", include_raw=True)
bars = client.bars.get("sz000001", period="day", include_raw=True)
ticks = client.trades.history("sz000001", "2026-05-20", include_raw=True)
```

真实环境冒烟：

```bash
etdx-smoke --timeout 6 --no-heartbeat
etdx-f10-smoke --code 000034 --timeout 8
```

源码仓库还提供开发和导出脚本，例如按日期导出 09:25 竞价成交快照：

```bash
python scripts/smoke/export_auction_925_daily.py --code sz000001 --start 2026-04-01 --end 2026-04-30
```

## 文档

| 想查什么 | 文档入口 |
| --- | --- |
| 搜索全部功能和调用 | [接口目录](https://hony1233.github.io/Easy-tdxquant/) |
| 常用场景和可复制示例 | [Helpers](docs/helpers/README.md) · [示例](docs/EXAMPLES.md) |
| 方法参数、返回字段和完整 API | [方法手册](docs/METHOD_REFERENCE.md) · [字段手册](docs/FIELD_REFERENCE.md) · [API 参考](docs/API_REFERENCE.md) |
| 底层协议和 F10 Entry | [7709 命令](docs/COMMANDS_7709.md) · [7615 F10](docs/F10_7615.md) |
| 本地控制台与数据采集 | [本地控制台](docs/CONSOLE.md) · [交易决策台](docs/DECISION_CONSOLE.md) · [市场雷达](docs/MARKET_RADAR.md) · [板块中心](docs/SECTOR_CENTER.md) · [巨潮资讯](docs/CNINFO.md) |
| 连接、测速、并发和故障排查 | [调试指南](docs/DEBUG_GUIDE.md) · [架构](docs/ARCHITECTURE.md) |
| Rust SDK、CLI 与构建 | [Rust SDK 与原生工具](docs/rust-sdk/index.md) · [CLI](docs/CLI.md) |
| 扩展行情与离线数据 | [扩展行情](docs/EXTENDED_MARKET.md) · [离线数据](docs/OFFLINE.md) |
| MCP 与跨语言网关 | [MCP 文档](docs/MCP.md) · [HTTP / WebSocket 网关](docs/HTTP_GATEWAY.md) |
| Android 客户端 | [Android 构建与使用](docs/ANDROID.md) |
| 当前版本、变更和迁移 | [v3.3.8](docs/releases/v3.3.8.md) · [变更记录](docs/CHANGELOG.md) · [迁移说明](docs/MIGRATION_FROM_OLD.md) |

## 常用问题

- [查询单只或多只股票的表头信息](docs/helpers/股票信息汇总.md)
- [查询股票所属概念板块](docs/helpers/个股概念板块.md)
- [查询概念板块成分股](docs/helpers/概念板块成分股.md)
- [获取集合竞价数据](docs/helpers/竞价数据.md)
- [计算流通市值 Z、开盘换手 Z、竞价昨比、封单与连板指标](docs/helpers/短线指标.md)
- [K 线、自动分页和服务端复权](docs/methods/7709-K线周期线.md)

组合调用示例：

```python
from etdx import TdxClient

with TdxClient(timeout=3) as client:
    table = client.helpers.stock_profile_table(["sz000001", "sh600000"])
    shortline = client.helpers.shortline_indicators(["sz000001", "sh600000"])
    topics = client.helpers.stock_topics("000034")
    stocks = client.helpers.topic_stocks("000034", topic_name="存储芯片")
    auction = client.helpers.auction_data("sz000001", "2026-05-20")

print(table.rows[0])
print(shortline.rows[0])
print(topics.topics[:3])
print(stocks.rows[:10])
print(auction.open_price, auction.open_change_pct, auction.open_amount)
```

完整入口见 [docs/helpers/README.md](docs/helpers/README.md)。

## 联系

- 交流群：[点击链接加入群聊](https://qm.qq.com/q/zAjpZsvfzy)

## 许可证

本项目仅供个人学习、数据接口与格式研究及非商业用途使用。禁止将本项目、衍生作品或通过本项目获取的数据用于商业活动、付费服务、生产服务、转售、营利性数据服务、自动化交易服务，或违反适用法律法规、交易所规则、第三方服务协议及他人权益的用途。完整条款以 [LICENSE](LICENSE) 为准。
