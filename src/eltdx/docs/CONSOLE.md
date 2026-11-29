# 本地控制台

`eltdx-console` 是 Easy-tdxquant 自带的本机管理控制台：单进程 axum 服务，内嵌数据面，
用一个 SQLite 文件保存采集任务、运行记录、原始载荷、新闻、MCP 工具状态与审计日志。

默认只监听 `127.0.0.1:8787`，供本机浏览器使用；它不是面向公网的多租户后台。

## 定位

- **采集编排**：把「代码 → 网关方法」拆成分片，按超时/重试/并发执行，落库并记录水位。
- **数据浏览**：查看原始载荷、K 线、快照、新闻，并导出 CSV。
- **运行治理**：调度、取消、保留清理、审计。
- **数据面代理**：登录后可调用与 HTTP 网关相同的 261 个方法。

协议细节仍由 `eltdx` / `eltdx-runtime` 负责，控制台不重复实现 7709 与 7615。

## 启动

```bash
cargo build -p eltdx-console --release
./target/release/eltdx-console --port 8787 --db data/console.db
```

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `--bind` | `127.0.0.1` | 监听地址 |
| `--port` | `8787` | 监听端口，同时写回 `settings.console.port` |
| `--db` | `data/console.db` | SQLite 文件，首次启动自动建表 |
| `--session-ttl-minutes` | `720` | 会话有效期（分钟） |
| `--secure-cookies` | 关闭 | 为 Cookie 增加 `Secure`，用于 HTTPS 反向代理后 |

环境变量 `ELTDX_CONSOLE_TICK_SECONDS` 覆盖调度器心跳（默认 30 秒，夹取 1–3600），
便于本地调试与测试。

首次访问会要求创建管理员，密码至少 12 个字符，使用 argon2id 存储。

## Windows 单文件版

`eltdx.exe` 是单文件程序。无参数启动时，它在本进程内用后台运行时启动控制台服务（监听 `127.0.0.1`，端口从 8787 起取第一个空闲值，数据库落在 `%APPDATA%\eltdx\console.db`），前台线程用内嵌 WebView2 打开该页面。窗口里就是本控制台的五个视图，没有额外的原生工具栏。

- 不需要额外文件或目录结构；`eltdx cli`、HTTP 网关与 MCP stdio 都在同一个可执行文件内。
- 发布页直接提供裸 `eltdx.exe`，不解压、不附带说明文件：运行说明、许可全文与构建信息都编译在二进制内，用 `eltdx usage`、`eltdx license`、`eltdx about` 查看。
- WebView2 固定版本运行时也编在 exe 内，首次启动解压到 `%LOCALAPPDATA%\eltdx\webview2\<版本>-full` 后使用，目标机器不需要预装 WebView2 或任何 VC 运行库。
- 内嵌运行时保留 PDF 渲染引擎（`mspdf.dll`、`PdfPreview\`）与 Widevine CDM，研报 PDF 可直接在窗口里打开，受 Widevine 保护的内容也能播放；不依赖系统里安装的 WebView2。
- 关闭窗口即结束进程，端口随之释放，数据库文件保留。
- 环境变量 `ELTDX_GUI_SMOKE=1` 只用于构建流水线的无头冒烟：它在真实页面里探测 `navigator.pdfViewerEnabled` 与 Widevine 密钥系统，打印 `WEBVIEW2_COMPONENTS pdf=ok widevine=ok`、`WEBVIEW2_CAPS pdf=1 widevine=1` 与 `GUI_SMOKE_OK target=...` 后退出。

## 安全模型

- 会话令牌：32 字节随机值，只在客户端 Cookie 中；数据库只存 SHA-256，泄露库文件无法重放。
- Cookie：`HttpOnly; SameSite=Strict; Path=/`，可选 `Secure`。
- 写接口只接受 `application/json`，跨站表单无法携带该请求；所有写操作要求已登录会话。
- 登录失败按「用户名@IP」限流：10 分钟窗口内 5 次失败锁定 5 分钟。
- 关键动作写入 `audit_log`：建管理员、登录/失败、登出、任务创建/启停/运行、取消、保留清理、MCP 启停。

## HTTP 接口

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/` | 控制台页面（概览/任务/数据/MCP/审计） |
| `GET` | `/api/health` | 版本、schema 版本、是否已建管理员 |
| `POST` | `/api/setup` | 首次创建管理员并登录（已存在返回 409） |
| `POST` | `/api/login` | 登录 |
| `POST` | `/api/logout` | 登出并删除会话 |
| `GET` | `/api/me` | 当前会话 |
| `GET` | `/api/overview` | 计数、最近运行、审计摘要 |
| `POST` | `/api/rpc` | 代理数据面 `{method, params}` |
| `GET` `POST` | `/api/tasks` | 任务列表 / 创建任务；列表附带 `last_run_at`、`next_run_at`、`running` |
| `POST` | `/api/tasks/{id}/toggle` | 启用或停用 |
| `POST` | `/api/tasks/{id}/run` | 立即运行，202 返回 `run_id`；已在运行返回 409 |
| `GET` | `/api/runs` | 最近运行（`limit`） |
| `POST` | `/api/runs/{id}/cancel` | 请求取消运行中的任务 |
| `GET` | `/api/data/payloads` | 原始载荷列表（`dataset` `code` `limit` `offset` `format=csv`） |
| `GET` | `/api/data/payloads/{id}` | 单条载荷原文 |
| `GET` | `/api/data/klines` | K 线（`code` `period` `format=csv`） |
| `GET` | `/api/data/quotes` | 快照（`code` `format=csv`） |
| `GET` | `/api/data/minutes` | 分时（`code` `trade_date` `format=csv`） |
| `GET` | `/api/data/ticks` | 逐笔（`code` `trade_date` `format=csv`） |
| `GET` | `/api/data/f10` | F10 文档目录（`code` `entry` `format=csv`） |
| `GET` | `/api/data/f10/document` | 单份 F10 原文（`code` `entry` `section`，缺参 400） |
| `GET` | `/api/data/financials` | 财务快照（`code` `format=csv`） |
| `GET` | `/api/data/financial-reports` | 专业财报归档记录（`code` `report_date` `format=csv`） |
| `GET` | `/api/data/financial-reports/fields` | 单条报告的**位置化**字段数组（`code` `report_date` `entry=来源归档`） |
| `GET` | `/api/financial/archives` | 财报归档下载台账（成功/失败与原因） |
| `POST` | `/api/financial/sync` | 下载并解析财报归档；`{"file":"gpcwYYYYMMDD.zip"}` 可指定，缺省取最新可解析归档 |
| `GET` | `/api/data/capital-changes` | 股本变迁（`code` `format=csv`） |
| `GET` | `/api/data/news` | 新闻（`format=csv`） |
| `GET` | `/api/audit` | 审计日志（`limit`） |
| `GET` | `/api/mcp/tools` | MCP 工具目录、启停状态与网关方法清单 |
| `POST` | `/api/mcp/tools/{name}/toggle` | 启停单个 MCP 工具 |
| `GET` | `/api/mcp/calls` | 工具调用记录 |
| `GET` | `/api/maintenance/policy` | 当前保留策略 |
| `POST` | `/api/maintenance/prune` | 立即执行保留清理并返回计数 |

CSV 导出带 UTF-8 BOM，字段按 RFC 4180 转义，便于 Excel 直接打开。

## 采集语义

- **分片**：`params.codes` 按 `shard_size` 切片，分片键为 `codes:<首个代码>`；没有 `codes` 时整体作为一片。
- **执行**：每片一次网关调用，`timeout_ms` 超时，失败按 `retry` 重试（250ms 递增退避）。
- **并发**：按 `concurrency` 分批并发，批次之间检查取消标志。
- **分页**：需要显式声明，未声明的任务保持单页——控制台不猜各方法的游标参数名：

  ```json
  {"page": {"param": "start", "size_param": "count", "size": 800, "start": 0}}
  ```

  `max_pages > 1` 时按 `start` 步进，遇到短页（本页行数小于 `size`）立即停止，
  不会空转到上限。该 `page` 块只用于编排，不会发给网关。
  `bars.get` / 逐笔等使用 `start`/`count` 的方法可直接这样配置。
- **落库**：成功分片写 `collected_payloads` 与 `collection_checkpoints`；`rows` 由响应数组长度或
  `rows`/`items`/`records`/`bars`/`data`/`list` 信封推断。
- **typed 投影**：按 dataset 前缀分发，代码统一补交易所前缀（`000001` + `sz` → `sz000001`）：

  | dataset 前缀 | 目标表 | 说明 |
  | --- | --- | --- |
  | `quote.snapshot*` | `quote_snapshots` | 五档存入 `depth_json`，`time_raw` 解析为带时区时间戳 |
  | `kline*` | `kline_bars` | 保留 `period` / `adjust` / `trade_date` |
  | `minute*` | `minute_bars` | 键为 `HH:MM`，`time_label` 非法则跳过该点 |
  | `tick*` / `trade.tick*` | `trade_ticks` | 序号用 `absolute_index`，分页不会互相覆盖 |
  | `f10*` / `hy*` / 含 `board` | `f10_documents` | 整份 `ResultSets` 信封按 `entry`+`section` 存为文档；主键取 `code`，板块类方法取 `hy` |
  | 名称含 `finance` | `financial_snapshots` | 按 `(code, updated_date)` 存一份财务截面；股本/金额按文档口径换算 |
  | 名称含 `capital` | `capital_changes` | 按 `(code, change_date, category)` 存，`c1..c4` 随类别解释 |

  其他 dataset 只保留原始载荷。`f10` 文档不含交易日期，因此不参与水位推进；
  分时/逐笔用任务参数里的 `trading_date`/`trade_date`/`date` 作为交易日，缺省取当日。
- **水位**：`dataset_state.watermark` 在 `watermark_type` 非空且整轮成功时推进——
  K 线取最大 `trade_date`，快照取最大时间戳，分时/逐笔取交易日；`collection_runs.watermark_after` 同步记录。
- **收尾**：全部分片成功 → `success` 并更新 `dataset_state`（`full` 模式记 `last_full_at`）；
  任一分片失败 → `failed` 且记录 `n/m shards failed`。部分成功不记为成功。

## 调度语义

| `schedule_kind` | `schedule_expr` | 行为 |
| --- | --- | --- |
| `manual` | 忽略 | 只接受手动触发 |
| `interval` | `30s` `5m` `2h` `1d` 或纯秒 | 距上次开始时间超过间隔即到期 |
| `daily` | `HH:MM`（Asia/Shanghai） | 当日该时刻已过且当天未运行过 |

- 心跳默认 30 秒；同一任务由进程内登记表独占，重复触发会被拒绝。
- 存储的时间戳无法解析时**不会**触发（避免紧循环重启），手动触发仍然可用。
- 非法表达式不会静默忽略：写入 `schedule.invalid` 审计（每任务每进程一次）。
- 调度器每 6 小时自动执行一次保留清理。

## 保留策略

`settings` 中的键与默认值：

| 键 | 默认 | 作用 |
| --- | --- | --- |
| `data.retention.raw_days` | 7 | `collected_payloads` |
| `data.retention.snapshot_days` | 30 | `quote_snapshots` |
| `data.retention.news_days` | 365 | 新闻文章与正文 |
| `data.retention.audit_days` | 90 | `audit_log` |
| `data.retention.change_keep` | 10000 | `change_log` 保留条数 |

`days < 0` 表示该类别不清理；清理后执行 `PRAGMA incremental_vacuum`。

## 数据表

`schema_migrations`、`settings`、`admin_users`、`admin_sessions`、`collection_tasks`、
`collection_runs`、`dataset_state`、`collection_checkpoints`、`collected_payloads`、
`quote_snapshots`、`kline_bars`、`minute_bars`、`trade_ticks`、`f10_documents`、
`financial_snapshots`、`capital_changes`、`financial_reports`、`financial_archives`、
`news_channels`、`news_articles`、`news_bodies`、`change_log`、`mcp_tools`、`mcp_call_log`、`audit_log`。

schema 版本当前为 4，迁移只向前（v3 新增 `financial_snapshots` 与 `capital_changes`，
v4 新增 `financial_reports` 与 `financial_archives`）。

财务与股本的单位口径按 [`methods/7709-财务基础信息.md`](methods/7709-财务基础信息.md) 与
[`methods/7709-股本变迁GBBQ.md`](methods/7709-股本变迁GBBQ.md) 换算后入库：

| 列 | 单位 | 换算 |
| --- | --- | --- |
| `total_assets` / `net_assets` / `revenue` / `net_profit` / `operating_profit` | 元 | 原始千元 × 1000 |
| `total_shares` / `float_shares` | 股 | 原始万股 × 10000 |
| `eps` / `bvps` | 元/股 | 原样 |
| `shareholders` | 人 | 原样取整 |

`capital_changes.c1..c4` 是**按类别解码后的业务值**，含义随 `category` 变化（除权除息 /
送转 / 增发 …），跨类别横向比较没有意义；同一 `(code, change_date, category)` 重复采集会覆盖。

## 已知边界

- **分页需要显式声明**：只有带 `params.page` 且 `max_pages > 1` 的任务才翻页；这避免了按响应形状
  猜游标导致的静默丢页，代价是每个数据源要单独配置一次。
- **typed 投影覆盖七类**：`quote.snapshot*`、`kline*`、`minute*`、`tick*`、`f10*`（含 `hy*`/`board`）、
  名称含 `finance`、名称含 `capital`；其他 dataset 只有原始载荷，需要新的适配器才能进入 typed 表。
- **板块只归档不建列**：`f10.hy_*`（板块行情/资料/成分）返回的列名是 `T001…T0xx`，没有任何字段
  标签，硬造列等于编造语义。控制台把整份 `ResultSets` 存进 `f10_documents`，主键用 `hy`
  （如 `881319`）；需要结构化列时先确认列序含义再加适配器。
- **财务是截面不是报表**：`corporate.finance_batch` 的每条记录是「财务数据更新日」的当期快照，
  没有报告期字段；需要分报告期报表请走 `eltdx.financial` 的 gpcw 文件，控制台暂不接入。
- **取消是合作式的**：只在批次之间生效，在途请求会跑完并保留已取数据，run 记为 `cancelled`。
- **MCP 调用日志**：`mcp_call_log` 由实际执行 MCP 调用的一方写入；控制台自身只代理网关 RPC，
  不会自动产生工具调用记录。
- **单管理员模型**：没有多用户与 RBAC；面向本机单人使用。
- **仅回环**：默认绑定 `127.0.0.1`，未内置 TLS；如需远程访问请置于反向代理之后并开启 `--secure-cookies`。
- **专业财报是位置化数组**：`gpcw` 归档的 SDK 只暴露 `Vec<WireFloat>`，没有字段名，因此
  `financial_reports.fields_json` 原样保存位置数组，控制台**不构造列名**。要按名取值，先在
  `docs/FINANCIAL.md` 之外确认字段口径，再在消费侧按索引映射。
- **专业财报走独立服务器**：`gpcw` 归档来自计算服务器（默认 `120.76.152.87:7709`），与采集任务用的
  行情主站不是同一台；`POST /api/financial/sync` 同步执行（单个归档约 13～15 秒，5000+ 条）。
- **未来报告期的归档是占位坏包**：例如 `gpcw20261231.zip` 能列出来但解析报
  `report_size is unaligned`。缺省同步会按文件名降序尝试最多 4 个归档，跳过坏包并在
  `financial_archives` 里留下失败记录；显式指定 `file` 时不做回退。
- **数值缺失写 `NULL`**：typed 投影不把缺失的数值伪造成 `0`，原始值始终完整保留在
  `collected_payloads`，需要时以原始载荷为准。
- **分时/逐笔的交易日靠请求参数**：响应只有 `HH:MM` 时间标签，没有日期；历史请求必须在参数里
  带 `trading_date`（或 `trade_date`/`date`），否则按当日归档。
