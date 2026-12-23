# 本地控制台

`etdx-console` 是 Easy-tdxquant 自带的本机管理控制台：单进程 axum 服务，内嵌数据面，
用一个 SQLite 文件保存采集任务、运行记录、原始载荷、新闻、MCP 工具状态与审计日志。

默认只监听 `127.0.0.1:8787`，供本机浏览器使用；它不是面向公网的多租户后台。

## 定位

- **采集编排**：把「代码 → 网关方法」拆成分片，按超时/重试/并发执行，落库并记录水位。
- **数据浏览**：查看原始载荷、K 线、快照、新闻，并导出 CSV。
- **决策台（P0 规则 + P1 本地研判 + P2 回放/简报 + P3 本地问答/提醒/纸面组合 + T1 网关汇总/自动调度/历史回填/本地导入）**：从 `market_daily_fact` 与指数日线计算确定性规则结果（相位/方向/象限/否决/硬门/允许动作），并提供本地离线研判、回放、简报、受限只读问答、本地规则事件提醒、纸面仓位对照、收盘后网关手动/定时汇总、历史区间回填与本地 JSON 导入 T1 事实/指数日线，见 [`DECISION_CONSOLE.md`](DECISION_CONSOLE.md)。
- **运行治理**：调度、取消、保留清理、审计。
- **数据面代理**：可直接调用与 HTTP 网关相同的 305 个方法。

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

桌面控制台采用本地面板（Local Data Desk）布局：左侧按「值守 / 情报 / 数据」分组导航，底部固定设置与可展开的高级工具，顶栏常驻管线心跳、版本/schema、更新时间与主题切换；按 `Ctrl/⌘+K` 可打开命令面板搜索并跳转页面或工具，也可直达设置的数据、限流、LLM 增强、备份与自检分区。界面支持深色/浅色两套完整 token（选择保存在本机 `localStorage`），窄屏时导航收为抽屉。页面样式延续炭黑底、琥珀强调、A 股红涨绿跌与等宽诊断数值。
EXE，缺少产物时该步骤直接失败。

```bash
cd crates/etdx-console/web-src
npm ci
npm run build          # 产出 dist/index.html（单文件，约 615 KB）
```

控制台没有账号体系：只允许绑定本机回环地址（`--bind` 传非回环地址会拒绝启动），
浏览器模式每次启动生成一次性令牌，首次打开带令牌的地址后写入 Cookie 即可使用。

采集页是四分区工作台，Tab 状态写入 URL（`#/collect?tab=runs&run=123` 可直接打开某次运行）：

- **任务**：采集套餐、调度时间线、任务搜索/筛选/排序、批量启停/运行/删除、复制任务、三步新建向导（模板 → 字段与预检 → 预览）；任务表展示最近运行结果与下一次触发时间，支持可选列显示与舒适/紧凑密度切换。
- **运行**：按任务/状态/触发方式/时间范围（今天、近 7 天、近 30 天或自定义日期）筛选与分页；运行详情抽屉展示分片成功/失败/待处理统计、失败分片错误、原始错误与水位前后，并支持暂停/取消/续跑/再次运行。
- **数据状态**：按健康状态与数据集筛选，展示判定原因、期望窗口、最后尝试时间；可按交易日历查询 K 线/新闻覆盖率并跳转对应任务补齐；支持播种新闻任务。
- **保留**：只读展示全部 9 项保留策略（`-1` 显示“永久”），二次确认后立即清理并展示清理报告与 vacuum 结果。

未保存的任务编辑在关闭抽屉前会提示确认；时间统一按本机本地时区显示。

决策页路由 `#/decision`，六个 Tab（今日/研判/历史/组合/规则/数据）同样同步 URL；展示规则输出、
证据与事实快照，并提供研判稿（追加式研究记录、引用与策略校验，默认本地离线；可在设置启用
可选 OpenAI 兼容模型后用于研判与只读问答，不改规则或下单）。今日页附只读问答（默认本地固定意图；
可显式勾选外部模型）与本地规则事件提醒（只读派生 + 可选浏览器通知，无远程推送）；研判页下方附本地确定性盘后/盘前简报（手动生成、可选定时开关）；历史页下方附 D40 纸面回放：
必填事前登记，双模式/双基准与分年/覆盖审计，追加保存回放记录并支持 JSON/CSV 导出；
组合页为本地手工纸面仓位（按交易日 CRUD、对照当日规则 action cap、展示常量提醒）。
详细口径、接口与限制见 [`DECISION_CONSOLE.md`](DECISION_CONSOLE.md)。

电报页路由 `#/telegraph`，展示财联社 7×24 与新浪财经 7×24 快讯：分为「实时电报」与「已采集」两个 Tab。
实时页可在财联社 / 新浪 7×24 间切换；财联社支持全部/加红/公司/看盘/港美股/基金/提醒分类筛选、关键词过滤、
仅看加红、手动/60 秒自动刷新，以及按 `next_last_time` 游标加载更早电报；新浪按 `page` 分页加载下一页。
刷新后新到达的电报会标记「新」，页面顶部展示当前来源的限流/重试/冷却诊断，并可一键启用或暂停对应定时采集。电报中的个股胶囊可点击，直接带 `code` 与来源参数跳到「我的数据」个股详情（`#/data?code=...&from=telegraph`），详情页可返回电报；电报的 Tab、来源、分类、关键词、仅看加红与自动刷新状态保存在 `#/telegraph?...` 查询串中，返回时自动恢复。
「已采集」Tab 支持来源、分类、资讯分类、关键词、日期检索（3 个字符以上关键词走 FTS5 trigram 全文索引，
更短关键词回落 `LIKE`）、分类结果/重要度展示、正文详情，以及按当前筛选导出 CSV。实时卡片、已采集列表与详情都会展示
接口/落库的个股标签胶囊，点击同样跳到「我的数据」个股详情（A 股代码自动去掉交易所前缀）。电报正文直接来自接口，
不依赖 `f10.detail`；财联社电报图片通过本地 `GET /api/news/media` 按需缓存后展示（失败回退原图）。我的数据页选中个股后，也会用该股名称检索已入库新闻/电报并展示「相关快讯与电报」；
决策台「今日」页展示当日本地已落库新闻/电报的只读上下文，不参与规则计算。

我的数据页路由 `#/data`：搜索并选中个股后，除原有 7 类明细、日期范围导出、补齐任务与相关新闻外，还展示 **核心画像**（名称/市场/行业/地区/上市日期/股本/股东户数/证券类别/主题概念）、**最新财务指标**、**估值快照**、**财务报表（资产负债表/利润表/现金流量表）**、**主营业务构成**、**股本结构/股东户数/分红方案**、**股本变动与回购**、**限售解禁** 与**数据完整度**；缺失字段与缺失报表类型明确列出，抓取超过 7 天标记为较旧，读取仅查本地规范化投影、不访问网关。页面可直接导出画像/财务指标/估值/财务报表/主营构成/股本/股东户数/分红/股本变动/回购/限售流通/解禁明细，并可点「重建本地投影」从已有本地 F10 文档与财务快照重算。

市场雷达页路由 `#/market`，十个 Tab（市场情绪/板块热度/指数板块/涨停池/跌停池/昨日涨停/历史复盘/盘口异动/人气榜/个股工具）按需查询公开行情源：
财联社市场情绪/涨停原因/板块热度/轮动/今日风口/主线/行业板块/个股 K 线与分时，开盘啦情绪/板块排行/历史成分股/历史涨跌停/涨停梯队/盘面梳理/涨停复盘，东方财富涨跌停池/盘口异动/指数行情/板块排行/成分股/个股所属板块，同花顺人气榜，以及问财自然语言选股。只加载当前页签（历史复盘只加载当前子视图，个股工具只在手动提交后查询），不做自动轮询；
页面顶部展示统一限流/重试/冷却与缓存命中/合并计数诊断，手动刷新会失效对应客户端查询；默认不自动轮询，可选关闭 / 60 秒 / 180 秒自动刷新，开启后仅在页面可见时刷新当前激活 Tab 的查询与状态，不自动提交问财，页面隐藏时暂停计时。服务端同 key 并发请求合并、失败不缓存，进程内缓存最多 256 条。问财依赖第三方 Cookie 服务，仅手动触发并受共享限流器约束。详细来源、字段与限制见 [`MARKET_RADAR.md`](MARKET_RADAR.md)。

## Windows 单文件版

`etdx.exe` 是单文件程序。无参数启动时，它在本进程内用后台运行时启动控制台服务（监听 `127.0.0.1`，端口从 8787 起取第一个空闲值，数据库落在 `%APPDATA%\etdx\console.db`），前台线程用内嵌 WebView2 打开该页面。窗口里是 8 个常用视图（首页、市场雷达、决策台、电报、采集、我的数据、接出、设置）加 7 个高级视图（运维与日志、行情大屏、MCP、操作审计、接口目录、RPC 控制台、SQL 查询），没有额外的原生工具栏。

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
| `GET` | `/` | 控制台页面（常用：首页/市场雷达/决策台/电报/采集/我的数据/接出/设置；高级：运维与日志/行情大屏/MCP/操作审计/接口目录/RPC 控制台/SQL 查询） |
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
| `POST` | `/api/news/seed` | 按 8 个首页栏目 + 已启用频道 + 财联社 7×24 全部分类 + 新浪 7×24 播种停用任务；公共新闻任务默认 `interval 5m`、`max_pages=5`；已存在的 `scope_key` 跳过 |
| `GET` | `/api/news/telegraph` | 财联社 7×24 电报实时页：`category`（空/`red`/`announcement`/`watch`/`hk_us`/`fund`/`remind`）、`last_time`（Unix 秒游标）、`rn`（1–50，默认 20）；代理内嵌网关 `news.cls_telegraph` |
| `GET` | `/api/news/telegraph/status` | 财联社限流/重试/冷却诊断与最近成功/错误时间；代理 `news.cls_diagnostics` |
| `GET` | `/api/news/sina` | 新浪财经 7×24 实时页：`page`（默认 1）、`rn`（1–50，默认 20）；代理内嵌网关 `news.sina_7x24` |
| `GET` | `/api/news/sina/status` | 新浪限流/重试/冷却诊断；代理 `news.sina_diagnostics` |
| `GET` | `/api/news/telegraph/history` | 已采集电报检索：`source`（空/`cls`/`sina`）、`category`、`news_category`（规则分类前缀）、`keyword`（≥3 字符走 FTS5，短词走 `LIKE`）、`from`、`to`、`limit`（1–200，默认 50）、`offset`；返回 `{items,total,limit,offset}`，每条附 `source`、分类结果 `news_category`、`importance` 与个股标签 `stocks`（`code`/`name`/`change_percent`，无为空数组） |
| `GET` | `/api/news/telegraph/{id}` | 已采集电报详情：元数据、来源、分类结果、正文（`cls_content` 或 `sina_content`）与个股标签 `stocks`（无为空数组）；不存在返回 404 `telegraph_not_found` |
| `GET` | `/api/market/emotion` | 市场情绪（财联社）：市场温度、涨跌分布、涨停梯队等；代理 `market.emotion`，缓存 15 秒 |
| `GET` | `/api/market/sector-heat` | 板块热度排行（财联社）；代理 `market.sector_heat`，缓存 15 秒 |
| `GET` | `/api/market/sector-rotation` | 板块轮动（财联社）：`days` 1–10，默认 4；代理 `market.sector_rotation`，缓存 15 秒 |
| `GET` | `/api/market/limit-up` | 涨停池（东方财富）：`date=YYYYMMDD` 或 `YYYY-MM-DD`，留空取上海当日；代理 `market.limit_up_pool`，缓存 15 秒 |
| `GET` | `/api/market/limit-down` | 跌停池（东方财富）：`date` 同上；代理 `market.limit_down_pool`，缓存 15 秒 |
| `GET` | `/api/market/yesterday-limit-up` | 昨日涨停表现（东方财富）：`date` 同上；代理 `market.yesterday_limit_up`，缓存 15 秒 |
| `GET` | `/api/market/hot-rank` | 同花顺人气榜：`limit` 1–100，默认 100；只返回榜单字段，不追加逐股行情请求；缓存 60 秒 |
| `GET` | `/api/market/zt-reasons` | 当日涨停原因（财联社）；代理 `market.zt_reasons`，缓存 15 秒 |
| `GET` | `/api/market/status` | 市场雷达限流/重试/冷却诊断；代理 `market.diagnostics`，不缓存；附带 `cache_entries` / `cache_hits` / `cache_misses` / `cache_coalesced` |
| `GET` | `/api/market/emotion-kph` | 开盘啦市场情绪：`date` 可选（缺省/上海今日走实时，历史日期走历史接口）；代理 `market.emotion_kph`，缓存 15 秒 |
| `GET` | `/api/market/kph/sector-ranking` | 开盘啦板块排行：`date`、`zs_type=industry\|region\|selected`、`limit` 1–200（默认 50）；代理 `market.kph_sector_ranking`，缓存 15 秒 |
| `GET` | `/api/market/kph/sector-stocks` | 开盘啦板块历史成分股：`plate_id` 必填、`date` 必填且早于上海今日；代理 `market.kph_sector_stocks`，缓存 300 秒 |
| `GET` | `/api/market/kph/limit-history` | 开盘啦历史涨跌停/风标池：`date` 必填且早于上海今日、`kind=limit_up\|limit_down\|wind_vane`、`limit` 1–500（默认 50）；代理 `market.kph_limit_history`，缓存 300 秒 |
| `GET` | `/api/market/kph/limit-ladder` | 开盘啦涨停梯队：`date` 可选；代理 `market.kph_limit_ladder`，缓存 15 秒 |
| `GET` | `/api/market/kph/market-review` | 开盘啦盘面梳理：`date`、`st` 1–100（默认 30）、`page` 1–100（默认 1）；代理 `market.kph_market_review`，缓存 15 秒 |
| `GET` | `/api/market/kph/limit-resumption` | 开盘啦涨停复盘：`date` 必填且早于上海今日、`st` 1–100（默认 100）、`page` 1–100（默认 1）；代理 `market.kph_limit_resumption`，缓存 300 秒 |
| `GET` | `/api/market/cls/wind` | 财联社今日风口；代理 `market.cls_wind`，缓存 30 秒 |
| `GET` | `/api/market/cls/wind-stocks` | 财联社风口个股：`plate_code` 必填；代理 `market.cls_wind_stocks`，缓存 30 秒 |
| `GET` | `/api/market/cls/mainline` | 财联社盘面主线；代理 `market.cls_mainline`，缓存 30 秒 |
| `GET` | `/api/market/changes` | 东方财富盘口异动：`change_type`（默认 8201）、`filter_st`（默认 true）、`limit` 1–2000（默认 200）；代理 `market.em_changes`，缓存 15 秒 |
| `GET` | `/api/market/changes/detail` | 东方财富个股异动详情：`code`、`market` 必填，`date` 可选；代理 `market.em_change_detail`，缓存 60 秒 |
| `GET` | `/api/market/em/index-quotes` | 东方财富指数行情：`all`（默认 false 默认六大指数，true 全部）；代理 `market.em_index_quotes`，缓存 15 秒 |
| `GET` | `/api/market/em/sectors` | 东方财富板块排行：`sector_type=industry\|concept\|industry_l1\|industry_l2\|industry_l3`；代理 `market.em_sectors`，缓存 15 秒 |
| `GET` | `/api/market/em/sector-stocks` | 东方财富板块成分股：`sector_code` 必填；代理 `market.em_sector_stocks`，缓存 60 秒 |
| `GET` | `/api/market/em/stock-belongs` | 东方财富个股所属板块：`codes` 必填（逗号/空格分隔，最多 50 个）；代理 `market.em_stock_belongs`，缓存 300 秒 |
| `GET` | `/api/market/cls/sector-industry` | 财联社行业板块；代理 `market.cls_sector_industry`，缓存 30 秒 |
| `GET` | `/api/market/cls/stock-kline` | 财联社个股 K 线：`stock_code` 必填、`kline_type=daily\|weekly\|monthly\|yearly`、`limit` 1–500、`offset` 0–100000；代理 `market.cls_stock_kline`，缓存 60 秒 |
| `GET` | `/api/market/cls/stock-timeline` | 财联社个股分时：`stock_code` 必填；代理 `market.cls_stock_timeline`，缓存 15 秒 |
| `GET` | `/api/market/wencai` | 问财自然语言选股：`query` 必填（≤200 字符）、`page` 1–100、`perpage` 1–100；代理 `market.wencai_query`，缓存 60 秒；仅手动查询 |
| `GET` | `/api/news/media` | 财联社电报图片本地缓存：`url` 必填且仅接受 `https://cls.cn` 或其子域名的绝对地址；命中返回缓存字节，未命中按需拉取并校验栅格图片魔数后写入 `news_media_cache`；响应含 `content-type`、`x-media-cache: hit\|miss`、`nosniff` 与沙箱 CSP；非法 URL 400 `invalid_media_url`，拉取失败 502 `media_fetch_failed`，非图片/超限 502 `unsupported_media_type`/`media_too_large`；不写审计、不调用外部模型 |
| `GET` | `/api/decision/news` | 决策台只读新闻/电报上下文：`date=YYYY-MM-DD`（缺省为上海当日）、`limit`（1–30，默认 8）；返回当日已落库文章、分类计数、`policy` 与免责声明；不参与规则计算、不调用外部模型、不下单 |
| `POST` | `/api/news/channels/{source}/{channel_id}/toggle` | 启用或停用渠道 |
| `DELETE` | `/api/news/channels/{source}/{channel_id}` | 删除渠道 |
| `GET` | `/api/news/categories` | 资讯分类字典 |
| `GET` | `/api/news/classification` | 已分类/未分类统计 |
| `POST` | `/api/news/classify` | 对未分类文章执行一次规则分类 |
| `GET` `POST` | `/api/watchlist` | 实时行情自选列表 / 新增 |
| `DELETE` | `/api/watchlist/{code}` | 移除自选 |
| `GET` | `/api/decision/day` | 指定/最新交易日决策；`date=YYYY-MM-DD`，只读规则引擎输出（相位/方向/位置/象限/Veto/硬门/动作）；无事实 404，目标事实未到 `available_at` 409 |
| `GET` | `/api/decision/history` | 决策历史摘要：`from`/`to`（`YYYY-MM-DD`）、`limit` 1–200、`offset`；只重算当时可用事实，未到可用时间的日期跳过并计 `unavailable` |
| `GET` | `/api/decision/rules` | 规则版本/参数/规则目录/阶段预算/禁用 band/人工红线与边界说明 |
| `GET` | `/api/decision/readiness` | 决策输入就绪：市场日事实数量/最新日/缺失字段与上证指数日线可用性 |
| `POST` | `/api/decision/ask` | 只读问答；请求 `{question, date?, provider?, include_news?, include_market?}`。默认本地固定意图（决策/Veto/缺口/硬门/规则解释），不支持的问题返回 `intent:"unsupported"`；显式 `provider:"openai_compatible"` 且设置启用时调用外部模型，可附带本地新闻/市场缓存上下文（引用 `news:`/`market:`），输出经引用/政策校验，返回 `intent:"llm"`、`policy.external_model:true` 与 `context` 计数；未启用 `400 llm_disabled`，未配置 `400 llm_not_configured`，本地 provider 带上下文 `400 llm_context_requires_external`，预算/冷却 `429 llm_daily_limit`/`llm_cooldown`，政策拒绝 `422 llm_policy_rejected`；不写审计、不下单 |
| `GET` | `/api/decision/llm` | 可选 LLM 增强状态（不含密钥）：`enabled`/`ready`/`base_url`/`model`/`api_key_env`/`api_key_configured`/超时/输出/限流/重试/代理、每日调用与 token 上限、冷却、上下文配置、`prompt_version`、`usage_today`、`cooldown_remaining_seconds`、`budget_exhausted` 与边界说明 |
| `GET` | `/api/decision/llm/calls` | 最近模型调用元数据列表（`limit` 1–100 默认 20）；只含任务/模型/状态/token/耗时/时间，不含提示词、密钥或响应正文 |
| `POST` | `/api/decision/llm/test` | 发送一条最小连接测试请求（不携带本地数据），成功返回 `{ok,model,latency_ms,echo,boundary}`；沿用 LLM 错误码与限流/预算/日志约束 |
| `POST` | `/api/decision/research/compare` | 临时对比本地/外部模型研判草稿（不落库）；`mode=team` 时外部侧执行 7 角色流程（市场基本面/新闻舆情/多方/反方风险/保守风险评审/进取风险评审/研判经理），并读取本地历史研判记忆（`research:<id>`，最多 2 篇）与跨交易日相似规则情境（`regime:<date>`，最多 2 例，含可用时的后续指数表现反思）；返回两侧声明/引用差异 `diff` 与 `policy.persisted:false`；外部调用仍受限流/预算/冷却约束 |
| `POST` | `/api/decision/research/stream` | 外部模型 SSE 流式预览（不落库，仅外部 provider，支持 `mode` 为 `explain`/`digest`/`team`）：`meta`/`role`（team 角色进度）/`delta`（未校验实时草稿，team 为经理稿增量）/`done`（已校验草稿）/`error` 事件；team 为 7 次调用，仍受限流/预算/冷却/元数据日志约束，连接关闭取消上游流 |
| `GET` | `/api/decision/alerts` | 本地规则事件提醒（只读派生）：`date=YYYY-MM-DD` 可选；返回严重/提醒/事件计数与事件列表（硬门触发/跳过、Veto、阶段/象限切换、数据缺口）；不写库/审计、不调用外部模型；浏览器通知仅在页面打开且用户授权时生效 |
| `GET` | `/api/decision/paper` | 本地纸面组合：`date=YYYY-MM-DD` 可选；返回当日规则上下文、仓位与 `summary`（`empty`/`within_cap`/`over_cap`/`cap_unknown`、action cap 对照、展示常量提醒）；只读 |
| `POST` | `/api/decision/facts/sync` | 网关汇总 T1 事实（无请求体）：交易日 15:05（Asia/Shanghai）后或非交易时段，从本地网关读取涨跌停明细、上证指数日线、A 股列表/停牌/快照与昨日涨停股日线，按 D27/D36 计算最新收盘交易日事实并单事务写 `market_daily_fact`/`kline_bars` 与 `decision.fact.sync` 审计；F10 概况缺失/不完整时调用 `helpers.market_stat` 补全目标日涨跌家数/成交额（不覆盖已有 F10 值，`diagnostics`/`inputs.summary_source` 标明来源）；其余缺失/不完整字段留空并返回 `diagnostics`；交易时段 409 `market_session_open`，数据未稳定 409，网关错误 502；不改规则/门控、不调用外部模型、不下单 |
| `POST` | `/api/decision/facts/backfill` | 历史区间回填 T1 事实：请求体 `{start_date, end_date, skip_existing?: true}`，仅上海今天之前的历史交易日、单次最多 60 个自然日；读取历史指数日线、F10 涨跌停与昨日涨停股历史日线，按 D27/D36 计算并单事务写 `market_daily_fact`/`kline_bars` 与 `decision.fact.backfill` 审计；`big_loss_count` 恒留空并写诊断；`skip_existing` 默认跳过已有事实、`false` 才覆盖；返回逐日结果与诊断；非法日期/区间 400，网关失败 502 且不写库 |
| `POST` | `/api/decision/facts/import` | 本地导入 T1 市场日事实（`facts`）与/或 `sh000001` 指数日线（`index_bars`）：校验后单事务写 `market_daily_fact`/`kline_bars` 并写 `decision.fact.import` 审计；返回新增/更新、缺失核心字段与 `same_day_unavailable`；不改规则/门控、不调用外部模型、不下单 |
| `GET` | `/api/decision/layers` | 读取 T2–T4 分层事实（正式 v1 列集）：`date=YYYY-MM-DD` 可选，省略取三表最新日；返回题材日事实、个股涨停日事实、百日新高板块日事实、计数与缺失字段汇总；`stock_limits` 含可选 `theme_code`；只读、不写审计、不调用外部模型 |
| `POST` | `/api/decision/layers/import` | 本地显式导入 T2–T4 分层事实：请求体 `{source?, themes?, stock_limits?, new_high_leaders?}`，至少一类；`stock_limits` 可带可选 `theme_code`；单事务 upsert 三表并写 `decision.layer_facts.import` 审计；非法字段/重复主键/超限 400 且整批不写入；不推导缺失字段/题材归属、不改规则/门控、不调用外部模型、不下单 |
| `GET` | `/api/decision/layers/rules` | T2–T4 正式诊断 v1（只读派生）：`date=YYYY-MM-DD` 可选，省略取三表最新日；按正式 v1 规则/参数输出 R-L-01~04、R-T-01~04、R-S-01~02 诊断状态/证据/缺失输入，R-S-03~07 未纳入 v1、为 `not_enabled`；`diagnostic_only:true`，不参与动作许可/门控/摘要/回放/纸面/问答，不写库/审计、不调用外部模型、不下单；非法日期 400，无事实 404 `layer_facts_no_data` |
| `POST` `PUT` `DELETE` | `/api/decision/paper/positions` / `/{id}` | 本地纸面仓位草稿 CRUD：`POST {trade_date, code, name?, theme?, weight_pct, note?}`，`PUT` 改 `code/name/theme/weight_pct/note`，`DELETE` 删除；写 `decision_paper_positions` 与 `decision.paper.position.*` 审计，不改事实/规则/门控、不下单；重复代码 409 `paper_position_exists`，不存在 404 `paper_position_not_found`，总权重 >100% 400 |
| `GET` `POST` | `/api/decision/research` | 研判运行列表（`trade_date`、`limit` 1–50 默认 20）/ 生成研判稿（`trade_date?`、`provider?` 默认 `local_explainer`，可选 `openai_compatible`、`idempotency_key?` ≤128）；外部模型需设置启用并配置完成，输出经引用/政策校验；新建 201 并写审计，幂等重放 200 `reused:true` |
| `GET` | `/api/decision/research/{id}` | 单次研判详情：运行、报告、逐条声明与解析后的引用、步骤与工具轨迹与 `policy`（provider/external_model）；不存在 404 `research_run_not_found` |
| `GET` `POST` | `/api/decision/replay` | D40 纸面回放列表（`limit` 1–50 默认 20）/ 登记并运行（`from?`、`to?`、`pre_registration` 必填 ≤2000）；新建 201 并写审计，无 T+1 收益 409 `decision_replay_no_returns`，无事实 404 `decision_no_data` |
| `GET` | `/api/decision/replay/{id}` | 单次回放详情：登记信息与聚合结果（双模式/双基准/分年/覆盖审计）；不存在 404 `decision_replay_not_found` |
| `GET` | `/api/decision/replay/{id}/export` | 导出回放 `format=json\|csv`（默认 json），附件下载；CSV 为双基准/双模式整体与分年指标表；非法 format 400 |
| `GET` `POST` | `/api/decision/briefs` | 简报表（`kind` 可筛选、`limit` 1–50，含 `provider`/`citations`）/ 手动生成 `{kind:"post_close"\|"pre_open", date?, provider?}`；同键复用 200 `reused:true`，新建 201 并写审计；外部模型手动失败不回退 |
| `GET` | `/api/decision/briefs/{id}` | 单条简报详情；不存在 404 `decision_brief_not_found` |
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
| `GET` | `/api/data/news` | 新闻（`dataset` `source` `scope_key` `category` 分类前缀 `cls_category` `keyword` `from` `to` `limit` `offset` `format=csv`）；返回 `{items,total,limit,offset}`，每条附分类结果与 `has_body` |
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
| `GET` | `/api/stocks/{code}` | 个股原始表摘要与 7 类明细 |
| `GET` | `/api/stocks/{code}/overview` | 个股核心画像、最新财务指标/估值与完整度（只读本地投影，空数据也返回 200 与空状态） |
| `GET` | `/api/stocks/{code}/financials` | 财务期间与规范化指标分页（`limit`/`offset`，按报告期倒序） |
| `GET` | `/api/stocks/{code}/valuation` | 估值快照分页（`limit`/`offset`，按日期倒序） |
| `GET` | `/api/stocks/{code}/statements` | F10 三大报表规范化单元格（可选 `report_type=zcfzb\|lyb\|xjllb`，`limit`/`offset`，按报告期倒序）；非法报表类型 400 |
| `GET` | `/api/stocks/{code}/share-capital` | F10 股本结构快照分页（`limit`/`offset`，按截止日期倒序） |
| `GET` | `/api/stocks/{code}/shareholder-counts` | F10 股东户数历史分页（`limit`/`offset`，按报告期倒序） |
| `GET` | `/api/stocks/{code}/dividends` | F10 分红方案历史分页（`limit`/`offset`，按报告期/董事会日期倒序） |
| `GET` | `/api/stocks/{code}/business-composition` | F10 主营业务构成分页（可选 `report_date=YYYY-MM-DD\|YYYYMMDD`，`limit`/`offset`，按报告期/分类/序号/项目名称排序）；非法日期 400 |
| `GET` | `/api/stocks/{code}/capital-changes` | F10 股本变动历史分页（`limit`/`offset`，按变动日期倒序） |
| `GET` | `/api/stocks/{code}/buybacks` | F10 股票回购历史分页（`limit`/`offset`，按最新公告日倒序） |
| `GET` | `/api/stocks/{code}/restricted-listings` | F10 限售流通历史分页（`limit`/`offset`，按解禁日倒序） |
| `GET` | `/api/stocks/{code}/restricted-details` | F10 限售解禁明细分页（`limit`/`offset`，按解禁日/股东名称排序） |
| `GET` | `/api/stocks/{code}/data-status` | 画像/财务/估值/报表/股本/股东/分红/主营构成/股本变动/回购/限售流通/解禁明细存在性、缺失字段与报表类型、抓取时间、是否超过 7 天、规范化版本与只读策略 |
| `POST` | `/api/stocks/{code}/projection/rebuild` | 从已有本地 F10 文档/财务快照重建该股规范化投影并返回计数；不访问外网 |
| `GET` | `/api/export/{dataset}` | 统一导出 CSV；可选 `from`/`to`（`YYYY-MM-DD`，含端点，可只传一端）按各数据集业务日期过滤；新闻优先用完整发布日期，缺失或不完整时按首次发现日期；非法或倒置区间返回 400；多数据集或 `format=zip` 打包，带 RFC 5987 中文文件名；原有 `limit`/`offset` 仍有效；个股投影另支持 `stock-profile` / `stock-financials` / `stock-valuation` / `stock-statements` / `stock-share-capital` / `stock-shareholder-counts` / `stock-dividends` / `stock-business-composition` / `stock-capital-changes` / `stock-buybacks` / `stock-restricted-listings` / `stock-restricted-details`（需 `code`，财务报表可选 `report_type=zcfzb\|lyb\|xjllb`，主营构成可按 `report_date` 过滤；缺失值导出为空单元格） |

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
7709；MCP 的 `data_*` 归到 local。`missing` 条目只列计划项，不计入可用计数；当前全部条目为 `available`（389 条），`index_close` 改走 7709 指数日线后不再是 `partial`。`catalog::validate()` 在测试中强制“每个注册方法/工具恰好一条目录项”，新增方法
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
  F10 与财务快照落库时还会在同一事务内更新个股规范化投影（见下节），原始载荷仍是唯一事实来源。

### 个股数据投影（schema v27）

`f10` 落库与 `financial_snapshots` 写入会投影到 `stock_profiles`、`stock_financial_periods`、`stock_financial_metrics`、`stock_valuation_snapshots`；
所有投影行带 `source`、`fetched_at`、`run_id`，缺失字段保持 `NULL`，不以 0 或猜测值填充：

- **画像**：`CWServ.tdxf10_gg_comreq` 的 `request_body.Params[0]="gpquery"` 取名称/市场（`T003`/`sc`）；`"rdtcgn"` 取主题概念（`t001`/`t002`）；`CWServ.tdxf10_gg_gsgk` 的 section `8` 取证券类别/上市日期（`T035`/`T031`）；`corporate.finance_batch` 财务快照补充行业/地区/上市日期/股本/股东户数。未确认字段的 section（如 `gsgk` section 0）不解析、不猜测；同名文档冲突时以最新原始载荷为准。
- **财务**：`corporate.finance_batch` 快照按 `(code, updated_date, "snapshot")` 建立财务期间，并把已换算为元/股/户的字段写成命名指标（`eps`/`bvps`/`total_assets`/`net_assets`/`revenue`/`net_profit`/`operating_profit`/`total_shares`/`float_shares`/`shareholders`）；未提供公告日/可用日时保持 `NULL`，不伪造时间点。gpcw 位置化财报仍原样保留，不强行映射字段名。
- **估值**：`HQServ.hq_nlp_gpsj` 的 `result_sets` 行按 `DATE`（`YYYYMMDD`/`YYYY-MM-DD`）归一日期，投影 `PETTM`/`PEBFW`/`PBMRQ`/`PBBFW`/`PCFOCFTTM`/`PSTTM`/`PEG`/`AVGMVM`/`ALIQMV` 到估值快照；整行均无可识别估值字段则跳过。
- **财务报表**：`CWServ.tdxf10_gg_cwfx` 的 `request_body.Params[1]`（`zcfzb`/`lyb`/`xjllb`）与行内 `nhytype`（0 通用企业、1 银行、2 券商、3 保险）决定模板；仅复用已验证的 `etdx::f10::fields` 字典生成 `field_label`，重复列保留 `field_key` 的 `__2` 投影名，未映射列保留原始键并把 `field_label` 置空，`unit` 不猜测保持 `NULL`，`field_note` 保留口径说明。缺少 `nhytype`、未知模板或 `rtype` 与请求类型冲突时整份报表跳过，原始文档仍保留；gpcw 位置化财报仍原样保留。
- **主营业务构成**：`CWServ.tdxf10_gg_jyfx` 仅在请求动作为 `zygc`/`composition` 时投影主营构成（报告期取行内 `rq`，缺失时回退请求参数；`N000` 分类、`N001` 序号、`N002` 构成名称、`N003` 主营收入、`N004` 收入占比、`N005` 主营成本、`N006` 成本占比、`N007` 毛利、`N008` 利润占比、`N009` 毛利率）。缺少构成名称或全部数值字段均为空的行跳过，其他分区不解析，缺失字段保持 `NULL`。
- **股本结构扩展**：`CWServ.tdxf10_gg_gbjg` 在动作 `gbbd`/`changes` 时投影股本变动（`T002` 变动日期；`T003` 变动后总股本、`T004` 变动前总股本、`T006` 变动数量、`T007` 变动比例、`T008` 变动原因码），在 `gphg`/`buyback` 时投影股票回购（`N001` 最新公告日缺省回退 `N004`；`N002` 进度、`N004` 首次公告日、`N005` 已回购数量、`N006` 已回购占比、`N007` 回购均价、`N008` 拟回购金额上限、`N009`/`N010` 起止日、`N021` 用途、`closep` 最新收盘价），在 `xslt`/`restricted` 时投影限售流通（`T003` 解禁日、`T011` 公告日、`T013` 起始日、`T010` 解禁股份数、`T014` 解禁数量（万股）、`T004` 解禁市值（万元）、`cur` 查询日期、`T012` 状态、`T006` 股份来源、`price` 相关价格）；`CWServ.tdxf10_gg_gbjg_xsjjmx` 投影限售解禁明细（`T007` 股东名称必填，`T003` 解禁日缺省回退请求日期；`T004` 解禁数量、`T011` 公告日、`xsyy` 解禁原因、`cur` 查询日期），明细数量按原始数值保存、不推断单位。缺少关键日期/名称或全部数据字段为空的行跳过，其他动作不解析，缺失值保持 `NULL`。
- **股本、股东与分红**：`CWServ.tdxf10_gg_gbjg` 仅在请求动作为 `gbjg`/`structure` 时投影股本结构快照（`T002` 截止日期；`T003` 总股本、`T004` 已流通股份、`T005` 未流通/待流通、`T010` 流通 A 股、`T011` 无限售流通股、`T019` 流通股份合计）；`CWServ.tdxf10_gg_gdyj` 仅在动作 `gdrs`/`count` 时投影股东户数历史（`T002` 报告期；`T003` 股东户数、`T004` 户均持股、`T005`/`T006` 环比、`T007` 户均持股市值、`T012` 股东人数变动）；`CWServ.tdxf10_gg_fhrz` 仅在动作 `fh` 时投影分红方案（`rq` 报告期；`T003` 董事会日期、`T004` 方案、`T006` 每股收益、`T026` 加权 ROE、`T021`/`T023` 登记与除权派息日、`T036`/`aT036` 进度、`glzfl` 股利支付率、`jdcode` 派发对象）。其他分区不解析，缺失字段保持 `NULL`。
- **重建与读取**：`POST /api/stocks/{code}/projection/rebuild` 只读取本地 `f10_documents` 与 `financial_snapshots`，兼容裸 6 位/带交易所前缀代码拼写；状态接口按画像/财务/估值/报表存在性给出 `complete`/`partial`/`empty`、缺失字段与缺失报表类型、`stale` 判断（7 天）。所有新增接口只读本地库，不触发采集或网关调用，也不改变规则、门控、订单或决策逻辑。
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
  {"kind": "telegraph", "category": ""}
  {"kind": "sina"}
  ```

  `section` 可取 `announcements` / `news` / `roadshows` / `digest`。旧的“dataset + method + 扁平参数”
  写法仍然兼容；财联社电报也可用 `method: "news.cls_telegraph"` 配合 `category`，新浪 7×24 可用
  `method: "news.sina_7x24"`。
- **财联社 7×24 电报**：`category` 取空字符串（全部）或 `red` / `announcement` / `watch` / `hk_us` /
  `fund` / `remind`；`source=cls`，`scope_key` 为 `news:cls:all` 或 `news:cls:<category>`，`kind=telegraph`。
  分页使用 `last_time` 游标（上一页 `next_last_time`），检查点同时记录 `last_time`/`cursor`；每页
  完整 `content` 直接写入 `news_bodies`（`detail_type=cls_content`），不调用 `f10.detail`，也不受
  `news.body.enabled` 开关影响。接口为公网 HTTPS 且未公开文档，可能限流或变更；`ClsClient` 默认在
  相邻请求之间至少间隔 1.2 秒（同一客户端共享，可增加 0–15% 抖动且不会缩短下限），超时/连接失败/5xx
  最多重试 2 次（指数退避），429 遵守 `Retry-After` 进入冷却，签名错误/403 或重试耗尽进入默认 15 分钟
  冷却；冷却期内不再发起请求。控制台采集与实时页共用同一客户端和限流状态。仅供个人研究参考，请保留
  原文链接并遵守财联社使用条款，不要批量转售或绕过付费内容。
- **新浪财经 7×24**：`source=sina`，`scope_key=news:sina:all`，`kind=telegraph`；按 `page` 正向分页
  （网关返回 `next_page`），完整 `rich_text` 写入 `news_bodies`（`detail_type=sina_content`），不调用
  `f10.detail`。`SinaClient` 无请求签名，但使用独立的新浪限流/重试/冷却/超时/代理设置与独立客户端限流状态，
  接口同样为未公开文档的公网 HTTPS，可能限流或变更；请遵守新浪财经使用条款。
- **播种**：`POST /api/news/seed` 为 8 个首页栏目、已启用频道、财联社 7×24 全部分类和新浪 7×24 各建一个
  **停用**任务，已存在的 `scope_key` 跳过；不会在启动时自动外呼。公共新闻任务默认 `schedule_kind=interval`、
  `schedule_expr=5m`、`max_pages=5`，在电报页或任务页手动启用后才按计划增量拉取最新页。任务页「从模板新建」
  也提供财联社全部分类、加红、公司、看盘和新浪 7×24 五个预设模板。
- **去重**：唯一键 `(source, scope_key, article_key)`；重复只更新 `last_seen_at`，标题/摘要/链接
  变化才写 `change_log`。
- **分页与检查点**：命中 `max_pages`、暂停或取消时保存当前页检查点并保留水位；续跑从下一页开始，
  不会重复请求已成功页。自然结束（空页/全部已见/早于水位/单页）才推进水位。
- **正文**：默认关闭。只有 `news.body.enabled=1` 且 `news.body.detail_type` 非空时才调用
  `f10.detail` 抓正文；未配置类型时不猜，写 `news.body_unknown` 审计，只保留摘要。财联社 `cls_content`
  与新浪 `sina_content` 已存在且内容变化时会覆盖更新，并写 `news.body.changed` 审计（记录文章、变更前后字节数）。
- **分类**：成功采集后自动执行一次规则分类；暂停/取消/失败不触发。已采集电报页展示分类结果和重要度，
  `/api/data/news` 支持按分类前缀过滤和 CSV 导出，`/api/export/news` 复用同一组筛选参数。

正文类型必须来自实测来源（例如热点题材用 `sjqd`），不同列表可能不同；没有确认前不要开启。

### 公共数据源限流设置

财联社、新浪 7×24 与市场雷达使用各自独立的限流/重试/超时/代理参数，分别在「设置 → 财联社 7×24」、
「设置 → 新浪财经 7×24」与「设置 → 市场雷达」中修改，均需重启控制台后生效。市场雷达内部所有公网来源
（财联社、财联社 api3、东方财富 push2ex/push2delay、同花顺、开盘啦实时/历史、问财 Cookie 服务）共用同一限流器与冷却状态：

| 键 | 默认 | 范围 | 作用 |
| --- | --- | --- | --- |
| `news.cls.min_interval_ms` | 1200 | 800–60000 | 相邻请求最小间隔（毫秒） |
| `news.cls.jitter_percent` | 15 | 0–50 | 在最小间隔上增加的随机抖动百分比 |
| `news.cls.max_retries` | 2 | 0–5 | 超时/连接失败/5xx 的最大重试次数 |
| `news.cls.retry_base_delay_ms` | 2000 | 100–60000 | 指数退避基础延迟（毫秒） |
| `news.cls.cooldown_seconds` | 900 | 30–7200 | 签名错误/403/429/重试耗尽后的冷却秒数 |
| `news.cls.timeout_ms` | 8000 | 1000–60000 | 单次请求连接与读取总超时（毫秒） |
| `news.cls.proxy` | 空 | ≤512 字符 | 可选 HTTP(S) 代理地址，如 `http://127.0.0.1:7890`；留空直连；保存前校验 URL |
| `news.sina.min_interval_ms` | 1200 | 800–60000 | 新浪 7×24 独立相邻请求最小间隔（毫秒），与财联社互不共享 |
| `news.sina.jitter_percent` | 15 | 0–50 | 新浪在最小间隔上增加的随机抖动百分比 |
| `news.sina.max_retries` | 2 | 0–5 | 新浪超时/连接失败/5xx 最大重试次数 |
| `news.sina.retry_base_delay_ms` | 2000 | 100–60000 | 新浪指数退避基础延迟（毫秒） |
| `news.sina.cooldown_seconds` | 900 | 30–7200 | 新浪 403/429/重试耗尽后的冷却秒数 |
| `news.sina.timeout_ms` | 8000 | 1000–60000 | 新浪单次请求连接与读取总超时（毫秒） |
| `news.sina.proxy` | 空 | ≤512 字符 | 新浪独立可选 HTTP(S) 代理地址；留空直连；保存前校验 URL |
| `market.min_interval_ms` | 1200 | 800–60000 | 市场雷达所有公网来源共用的相邻请求最小间隔（毫秒） |
| `market.jitter_percent` | 15 | 0–50 | 市场雷达在最小间隔上增加的随机抖动百分比 |
| `market.max_retries` | 2 | 0–5 | 市场雷达超时/连接失败/5xx 最大重试次数 |
| `market.retry_base_delay_ms` | 2000 | 100–60000 | 市场雷达指数退避基础延迟（毫秒） |
| `market.cooldown_seconds` | 900 | 30–7200 | 市场雷达 403/429/重试耗尽后的冷却秒数 |
| `market.timeout_ms` | 8000 | 1000–60000 | 市场雷达单次请求连接与读取总超时（毫秒） |
| `market.proxy` | 空 | ≤512 字符 | 市场雷达可选 HTTP(S) 代理地址；留空直连；保存前校验 URL |
| `decision.llm.enabled` | `false` | bool | 可选 LLM 增强总开关；关闭时研判/问答保持本地确定性 |
| `decision.llm.base_url` | 空 | ≤512 字符 | OpenAI 兼容接口地址（如 `https://api.openai.com/v1`）；空值回退 `ETDX_LLM_BASE_URL`；不含查询参数 |
| `decision.llm.model` | 空 | ≤128 字符 | 模型名；空值回退 `ETDX_LLM_MODEL` |
| `decision.llm.timeout_ms` | 120000 | 3000–120000 | 单次模型请求总超时（毫秒）；推理型模型单次常超过 30 秒 |
| `decision.llm.max_tokens` | 8192 | 128–16384 | 单次模型输出 token 上限；推理/多角色场景建议 8192 |
| `decision.llm.min_interval_ms` | 1200 | 500–60000 | 相邻模型请求最小间隔（毫秒），与新闻/市场限流独立 |
| `decision.llm.max_retries` | 1 | 0–3 | 仅对 429/5xx/超时/连接失败重试；鉴权/参数错误不重试 |
| `decision.llm.proxy` | 空 | ≤512 字符 | 可选模型 HTTP(S) 代理；留空直连；保存前校验 URL |
| `decision.llm.daily_call_limit` | 100 | 1–10000 | 每个 Asia/Shanghai 自然日最多模型调用次数；超出返回 `429 llm_daily_limit` |
| `decision.llm.daily_token_limit` | 1000000 | 1000–100000000 | 每日 token 用量上限（依据响应 `usage` 累计）；推理/多角色场景建议 1M |
| `decision.llm.cooldown_seconds` | 60 | 5–3600 | 429/5xx/超时/连接失败后的冷却秒数；期间返回 `429 llm_cooldown` |
| `decision.llm.context_max_chars` | 6000 | 500–20000 | 新闻/市场缓存上下文最大字符数；超出返回 `400 llm_context_too_large` |
| `decision.llm.news_max_items` | 8 | 1–30 | 单次研判/问答附带本地新闻的最大条数（只读已落库数据） |
| `decision.brief.provider` | `local_deterministic` | `local_deterministic` / `openai_compatible` | 定时简报生成方式；外部模型失败或未就绪时自动回退本地 |

模型 API Key 只从环境变量 `ETDX_LLM_API_KEY` 读取（启用外部模型时必填；本地无鉴权端点可填任意非空占位值），不提供设置写入接口，也不会写入数据库或日志；控制台不会自动读取 `.env` 文件，请通过系统环境或启动脚本注入（可让启动脚本加载被忽略的 `.env`）。每次外部模型调用只写元数据日志 `llm_call_log`（任务/模型/提示词版本/状态/错误码/token/耗时/时间），不保存提示词、密钥或响应正文。

当前运行中的限流参数、冷却剩余时间、成功/重试/失败计数、最近错误与市场雷达进程内缓存条目/命中/未命中/合并计数通过
`GET /api/news/telegraph/status`（财联社）、`GET /api/news/sina/status`（新浪）或 `GET /api/market/status`
（市场雷达）查看，电报页与市场雷达页顶部也会展示。

### 新闻全文检索

Schema v20 增加 `news_fts` FTS5 trigram 虚拟表，覆盖标题、摘要与正文；插入/更新/删除文章或正文的触发器
保持索引同步，升级时会回填既有文章。`/api/data/news` 与 `/api/news/telegraph/history` 对 3 个字符及以上的
关键词使用 FTS5 `MATCH`（中文/英文子串均可），更短关键词继续使用带转义的 `LIKE`；FTS5 不可用时迁移会直接失败
而不是静默退化为全表扫描。

Schema v21 增加三张只读分层事实表 `theme_daily_fact`、`stock_limit_daily`、
`new_high_leader_daily`（T2–T4 正式 v1 列集）；只存显式事实与 `available_at`，不存规则派生状态，
由 `GET /api/decision/layers` 读取、`POST /api/decision/layers/import` 本地 JSON 单事务导入并写审计。
Schema v22 为 `stock_limit_daily` 追加可选 `theme_code`（显式个股→题材归属，不自动推导），并增加
只读诊断接口 `GET /api/decision/layers/rules`：正式 v1 规则/参数计算 `R-L-01~04`、`R-T-01~04`、
`R-S-01~02`，输出状态/证据/缺失输入（`unknown` 不视为通过），`R-S-03~07` 未纳入 v1、固定 `not_enabled`；
诊断结果不接入 P0 动作许可、门控、摘要、回放、纸面或问答，不写库/审计、不调用外部模型、不下单。
Schema v23 增加财联社电报图片按需缓存表 `news_media_cache`（按 URL SHA-256 主键保存字节、类型、大小与抓取时间；
最多 512 条/64 MiB，超出按抓取时间淘汰最旧条目）。Schema v24 增加仅元数据的模型调用日志表 `llm_call_log`；
Schema v25 重建 `decision_briefs` 增加 `provider`/`citations_json` 并把唯一键扩展到包含 `provider`，使本地与外部简报共存；
Schema v26 为 `news_articles` 追加可空 `stocks_json`，持久化财联社/新浪公开电报的归一化个股标签（空值读为空列表）；
Schema v27 增加 `stock_profiles`、`stock_financial_periods`、`stock_financial_metrics`、`stock_valuation_snapshots`
用于从本地 F10/财务快照派生的个股画像与估值投影（原始载荷仍是事实来源）；
Schema v28 增加 `stock_financial_statements`，按代码/报告期/报表类型/行业模板/字段保存 F10 三大报表的规范化单元格与已验证字段标签（缺失标签保持 NULL，单位不猜测）；
Schema v29 增加 `stock_share_capital`、`stock_shareholder_counts`、`stock_dividends`，规范化 F10 股本结构、股东户数与分红方案（只投影文档确认字段，其他分区与缺失字段保持空值）；
Schema v30 增加 `stock_business_compositions`，规范化 F10 经营分析（主营构成）的收入、成本、毛利与占比字段（缺少构成名称或全部数值为空的行跳过，原始载荷仍是事实来源）；
Schema v31 增加 `stock_capital_changes`、`stock_buybacks`、`stock_restricted_listings`、`stock_restricted_details`，规范化 F10 股本变动、股票回购、限售流通与限售解禁明细（缺少关键日期/名称或全部数据字段为空的行跳过，缺失字段保持空值）。

### 电报图片缓存

财联社电报实时卡片的图片不直接外链 `img.cls.cn`，而是通过 `GET /api/news/media?url=` 本地端点按需缓存：

- 仅允许 `https://cls.cn` 或其子域名的绝对 URL；拒绝 HTTP、自定义端口、凭据、其他域名、非法/超长 URL（400 `invalid_media_url`）。
- 只接受栅格图片魔数（JPEG/PNG/GIF/WebP/BMP），拒绝 SVG/HTML 等可执行或非图片响应（502 `unsupported_media_type`）；
  单张上限 8 MiB，响应带 `X-Content-Type-Options: nosniff` 与 `Content-Security-Policy: default-src 'none'; sandbox`。
- 未命中时按需拉取，使用 `news.cls.timeout_ms`/`news.cls.proxy` 等客户端传输配置，不跟随重定向；图片 CDN 请求有独立
  250 ms 最小间隔 + 20% 抖动限速。缓存存入 SQLite `news_media_cache`（最多 512 条/64 MiB，按抓取时间淘汰最旧条目），
  不批量预下载；前端加载失败时回退为原始图片 URL。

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
- 决策简报调度（默认关闭，按 Asia/Shanghai 检查、每 60 秒最多一次）：
  - `decision.brief.post_close_enabled`（默认 `false`）与 `decision.brief.post_close_hour`（0–23，默认 `16`）：到达整点后仅当最新事实日=当日才生成盘后复盘；
  - `decision.brief.pre_open_enabled`（默认 `false`）与 `decision.brief.pre_open_hour`（0–23，默认 `8`）：到达整点后且在上海时间 `00:00–14:59` 内生成盘前简报，基准日取最近可用事实日；
  - `decision.brief.provider` 决定定时生成方式；外部模型未配置/失败/校验拒绝时自动回退本地确定性草稿（审计 `fallback:true`）；手动生成外部模型失败不回退；
  - 仅跳过周末，不含交易所节假日历；按 `(kind, brief_date, decision_trade_date, 规则/参数版本, provider)` 去重，重启不重复追加；审计使用 `system` actor 的 `decision.brief.create`。
- T1 事实盘后自动汇总调度（默认关闭，每 5 分钟最多检查一次、单次 120 秒超时，且在简报之前执行）：
  - `decision.fact.sync_enabled`（默认 `false`）与 `decision.fact.sync_hour`（0–23，默认 `16`）：工作日在上海时间到点后运行同一套网关汇总门控与 D27/D36 计算；
  - 先读取最新指数日线确定最新交易日，若该日已有 `data_version=gateway-sync-v1` 的事实则跳过（重启/重复 tick/手动已汇总均不重复写库与审计）；否则单事务写事实/指数日线，并以 `system` actor 写 `decision.fact.sync` 审计（detail 含 `trigger:"schedule"`）；
  - 交易时段门控拒绝、网关/数据未稳定或超时只记录日志不写库，不 panic；仅跳过周末，不含交易所节假日历。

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
`news_media_cache`、
`watch_codes`、`change_log`、`mcp_tools`、`mcp_call_log`、`audit_log`、`market_daily_fact`、
`research_runs`、`research_steps`、`research_reports`、`research_claims`、`research_tool_calls`、
`decision_replays`、`decision_briefs`、`decision_paper_positions`、`llm_call_log`、
`stock_profiles`、`stock_financial_periods`、`stock_financial_metrics`、`stock_valuation_snapshots`、
`stock_financial_statements`、`stock_share_capital`、`stock_shareholder_counts`、`stock_dividends`、`stock_business_compositions`、`stock_capital_changes`、`stock_buybacks`、`stock_restricted_listings`、`stock_restricted_details`。

`admin_users` 与 `admin_sessions` 是 3.4.8 之前登录体系留下的历史表，代码中已无任何读写。
schema v6 迁移会 `DROP TABLE IF EXISTS` 把两者删掉；升级前 `Store` 会在数据库旁写入
`<库名>.pre-v6.bak`，删除不可撤销时仍有一份可回退的副本。

schema 版本当前为 **31**，迁移只向前。v3–v6 增加财务/股本/索引与运行分片快照；
v7 增加数据集尝试与新鲜度字段、`dataset_expectations`；v8 增加 `watch_codes`、行情明细保留策略与索引清理；
v9 增加资讯分类字典/标签/规则与未分类视图；v10 把 `kline_bars` 重建为双时态表（`kline_bars_v2` + 视图）；
v11 增加载荷压缩（`payload_enc` / `payload_raw_bytes`）；v12 播种资讯分类开关；
v13 允许 `dataset_state.status='paused'`，使暂停不再被记为失败；
v14 删除已不再读取的遗留设置键 `data.retention.news_body_days`（新闻列表与正文统一使用 `news_days`）；
v15 增加只读决策输入表 `market_daily_fact`（逐日市场事实，缺失保持 `NULL`，不存派生状态）；
v16 增加追加式研判表 `research_runs` / `research_steps` / `research_reports` / `research_claims` /
`research_tool_calls`（运行包单事务写入，`idempotency_key` 唯一；声明限定四类并校验引用/策略）；
v17 增加追加式回放登记表 `decision_replays`（事前登记、实际窗口、规则/参数版本与聚合结果 JSON；
只增不改，无更新/删除接口）。
v18 增加追加式本地简报 `decision_briefs`（盘后复盘/盘前简报，按 kind/日期/决策交易日/版本唯一去重；
只增不改，无更新/删除接口）。
v19 增加本地纸面组合草稿表 `decision_paper_positions`（按交易日保存手工假设权重，
`(trade_date, code)` 唯一；可 CRUD，不参与规则计算）；
v20 增加新闻 FTS5 全文检索虚拟表 `news_fts` 与同步触发器；
v21 增加只读分层事实表 `theme_daily_fact` / `stock_limit_daily` / `new_high_leader_daily`（T2–T4 正式 v1 列集）；
v22 为 `stock_limit_daily` 追加可选 `theme_code`（列已存在时跳过，兼容滞后版本号升级）；
v23 增加财联社电报图片本地缓存表 `news_media_cache`（按 URL 哈希保存字节与元数据，按条数/总字节上限淘汰最旧项）；
v24 增加模型调用元数据日志表 `llm_call_log`（不含提示词、密钥或响应正文）；
v25 重建 `decision_briefs` 增加 `provider`/`citations_json` 并把唯一键扩展为包含 `provider`；
v26 为 `news_articles` 追加 `stocks_json`（已采集电报个股标签，旧行读出为空列表）；
v27 增加个股画像/财务期间/财务指标/估值投影表（`stock_profiles` 等，原始 F10/财务载荷仍是事实来源）；
v28 增加 F10 三大报表规范化表 `stock_financial_statements`（按行业模板校验字段标签，未知标签/单位保持空值，原始载荷仍是事实来源）；
v29 增加 F10 股本结构/股东户数/分红方案规范化表 `stock_share_capital` / `stock_shareholder_counts` / `stock_dividends`（其他分区不解析，缺失值保持空）；
v30 增加 F10 主营业务构成规范化表 `stock_business_compositions`（仅投影经营分析主营构成动作，缺少构成名称或全部数值为空的行跳过）；
v31 增加 F10 股本结构扩展规范化表 `stock_capital_changes` / `stock_buybacks` / `stock_restricted_listings` / `stock_restricted_details`（仅投影对应股本结构动作与解禁明细 Entry，缺少关键日期/名称或全部数据字段为空的行跳过）。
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
- **决策台 P0 规则 + P1 本地研判 + P2 回放/简报 + P3 本地问答/提醒/纸面组合 + T1 网关汇总/自动调度/历史回填/本地导入**：`market_daily_fact` 支持收盘后通过 `POST /api/decision/facts/sync` 手动或通过 `decision.fact.sync_enabled`/`decision.fact.sync_hour` 盘后自动从本地网关汇总最新交易日事实与指数日线（单事务写库与审计，缺失/不完整字段留空并返回诊断），支持通过 `POST /api/decision/facts/backfill` 回填上海今天之前最多 60 个自然日的历史区间（默认跳过已有事实，历史大面数 `big_loss_count` 恒留空并报告诊断），也支持通过 `POST /api/decision/facts/import` 本地 JSON 显式导入（单事务写事实/指数日线与审计，缺失字段不补造）；`market_stat` 已接入为盘后汇总的概况自动补全（仅补当前交易日 F10 缺失的涨跌家数/成交额，不覆盖已有值、不补历史）；需要历史 `big_loss_count` 时仍需人工核对后通过导入提供或后续接入历史全市场数据源，
  指数走弱锁与冰点确认需要 `kline_bars` 中 `sh000001` 日线（可由网关汇总/历史回填或导入面板写入）；指数缺失时相关分支 `skipped`
  且不默认通过，不生成模拟结果。默认研判/简报/问答/提醒仅本地确定性生成，不调用外部模型或网络；
  可选 OpenAI 兼容 LLM（`decision.llm.*` + `ETDX_LLM_API_KEY`，默认关闭）用于研判稿、只读问答与简报增强；
  统一限流/冷却/每日预算并记录元数据日志，模型输出仍须通过引用/政策校验；研判/问答可选融合本地新闻与市场雷达缓存
  （只读已有数据、不触发上游请求）；研判/回放/简报接口只向 `research_*` / `decision_replays` / `decision_briefs` 追加，`POST /api/decision/ask`
  与 `GET /api/decision/alerts` 只读不写库；纸面组合 `POST/PUT/DELETE /api/decision/paper/positions*`
  只写本地草稿表 `decision_paper_positions` 与审计，不改事实/规则/参数/门控，也不下单。
  T2–T4 分层事实通过 `POST /api/decision/layers/import` 显式写入三张只读事实表并写
  `decision.layer_facts.import` 审计，`GET /api/decision/layers` 只读展示；不推导缺失字段/规则状态，
  schema v22 可选 `theme_code` 仅显式导入。`GET /api/decision/layers/rules` 只读计算 T2–T4
  正式诊断 v1 规则（`diagnostic_only:true`、`affects_rules:false`、`affects_gates:false`），
  `unknown` 不视为通过，`R-S-03~07` 未纳入 v1、未启用，结果不参与动作许可/门控/摘要/回放/纸面/问答。
  提醒的浏览器通知仅在页面打开且用户授权时生效，无远程推送/Webhook/系统托盘；简报定时仅跳过周末，
  不含交易所节假日历。完整口径与限制见 [`DECISION_CONSOLE.md`](DECISION_CONSOLE.md)。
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
