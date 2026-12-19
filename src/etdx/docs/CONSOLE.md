# 本地控制台

`etdx-console` 是 Easy-tdxquant 自带的本机管理控制台：单进程 axum 服务，内嵌数据面，
用一个 SQLite 文件保存采集任务、运行记录、原始载荷、新闻、MCP 工具状态与审计日志。

默认只监听 `127.0.0.1:8787`，供本机浏览器使用；它不是面向公网的多租户后台。

## 定位

- **采集编排**：把「代码 → 网关方法」拆成分片，按超时/重试/并发执行，落库并记录水位。
- **数据浏览**：查看原始载荷、K 线、快照、新闻，并导出 CSV。
- **运行治理**：调度、取消、保留清理、审计。
- **数据面代理**：可直接调用与 HTTP 网关相同的 272 个方法。

协议细节仍由 `etdx` / `etdx-runtime` 负责，控制台不重复实现 7709 与 7615。

## 启动

直接运行程序即可：自动打开控制台窗口，不需要账号、密码或令牌。

开发时直接跑控制台 crate：

```bash
cargo build -p etdx-console --release
./target/release/etdx-console --port 8787 --db data/console.db
```

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `--bind` | `127.0.0.1` | 监听地址，只接受回环地址 |
| `--port` | `8787` | 监听端口，同时写回 `settings.console.port` |
| `--db` | `data/console.db` | SQLite 文件，首次启动自动建表 |

环境变量 `ETDX_CONSOLE_TICK_SECONDS` 覆盖调度器心跳（默认 30 秒，夹取 1–3600），
便于本地调试与测试。

## 前端

界面在 `crates/etdx-console/web-src/`，Vite + React + Tailwind；`npm run build` 由
`vite-plugin-singlefile` 把所有 JS/CSS 内联成一个 `dist/index.html`。`build.rs` 检测到该文件
就把内嵌进二进制的页面换成它，没有则回退到 `web/index.html` 旧页面——因此**没有 Node 也能
`cargo build`**，只是界面停在旧版。发布流水线一定会先跑 `npm ci && npm run build` 再编译
EXE，缺少产物时该步骤直接失败。

```bash
cd crates/etdx-console/web-src
npm ci
npm run build          # 产出 dist/index.html（单文件，约 560 KB）
```

控制台没有账号体系：只允许绑定本机回环地址（`--bind` 传非回环地址会拒绝启动），
浏览器模式每次启动生成一次性令牌，首次打开带令牌的地址后写入 Cookie 即可使用。

采集页是四分区工作台，Tab 状态写入 URL（`#/collect?tab=runs&run=123` 可直接打开某次运行）：

- **任务**：采集套餐、调度时间线、任务搜索/筛选/排序、批量启停/运行/删除、复制任务、三步新建向导（模板 → 字段与预检 → 预览）；任务表展示最近运行结果与下一次触发时间，支持可选列显示与舒适/紧凑密度切换。
- **运行**：按任务/状态/触发方式/时间范围（今天、近 7 天、近 30 天或自定义日期）筛选与分页；运行详情抽屉展示分片成功/失败/待处理统计、失败分片错误、原始错误与水位前后，并支持暂停/取消/续跑/再次运行。
- **数据状态**：按健康状态与数据集筛选，展示判定原因、期望窗口、最后尝试时间；可按交易日历查询 K 线/新闻覆盖率并跳转对应任务补齐；支持播种新闻任务。
- **保留**：只读展示全部 9 项保留策略（`-1` 显示“永久”），二次确认后立即清理并展示清理报告与 vacuum 结果。

未保存的任务编辑在关闭抽屉前会提示确认；时间统一按本机本地时区显示。

## Windows 单文件版

`etdx.exe` 是单文件程序。无参数启动时，它在本进程内用后台运行时启动控制台服务（监听 `127.0.0.1`，端口从 8787 起取第一个空闲值，数据库落在 `%APPDATA%\etdx\console.db`），前台线程用内嵌 WebView2 打开该页面。窗口里是 5 个常用视图（首页、采集、接出、我的数据、设置）加 7 个高级视图（行情大屏、MCP、运维与日志、操作审计、接口目录、RPC 控制台、SQL 查询），没有额外的原生工具栏。

不想开窗口时用 `etdx.exe console --no-open --port 8787`：只起服务并打印带令牌的访问地址，自己用浏览器打开；每次启动的令牌只对本次进程有效。

- 便携模式：设置 `ETDX_DATA_DIR=<目录>` 后，数据库、备份与 MCP 数据工具都用该目录下的 `console.db`，整目录拷到另一台机器即可继续使用；未设置时回落到 `%APPDATA%\etdx`，目录不可写时健康检查会报告 `db.writable=false`。
- 单实例：启动时若 8787 起第一个响应 `/api/health` 且 `db.path` 与本进程相同的控制台已在运行，新窗口只连接到该实例，不再启动第二套采集；端口被其他软件占用则顺延到下一个。


- 不需要额外文件或目录结构；`etdx cli`、HTTP 网关与 MCP stdio 都在同一个可执行文件内。
- 发布页直接提供裸 `etdx.exe`，不解压、不附带说明文件：运行说明、许可全文与构建信息都编译在二进制内，用 `etdx usage`、`etdx license`、`etdx about` 查看。
- WebView2 固定版本运行时也编在 exe 内，首次启动解压到 `%LOCALAPPDATA%\etdx\webview2\<版本>-full` 后使用，目标机器不需要预装 WebView2 或任何 VC 运行库。
- 内嵌运行时保留 PDF 渲染引擎（`mspdf.dll`、`PdfPreview\`）与 Widevine CDM，研报 PDF 可直接在窗口里打开，受 Widevine 保护的内容也能播放；不依赖系统里安装的 WebView2。
- 关闭窗口即结束进程，端口随之释放，数据库文件保留。
- 环境变量 `ETDX_GUI_SMOKE=1` 只用于构建流水线的无头冒烟：它在真实页面里探测 `navigator.pdfViewerEnabled` 与 Widevine 密钥系统，打印 `WEBVIEW2_COMPONENTS pdf=ok widevine=ok`、`WEBVIEW2_CAPS pdf=1 widevine=1` 与 `GUI_SMOKE_OK target=...` 后退出。

## 安全模型

- 无账号：只监听回环地址，不接受非回环绑定；浏览器模式用一次性令牌换 Cookie，令牌随进程结束失效。开启局域网访问时必须在设置页显式打开并持有令牌，仍不要通过反向代理暴露到公网。
- 来源校验与令牌无关：跨站的状态变更请求（`POST`/`PUT`/`DELETE`）和跨站 WebSocket 握手一律 403；无令牌时还要求 `Host` 是回环地址，用于拦截 DNS rebinding。
- 写接口只接受 `application/json`；关键动作写入 `audit_log`，行为者固定为 `local`。
- 关键动作审计：任务创建/编辑/删除/启停/运行、取消、保留清理、财报同步、MCP 启停、SQL 查询（仅语句摘要）。

## HTTP 接口

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/` | 控制台页面（常用：首页/采集/接出/我的数据/设置；高级：行情大屏/MCP/运维与日志/操作审计/接口目录/RPC 控制台/SQL 查询） |
| `GET` | `/api/health` | 版本、schema 版本、数据库路径/可写性/便携标记 |
| `GET` | `/api/methods` | 网关方法名列表 |
| `GET` | `/api/overview` | 计数、最近运行、审计摘要 |
| `POST` | `/api/rpc` | 代理数据面 `{method, params}` |
| `GET` `POST` | `/api/tasks` | 任务列表 / 创建任务；列表附带 `last_run_at`、`last_run` 摘要、`next_run_at`、`schedule_valid`、`running` |
| `PUT` `DELETE` | `/api/tasks/{id}` | 编辑 / 删除任务；运行中的任务返回 409，删除会级联清除运行历史 |
| `POST` | `/api/tasks/{id}/toggle` | 启用或停用 |
| `POST` | `/api/tasks/{id}/run` | 立即运行，202 返回 `run_id`；已在运行返回 409 |
| `POST` | `/api/tasks/validate` | 预检任务请求体（不写库），返回 `{ok, errors:[{field,message,hint?}]}` |
| `POST` | `/api/tasks/bulk` | 批量任务操作：`{action:"enable"\|"disable"\|"run"\|"delete", ids:[...]}`，最多 200 个，逐项返回 `{id,ok,error?,run_id?}` 并写一条 `task.bulk` 审计 |
| `GET` | `/api/runs` | 最近运行：`limit`（1–500，默认 50）、`offset`、`task_id`、`status`、`trigger`、`from`、`to`（`YYYY-MM-DD` 按 UTC 日界或 UTC ISO-8601；非法或 `from > to` 返回 400）；返回 `{runs,total,limit,offset}`，每条附带 `total_shards` 供进度条使用 |
| `GET` | `/api/runs/{id}` | 单次运行详情与分片检查点 |
| `POST` | `/api/runs/{id}/cancel` | 请求取消运行中的任务 |
| `POST` | `/api/runs/{id}/pause` | 请求暂停；当前批次结束后生效 |
| `POST` | `/api/runs/{id}/resume` | 从暂停/失败/取消的运行续跑；跳过已提交分片 |
| `GET` | `/api/datasets` | 数据集水位、最近成功/尝试、滞后与新鲜度 |
| `GET` | `/api/datasets/{dataset}/coverage` | 交易日覆盖：`code`（K 线必填）、`from`、`to`；返回缺失日期 |
| `GET` | `/api/schedule` | 任务的下次运行时间 |
| `GET` `POST` | `/api/news/channels` | 新闻渠道列表 / 新增或覆盖（`source` `channel_id` `name` `group_name` `enabled`） |
| `POST` | `/api/news/seed` | 按 8 个首页栏目 + 已启用频道播种停用任务；已存在的 `scope_key` 跳过 |
| `POST` | `/api/news/channels/{source}/{channel_id}/toggle` | 启用或停用渠道 |
| `DELETE` | `/api/news/channels/{source}/{channel_id}` | 删除渠道 |
| `GET` | `/api/news/categories` | 资讯分类字典 |
| `GET` | `/api/news/classification` | 已分类/未分类统计 |
| `POST` | `/api/news/classify` | 对未分类文章执行一次规则分类 |
| `GET` `POST` | `/api/watchlist` | 实时行情自选列表 / 新增 |
| `DELETE` | `/api/watchlist/{code}` | 移除自选 |
| `POST` | `/api/sql` | 只读 SQL：单条 `SELECT`/`WITH`/`EXPLAIN`，最多 500 行，5 秒中断 |
| `GET` | `/api/sql/schema` | 全部表的列名与类型（缓存 60 秒，`?refresh=true` 可绕过） |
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
| `GET` | `/api/data/changes` | 按 `since_seq` 读取 `change_log`，返回 `changes` 与游标 `next_seq`（`dataset` `limit`） |
| `WS` | `/api/data/stream` | 本地变更推送；`subscribe`（可带 `snapshot`）、`task.subscribe`、`task.unsubscribe`；事件 `data.change`、`data.snapshot`、`task.progress`、`task.finished`、`stream.lagged` |
| `GET` | `/api/audit` | 审计日志（`limit`） |
| `GET` | `/api/mcp/tools` | MCP 工具目录、启停状态与网关方法清单 |
| `GET` | `/api/catalog` | 端口目录：RPC/MCP/REST/WS 条目、端口与家族、状态（可用/部分/未实现）与计数 |
| `POST` | `/api/mcp/tools/{name}/toggle` | 启停单个 MCP 工具 |
| `GET` | `/api/mcp/calls` | 工具调用记录 |
| `GET` `PUT` | `/api/maintenance/policy` | 读取 / 局部更新保留策略 |
| `POST` | `/api/maintenance/prune` | 立即执行保留清理并返回计数 |
| `POST` | `/api/backup` | 备份数据库到同级 `backups/`；`{"name":"..."}` 可空，默认按时间命名 |
| `GET` | `/api/backups` | 列出备份文件（名称、字节数、修改时间） |
| `POST` | `/api/restore` | `{"file":"..."}` 用指定备份覆盖当前库；恢复前强制快照，采集运行中返回 409 |
| `GET` `PUT` | `/api/settings` | 白名单设置读写（端口、备份、保留等）；未知键/类型/范围 400 |
| `POST` | `/api/console/restart` | 浏览器模式下重启控制台，202 返回目标端口；桌面窗口返回 409 |
| `GET` | `/api/security` | 访问范围、令牌是否已设置、端口、是否待重启 |
| `PUT` `/api/security/remote` | 开启/关闭局域网访问（重启生效）；无令牌时先自动生成 |
| `POST` | `/api/security/token` | 轮换访问令牌；旧令牌立即失效 |
| `GET` | `/api/egress` | 五通道开关、地址、容量、近 7 天调用数、限流值 |
| `PUT` | `/api/egress/{channel}` | `rest`/`csv`/`stream`/`quotes`/`mcp` 单通道开关；关闭后对应路由返回 404 |
| `GET` | `/api/presets` | 三套餐任务数、启用数、速度档与覆盖率 |
| `PUT` | `/api/presets/{id}` | 批量启停套餐；`speed` 只改分片与并发 |
| `GET` | `/api/boards` | 真实板块（`category=概念/风格/全部`，`q` 搜索）；数据来自 `infoharbor_block.dat`，缓存 10 分钟 |
| `GET` | `/api/boards/{code}/members` | 板块成分股（`sh600519` 形式），供实时推送挑选 |
| `GET` | `/api/selfcheck` | 自检：数据库可写、数据源连通、备份新鲜度 |
| `POST` | `/api/selfcheck/fix` | 一键修复 `{"action":"gateway"\|"clear_cache"\|"backup"}`，写入审计 |
| `GET` | `/api/stocks/search` | 代码/中文名称搜索（名称索引启动预热，缓存 10 分钟） |
| `GET` | `/api/stocks/{code}` | 个股摘要与 7 类明细 |
| `GET` | `/api/export/{dataset}` | 统一导出 CSV；可选 `from`/`to`（`YYYY-MM-DD`，含端点，可只传一端）按各数据集业务日期过滤；新闻优先用完整发布日期，缺失或不完整时按首次发现日期；非法或倒置区间返回 400；多数据集或 `format=zip` 打包，带 RFC 5987 中文文件名；原有 `limit`/`offset` 仍有效 |

错误响应统一为 `{"error":{"code","message","hint"}}`；`hint` 是给普通用户的下一步建议，
前端只展示 `message` 与 `hint`，不解析错误码。

CSV 导出带 UTF-8 BOM，字段按 RFC 4180 转义，便于 Excel 直接打开。

`/api/data/stream` 只读本地 `change_log`，不占用 7709 连接，也不需要 `--stream-conns`；它的
`since_seq` 与 `GET /api/data/changes` 是同一个游标，客户端断线后从最后收到的 `next_seq` 续订即可。
`subscribe` 带 `snapshot=true` 时先回一条 `data.snapshot`（水位/状态）；`task.subscribe` 后按运行状态
变化推送 `task.progress` / `task.finished`。单次 tick 发送达到上限时补一条 `stream.lagged`（含
`next_seq`），客户端应从该游标继续。
`poll_ms` 取 `250..60000`，默认为 1000。实时行情推送仍是独立的 `/api/stream`（需要预留连接）。

`/api/catalog` 由 `etdx_tools::catalog` 从注册表生成：RPC 方法按 `f10.*` 归到 7615，其余归到
7709；MCP 的 `data_*` 归到 local。`missing` 条目只列计划项，不计入可用计数；当前全部条目为 `available`（322 条），`index_close` 改走 7709 指数日线后不再是 `partial`。`catalog::validate()` 在测试中强制“每个注册方法/工具恰好一条目录项”，新增方法
而未登记会直接失败。

`/api/sql` 用**独立的只读连接**（`SQLITE_OPEN_READ_ONLY`）打开同一个数据库文件，写语句由
SQLite 引擎直接拒绝，不依赖字符串黑名单；另加单语句校验、500 行截断与 5 秒 watchdog 中断。
审计只记录语句摘要（前 500 字符），不记录结果集。数据写入始终只走采集任务，保证来源可溯源。

## 采集语义

- **分片**：`params.codes` 按 `shard_size` 切片，分片键为 `codes:<首个代码>`；没有 `codes` 时整体作为一片。
- **执行**：每片一次网关调用，`timeout_ms` 超时，失败按 `retry` 重试（250ms 递增退避）。
- **并发**：按 `concurrency` 分批并发，批次之间检查取消与暂停标志。
- **模式**：
  - `full`：按模板请求，不注入窗口，成功后记 `last_full_at`。
  - `incremental`：读取 `dataset_state.watermark`，自动注入 `start = 水位 - overlap_days`、`end = 今日`；没有水位时按模板跑第一次。
  - `backfill`：不读水位，必须显式提供窗口起点（`start_param` 或 `anchor_param`），否则运行前直接失败。
  - `refresh`：只取最新一页/最新报告期，不注入历史窗口。
- **窗口声明**：任务可在 `params.window` 声明参数名；未声明时按常见形状推断（K 线用 `anchor_date`，F10/资讯/资金流用 `start_date`/`end_date`）：

  ```json
  {"window": {"start_param": "start_date", "end_param": "end_date", "end": "today"}}
  ```

  该 `window` 块只用于编排，不会发给网关；任务里显式写的起止参数优先，控制台不覆盖。
- **续跑与暂停**：`POST /api/runs/{id}/pause` 在当前批次结束后把运行置为 `paused`，不推进水位、不计失败；`POST /api/runs/{id}/resume` 新建运行并跳过上一运行已 `success` 的分片/页。控制台手动、批量、续跑与调度器触发的运行共用同一组取消/暂停标志，调度运行同样可以暂停。
- **记录上限**：`max_records > 0` 时在分片边界停止，并写 `collect.max_records` 审计。
- **覆盖对账**：`GET /api/datasets/{dataset}/coverage` 用交易所日历对比已存日期；K 线需 `code`，资讯按发布日期，其余数据集明确返回不支持。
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
  任一分片失败 → `failed` 且记录 `n/m shards failed`；暂停 → `paused`，保留水位与已完成分片，可续跑。
  部分成功不记为成功。

## 新闻采集

数据集以 `news.` 开头时，执行器不再走通用“一片一次调用”的路径，而是进入专用分页循环
（解析 `result_sets`、去重、判停、水位、可选正文）。

- **作用域**：任务用 `params.news_scope` 声明：

  ```json
  {"kind": "home", "tab": 3}
  {"kind": "channel", "channel": 201}
  {"kind": "company", "code": "000034", "section": "announcements"}
  ```

  `section` 可取 `announcements` / `news` / `roadshows` / `digest`。旧的“dataset + method + 扁平参数”
  写法仍然兼容。
- **播种**：`POST /api/news/seed` 为 8 个首页栏目和已启用频道各建一个**停用**任务，已存在的
  `scope_key` 跳过；不会在启动时自动外呼。
- **去重**：唯一键 `(source, scope_key, article_key)`；重复只更新 `last_seen_at`，标题/摘要/链接
  变化才写 `change_log`。
- **分页与检查点**：命中 `max_pages`、暂停或取消时保存当前页检查点并保留水位；续跑从下一页开始，
  不会重复请求已成功页。自然结束（空页/全部已见/早于水位/单页）才推进水位。
- **正文**：默认关闭。只有 `news.body.enabled=1` 且 `news.body.detail_type` 非空时才调用
  `f10.detail` 抓正文；未配置类型时不猜，写 `news.body_unknown` 审计，只保留摘要。
- **分类**：成功采集后自动执行一次规则分类；暂停/取消/失败不触发。

正文类型必须来自实测来源（例如热点题材用 `sjqd`），不同列表可能不同；没有确认前不要开启。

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

## 备份与恢复

备份写在数据库同级的 `backups/` 目录，随便携目录一起迁移。恢复前无条件再拍一张
`console-before-restore-<epoch>.db`：误选文件的代价是一次点击，而重新采集一整天的代价远高于一份快照。
采集任务运行中拒绝恢复（409），避免把数据库从写入方脚下换走；恢复成功后连接池里的旧连接仍持有旧页，
接口返回 `restart_recommended=true`，重启控制台即可全部生效。`POST /api/backup`、`GET /api/backups`、
`POST /api/restore` 三个动作都写 `audit_log`（`db.backup` / `db.restore`）。

## 保留策略

`settings` 中的键与默认值：

| 键 | 默认 | 作用 |
| --- | --- | --- |
| `data.retention.raw_days` | 7 | `collected_payloads` |
| `data.retention.snapshot_days` | 30 | `quote_snapshots` |
| `data.retention.news_days` | 365 | 新闻文章与正文共用 |
| `data.retention.audit_days` | 90 | `audit_log` |
| `data.retention.change_keep` | 10000 | `change_log` 保留条数 |
| `data.retention.ticks_days` | -1 | `trade_ticks`（默认保留） |
| `data.retention.ticks_days_watch` | 60 | 自选代码的 `trade_ticks` |
| `data.retention.minutes_days` | 365 | `minute_bars` |
| `data.retention.klines_days` | -1 | K 线（默认保留） |

`days < 0` 表示该类别不清理；清理后执行 `PRAGMA incremental_vacuum`。

任务上的 `retention_days` 在清理时也会生效：按该任务运行最近写入的行（`run_id` 归属该任务）删除超出天数的数据，覆盖原始载荷、快照、K 线/分时/逐笔、F10/公司信息、债券/基金/财务/资金变化与新闻等带 `run_id` 的表；其他任务写入、无 `run_id` 或任务已删除的遗留行仍交给全局策略。逐笔自选代码继续按 `max(任务天数, data.retention.ticks_days_watch)` 的更长窗口保留。清理报告中的 `task_rows` 是任务级清理删除的总行数。

## 数据表

`schema_migrations`、`settings`、`collection_tasks`、
`collection_runs`、`dataset_state`、`dataset_expectations`、`collection_checkpoints`、`collected_payloads`、
`quote_snapshots`、`kline_bars`（视图，底层 `kline_bars_v2` + `kline_bars_legacy`）、`minute_bars`、`trade_ticks`、`f10_documents`、
`financial_snapshots`、`capital_changes`、`financial_reports`、`financial_archives`、
`news_channels`、`news_articles`、`news_bodies`、`news_categories`、`news_article_tags`、`news_classify_rules`、
`watch_codes`、`change_log`、`mcp_tools`、`mcp_call_log`、`audit_log`。

`admin_users` 与 `admin_sessions` 是 3.4.8 之前登录体系留下的历史表，代码中已无任何读写。
schema v6 迁移会 `DROP TABLE IF EXISTS` 把两者删掉；升级前 `Store` 会在数据库旁写入
`<库名>.pre-v6.bak`，删除不可撤销时仍有一份可回退的副本。

schema 版本当前为 **14**，迁移只向前。v3–v6 增加财务/股本/索引与运行分片快照；
v7 增加数据集尝试与新鲜度字段、`dataset_expectations`；v8 增加 `watch_codes`、行情明细保留策略与索引清理；
v9 增加资讯分类字典/标签/规则与未分类视图；v10 把 `kline_bars` 重建为双时态表（`kline_bars_v2` + 视图）；
v11 增加载荷压缩（`payload_enc` / `payload_raw_bytes`）；v12 播种资讯分类开关；
v13 允许 `dataset_state.status='paused'`，使暂停不再被记为失败；
v14 删除已不再读取的遗留设置键 `data.retention.news_body_days`（新闻列表与正文统一使用 `news_days`）。
升级前自动写 `<库名>.pre-vN.bak`，已有快照则复用。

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
  没有报告期字段；需要分报告期报表请走 `etdx.financial` 的 gpcw 文件，控制台暂不接入。
- **取消与暂停是合作式的**：都在批次之间生效，在途请求会跑完并保留已取数据；取消记为 `cancelled`，
  暂停记为 `paused` 且不推进水位，可从暂停点续跑。
- **MCP 调用日志**：Rust 版 `etdx-mcp` 每次 `tools/call` 都写 `mcp_call_log`（工具名、参数摘要、
  耗时、成功与否、错误码），并在调用前读取 `mcp_tools` 的启停状态，被停用的工具直接返回
  `-32602`。控制台只代理网关 RPC，不会自动产生工具调用记录。
- **无账号体系**：没有用户、角色、会话与登录接口；面向本机单人使用，所有变更在 `audit_log`
  里记为 `local`。
- **仅回环**：默认绑定 `127.0.0.1`，`--bind` 传非回环地址会以退出码 2 拒绝启动。未内置 TLS，
  也没有可为反向代理放开的鉴权层——不要把它暴露到局域网。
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
