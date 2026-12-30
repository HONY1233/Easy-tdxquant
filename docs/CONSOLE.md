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

Linux x86_64 发布包内的 `etdx-console` 启动后只监听本机回环地址，并在终端打印访问地址，不自行打开浏览器窗口；不需要账号、密码或令牌。运行要求为 Linux x86_64 与 glibc 2.34 或更新版本（例如 Ubuntu 22.04+、Debian 12+、RHEL 9+）。推荐把数据库放在用户目录：

```bash
mkdir -p ~/.local/share/easy-tdxquant
./etdx-console --bind 127.0.0.1 --port 8787 \
  --db ~/.local/share/easy-tdxquant/console.db
```

然后在本机浏览器打开终端打印的地址（默认 `http://127.0.0.1:8787/`）。开发时直接跑控制台 crate：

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
`cargo build`**，只是界面停在旧版。发布流水线固定通过 `scripts/release/build_console.py` 先运行前端构建，再用一次
`cargo build --release -p etdx-console --bins` 产出 `etdx-console` 与 `etdx-maintain`，
并校验两个二进制都新于所有 `.rs` 源文件；前端未构建或二进制过期时直接失败。

桌面控制台采用本地面板（Local Data Desk）布局：左侧按「值守 / 研究 / 决策 / 情报 / 数据」分组导航，底部固定设置与可展开的高级工具，顶栏常驻管线心跳、版本/schema、更新时间与主题切换；按 `Ctrl/⌘+K` 可打开命令面板搜索并跳转页面或工具，也可直达设置的数据、限流、LLM 增强、备份与自检分区。界面支持深色/浅色两套完整 token（选择保存在本机 `localStorage`），窄屏时导航收为抽屉。页面样式延续炭黑底、琥珀强调、A 股红涨绿跌与等宽诊断数值。首页顶部展示只读 G1–G5 阶段门控条（`GET /api/workbench/gates`，由数据集健康、市场事实、规则判定、研判与留痕记录推导；上游未就绪时下游显示禁用与缺口）；决策台今日规则输出使用琥珀实线「P0 规则层」，问答/研判使用虚线弱边「P1 解释层」；个股画像来源使用可展开的来源标签（来源映射、抓取时间、较旧、`raw_only`）；`#/stock?code=...` 直接进入个股工作台，既有 `#/data?code=...` 深链保持可用，`#/watchlist` 提供本机 `localStorage` 自选分组与本地条件筛选。

```bash
cd crates/etdx-console/web-src
npm ci
npm run build          # 产出 dist/index.html（单文件，约 1.1 MB / gzip 约 296 KB）
```

控制台没有账号体系：只允许绑定本机回环地址（`--bind` 传非回环地址会拒绝启动），
独立 `etdx-console` 默认不设令牌；写请求仍强制同源与回环 Host 校验。通过设置页显式开启
局域网访问或使用带令牌的浏览器入口时，每次启动生成一次性令牌，首次打开带令牌的地址后
写入 Cookie 即可使用。

采集页是四分区工作台，Tab 状态写入 URL（`#/collect?tab=runs&run=123` 可直接打开某次运行）：

- **任务**：采集套餐、调度时间线、任务搜索/筛选/排序、批量启停/运行/删除、复制任务、三步新建向导（模板 → 字段与预检 → 预览）；任务表展示最近运行结果与下一次触发时间，支持可选列显示与舒适/紧凑密度切换。
- **运行**：按任务/状态/触发方式/时间范围（今天、近 7 天、近 30 天或自定义日期）筛选与分页；运行详情抽屉展示分片成功/失败/待处理统计、失败分片错误、原始错误与水位前后，并支持暂停/取消/续跑/再次运行。
- **数据状态**：按健康状态与数据集筛选，展示判定原因、期望窗口、最后尝试时间；可按交易日历查询 K 线/新闻覆盖率并跳转对应任务补齐；支持播种新闻任务。
- **保留**：只读展示全部 9 项保留策略（`-1` 显示“永久”），二次确认后立即清理并展示清理报告与 vacuum 结果。

未保存的任务编辑在关闭抽屉前会提示确认；时间统一按本机本地时区显示。

决策页路由 `#/decision`，六个 Tab（今日/研判/历史/组合/规则/数据）同样同步 URL；当只读门控返回 G3 非 `ready` 时，页顶显示规则判定缺口提示并链接首页 G1–G5 门控条；展示规则输出、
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

我的数据页路由 `#/data`：搜索并选中个股后，除原有 7 类明细、日期范围导出、补齐任务与相关新闻外，还展示 **核心画像**（名称/市场/行业/地区/上市日期/股本/股东户数/证券类别/主题概念）、**最新财务指标**、**估值快照**、**财务报表（资产负债表/利润表/现金流量表）**、**主营业务构成**、**股本结构/股东户数/分红方案**、**股本变动与回购**、**限售解禁**、**控股股东与十大股东**、**股东变动与增减持计划**、**机构持股与类型分布**、**盈利预测与历史实际**、**财务诊断**、**治理与担保合规**（违规处理/对外担保）、**北向持股与增发获配**（北向持股/获配日期/获配明细）、**指数变动与公司概况剩余分区**、**股东结构补充与综合评分**（同行业股东户数排名/十大流通股东快照/债券持有人/机构持股明细仅原始行/个股综合评分）、**资讯研报与公告路演**（研究报告/监管措施/财报点评/公告缓存/新闻缓存/路演缓存）、**F10 详情正文**（按 `detail_type` + `record_id` 只读查看）、**F10 原始行与公司动态摘要**（digest 与未映射分区的原始 JSON 折叠视图，保留 `columns`/`row_cells`/`query_key`/`source`/`fetched_at`/`run_id`）与**数据完整度**；缺失字段、缺失报表类型与仅原始行明确标注，抓取超过 7 天标记为较旧，读取仅查本地规范化投影、不访问网关。页面可直接导出画像/财务指标/估值/财务报表/主营构成/股本/股东户数/分红/股本变动/回购/限售流通/解禁明细/控股股东/十大股东/股东变动/增减持计划/机构汇总/机构类型/盈利预测/预测实际/财务诊断/违规处理/对外担保/北向持股/增发获配日期/增发获配明细/指数变动/股东结构补充（排名、流通快照、债券持有人）/综合评分/研报/监管措施/财报点评/公告新闻路演缓存/F10 原始行/详情正文，并可点「重建本地投影」从已有本地 F10 文档与财务快照重算。各 F10 面板默认只展示前 20 条（与原数据页面板一致），前端一次拉取 200 条原始行，完整历史用对应 CSV 导出获取；深链仍只解析 `code` 与 `from=telegraph`，未增加 Tab 参数。

个股工作台路由 `#/stock?code=...`：在顶部展示个股抬头（名称/代码/本地最新快照现价与涨跌幅、市场/行业/题材标签、行情自选态、研究自选快捷加入、F10 抓取时间与较旧 `>7天` 标记、`raw_only` 来源诊断），随后以纯 SVG 展示本地日/周/月 K 线与最新交易日分时（读取 `/api/data/klines?period=day|week|month` 与 `/api/data/minutes`，缺失断点不插值、不补 0，不自动触网、未新增图表依赖），并提供「行情与分时 / F10 与财务 / 题材与板块 / 快讯与公告 / 只读事实诊断 / 数据完整度」六分区跳转；下方沿用「我的数据」的全部 F10 投影分区、所属板块、相关快讯/公告、S-D-01~07 只读事实诊断（`diagnostic_only`，缺失保持 UNKNOWN，不参与规则/硬门/纸面/下单）与数据完整度。既有电报/板块深链仍使用 `#/data?code=...`。

自选与选股页路由 `#/watchlist`：研究分组保存在本机 `localStorage`（不写 SQLite、不触发外部请求），支持新建/二次确认删除分组、通过本地股票搜索添加或移除代码，并基于 `/api/stocks/{code}/overview` 的本地投影按代码/名称/行业/题材、数据状态与 PE 排序筛选，提示列仅基于本地字段标出 F10 较旧、缺财务/缺估值与 PE 高低分位；每行可直达个股工作台。实时行情大屏的扁平自选池仍由 `/api/watchlist` 单独维护，不与研究分组混用。

市场雷达页路由 `#/market`，顶部提供「盘前 / 盘中 / 盘后」时段视图预设（只切换默认页签，不自动请求或轮询）；十个 Tab（市场情绪/板块热度/指数板块/涨停池/跌停池/昨日涨停/历史复盘/盘口异动/人气榜/个股工具）按需查询公开行情源：
财联社市场情绪/涨停原因/板块热度/轮动/今日风口/主线/行业板块/个股 K 线与分时，开盘啦情绪/板块排行/历史成分股/历史涨跌停/涨停梯队/盘面梳理/涨停复盘，东方财富涨跌停池/盘口异动/指数行情/板块排行/成分股/个股所属板块，同花顺人气榜，以及问财自然语言选股。只加载当前页签（历史复盘只加载当前子视图，个股工具只在手动提交后查询），不做自动轮询；
页面顶部展示统一限流/重试/冷却与缓存命中/合并计数诊断，手动刷新会失效对应客户端查询；默认不自动轮询，可选关闭 / 60 秒 / 180 秒自动刷新，开启后仅在页面可见时刷新当前激活 Tab 的查询与状态，不自动提交问财，页面隐藏时暂停计时。服务端同 key 并发请求合并、失败不缓存，进程内缓存最多 256 条。问财依赖第三方 Cookie 服务，仅手动触发并受共享限流器约束。详细来源、字段与限制见 [`MARKET_RADAR.md`](MARKET_RADAR.md)。

板块中心页路由 `#/sectors`（导航「板块中心」）：本地 SQLite 归档板块目录/成员、交易日快照、板块与成员资金流、观察列表与别名，默认只读本地不访问上游；只有手动刷新按钮、`members?refresh=true`、个股详情「所属板块」的「查询东财板块」与 `sector.*` 采集任务会触发上游请求，同一时间只允许一个刷新在途、禁止自动重试。页面把 `sector`/`category`/`watched`/`q` 写入 URL 查询串，支持 `#/sectors?sector=<id>` 与从市场雷达跳转 `#/sectors?q=<名称>`；包含纯 SVG 7 日图（`综合`/`涨跌幅`/`成交额`/`主力净额`、图表/表格切换、缺失断线不补 0）、资金流面板（板块汇总/成员明细、原始单位提示、`extra` 字段原样展示）、成员表、本地关联新闻、观察/别名管理与 CSV 导出。顶部状态条展示独立 `sector.*` 限流诊断、缓存与六表计数、来源状态（`tdx` 禁用、`em`/`kph` 可用、`cninfo` 未验证）；详情元数据使用可展开来源标签（`ProvenanceTag`）标注序列/资金流来源与较旧状态。我的数据页个股详情增加「所属板块」只读面板（手动查询东财所属板块，缓存 300 秒），决策台研判/问答/简报可勾选「附本地板块事实」以只读 `sector:<id>` 引用本地板块上下文。完整口径、API、限制与未覆盖见 [`SECTOR_CENTER.md`](SECTOR_CENTER.md)。

## Linux x86_64 发布包

发布页提供 `etdx-console-<版本>-linux-x86_64.tar.gz` 及 `SHA256SUMS-console.txt`。它适用于 glibc 2.34+ 的 Linux x86_64 发行版（如 Ubuntu 22.04+、Debian 12+、RHEL 9+），不绑定特定发行版。包内只有：

- `etdx-console`：本地控制台服务，已内嵌单文件前端页面，运行时只需 Linux x86_64 与 glibc 2.34+，不需要 Node、Python 或桌面窗口运行时。
- `etdx-maintain`：离线维护工具；维护或备份前先停止控制台，再运行 `./etdx-maintain report --db <数据库路径>` 等子命令。
- `RUNNING.txt`：启动命令与参数说明。

本地构建与打包：

```bash
python3 scripts/release/build_console.py
python3 scripts/release/package_console.py
```

`build_console.py` 先运行前端 `tsc --noEmit` 与 Vite 构建，再编译两个二进制并检查是否落后于 `.rs` 源文件；`package_console.py` 生成确定性的 `dist/etdx-console-<版本>-linux-x86_64.tar.gz` 与 `dist/SHA256SUMS-console.txt`，并用 `objdump -T` 校验两个二进制所需的最高 GLIBC 符号版本不超过 2.34。

控制台启动后只绑定回环地址（`--bind` 非回环会被拒绝），不自动打开浏览器；数据文件、备份和运行记录都留在 `--db` 指定的 SQLite 中，可用 `--pool-size` 与 `--stream-conns` 控制网关连接划分（默认 8 与 0）。发布流水线在 `ubuntu-24.04` 构建 runner 上完成前端构建、两个二进制编译、glibc 上限校验、脱离源码树解包、`/api/health` 与首页标题冒烟后再上传制品；GitHub Release 同时上传该 tarball、校验文件和 Python wheel/sdist。

## 安全模型

- 无账号：只监听回环地址，不接受非回环绑定；独立 `etdx-console` 默认无令牌，但仍强制同源写请求与回环 Host 校验。带令牌的浏览器/局域网入口用一次性令牌换 Cookie，令牌随进程结束失效；开启局域网访问时必须在设置页显式打开并持有令牌，仍不要通过反向代理暴露到公网。
- 来源校验与令牌无关：跨站的状态变更请求（`POST`/`PUT`/`DELETE`）和跨站 WebSocket 握手一律 403；无令牌时还要求 `Host` 是回环地址，用于拦截 DNS rebinding。
- 写接口只接受 `application/json`；关键动作写入 `audit_log`，行为者固定为 `local`。
- 关键动作审计：任务创建/编辑/删除/启停/运行、取消、保留清理、财报同步、MCP 启停、SQL 查询（仅语句摘要）。

## HTTP 接口

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/` | 控制台页面（常用：首页/市场雷达/板块中心/决策台/电报/巨潮/采集/我的数据/接出/设置；高级：运维与日志/行情大屏/MCP/操作审计/接口目录/RPC 控制台/SQL 查询） |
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
| `GET` | `/api/workbench/gates` | 只读 G1–G5 阶段门控：`{source,generated_at,trade_date,rule_version,gates:[{id,name,status,readiness,gap,missing,upstream,action}]}`；`status` 为 `ready`/`partial`/`blocked`/`gated`/`unknown`，由数据集健康、T1/指数/分层事实、规则判定、研判与回放/简报记录推导；不写库、不触网、不调用外部模型 |
| `GET` | `/api/schedule` | 任务的下次运行时间 |
| `GET` `POST` | `/api/news/channels` | 新闻渠道列表 / 新增或覆盖（`source` `channel_id` `name` `group_name` `enabled`） |
| `POST` | `/api/news/seed` | 按 8 个首页栏目 + 已启用频道 + 财联社 7×24 全部分类 + 新浪 7×24 播种停用任务；公共新闻任务默认 `interval 5m`、`max_pages=5`；已存在的 `scope_key` 跳过 |
| `GET` | `/api/news/telegraph` | 财联社 7×24 电报实时页：`category`（空/`red`/`announcement`/`watch`/`hk_us`/`fund`/`remind`）、`last_time`（Unix 秒游标）、`rn`（1–50，默认 20）；代理内嵌网关 `news.cls_telegraph` |
| `GET` | `/api/news/telegraph/status` | 财联社限流/重试/冷却诊断与最近成功/错误时间；代理 `news.cls_diagnostics` |
| `GET` | `/api/news/sina` | 新浪财经 7×24 实时页：`page`（默认 1）、`rn`（1–50，默认 20）；代理内嵌网关 `news.sina_7x24` |
| `GET` | `/api/news/sina/status` | 新浪限流/重试/冷却诊断；代理 `news.sina_diagnostics` |
| `GET` | `/api/news/telegraph/history` | 已采集电报检索：`source`（空/`cls`/`sina`）、`category`、`news_category`（规则分类前缀）、`keyword`（≥3 字符走 FTS5，短词走 `LIKE`）、`from`、`to`、`limit`（1–200，默认 50）、`offset`；返回 `{items,total,limit,offset}`，每条附 `source`、分类结果 `news_category`、`importance` 与个股标签 `stocks`（`code`/`name`/`change_percent`，无为空数组） |
| `GET` | `/api/news/telegraph/{id}` | 已采集电报详情：元数据、来源、分类结果、正文（`cls_content` 或 `sina_content`）与个股标签 `stocks`（无为空数组）；不存在返回 404 `telegraph_not_found` |
| `GET` | `/api/cninfo/companies` | 巨潮公司目录检索：`q`、`limit`（1–20）、`refresh`；本地优先，空结果或刷新时查上游并 upsert |
| `POST` | `/api/cninfo/companies/refresh` | 按 `q` 强制刷新巨潮公司目录 |
| `GET` | `/api/cninfo/announcements` | 巨潮公告查询：`code`、`q`、`category`、`announcement_type`、`from`、`to`、`page`（1–100）、`page_size`（1–30）、`source=auto\|cache\|remote`、`refresh`；返回 `{source,code,company,items,total,page,page_size,has_more,stats?}` |
| `POST` | `/api/cninfo/announcements/sync` | 同步公告到本地：`code`、可选 `org_id`/`column`/`from`/`to`/`category`/`keyword`/`page_size`/`max_pages`；分页写入并写 `cninfo.sync` 审计 |
| `GET` | `/api/cninfo/announcements/{id}` | 读取本地巨潮公告详情 |
| `GET` | `/api/cninfo/announcements/{id}/pdf` | 按需获取并缓存官方 PDF；响应头 `x-cninfo-cache: hit\|miss`，`application/pdf`、`nosniff`；仅接受配置的静态域名与 `.pdf` 路径 |
| `GET` | `/api/cninfo/irm/questions` | 巨潮互动易问答：`code`、`q`、`answered`、`from`、`to`、`page`、`page_size`、`source`、`refresh`；返回 `{source,code,company,items,total,page,page_size,has_more,stats?}` |
| `POST` | `/api/cninfo/irm/sync` | 同步互动易问答到本地：`code`、可选 `org_id`/`from`/`to`/`keyword`/`page_size`/`max_pages`；写 `cninfo.irm.sync` 审计 |
| `GET` | `/api/cninfo/profile` | 巨潮公司资料：`code`、`refresh`；本地优先，缺失或刷新时组合 IRM 公司头与公司介绍并 upsert |
| `GET` | `/api/cninfo/datacenter` | 巨潮数据中心：`code`、`dataset`（`company_info`/`introduction`/`main_indicators`/`dividend`/`top10_stockholders`/`top10_circulating_stockholders`/`stock_structure`/`stockholder_num`/`fund_holdings`/`lift_ban`/`equity_pledge`/`financing`/`integrity`/`sector_plate`）、`refresh`；返回 `{source,code,dataset,label,items,sync}` |
| `POST` | `/api/cninfo/datacenter/sync` | 强制刷新一个数据中心数据集：`{code,dataset}`；写 `cninfo.datacenter.sync` 审计 |
| `GET` | `/api/cninfo/status` | 巨潮限流/重试/冷却诊断与本地计数（公司、公告、互动易、公司资料、数据中心、PDF 缓存） |
| `GET` | `/api/export/cninfo-announcements` | 按公告筛选导出 CSV |
| `GET` | `/api/export/cninfo-irm` | 按互动易筛选导出 CSV |
| `POST` | `/api/cninfo/tasks` | 创建巨潮每日同步任务：`{code,dataset?:announcements\|irm\|profile\|datacenter,datacenter_dataset?,from?,to?,keyword?,schedule_kind?,schedule_expr?,enabled?,max_pages?}`；默认 18:30，按 dataset+code 去重 |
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
| `POST` | `/api/decision/ask` | 只读问答；请求 `{question, date?, provider?, include_news?, include_market?, include_stock?, stock_codes?}`。默认本地固定意图（决策/Veto/缺口/硬门/规则解释/个股 `stock`），含 6 位代码与个股关键词的问题无需 `include_stock` 即走本地个股只读事实（`stock:<code>:<section>:<key>` 引用，缺失/仅原始行不补值）；不支持的问题返回 `intent:"unsupported"`；显式 `provider:"openai_compatible"` 且设置启用时调用外部模型，可附带本地新闻/市场缓存/决策日个股上下文（引用 `news:`/`market:`/`stock:`，最多 3 个代码、每区 6 条、单条 240 字，与新闻共享 `context_max_chars`），输出经引用/政策校验，返回 `intent:"llm"`、`policy.external_model:true` 与 `context` 计数（含 `stock_items`/`stock_codes`/`stock_missing_sections`/`stock_raw_only_sections`）；未启用 `400 llm_disabled`，未配置 `400 llm_not_configured`，本地 provider 带上下文（含 `include_stock`）`400 llm_context_requires_external`，预算/冷却 `429 llm_daily_limit`/`llm_cooldown`，政策拒绝 `422 llm_policy_rejected`；不写审计、不下单 |
| `GET` | `/api/decision/stocks/{code}` | 本地个股只读事实上下文（`date=YYYY-MM-DD` 可选，缺省取最新 `market_daily_fact` 交易日，无事实取上海今日）；仅使用业务日期与抓取日期均不晚于 `as_of_date` 的本地已落库 typed/raw 行；返回 `sections`（`present`/`raw_only`/`missing`）、`citations`、`missing_sections`、`raw_only_sections`、`raw_sections`、`diagnostics`（S-D-01~07 摘要）、`policy`（只读/本地/诊断专用/不改变规则·门控·订单·纸面）与免责声明；不触网、不写库、不写审计；非法代码/日期 400 |
| `GET` | `/api/decision/stocks/{code}/diagnostics` | 版本化个股只读诊断事实（`stock-diag-rules-2026-12-24.1` / `stock-diag-params-2026-12-24.1`，7 条观察规则 `S-D-01`~`S-D-07`）；`status` 仅 `observed`/`raw_only`/`unknown`，缺失保持 UNKNOWN；`diagnostic_only:true` 且 `affects_rules/gates/orders/paper:false`；不参与 P0 动作许可、不调用外部模型、不写审计 |
| `GET` | `/api/decision/llm` | 可选 LLM 增强状态（不含密钥）：`enabled`/`ready`/`base_url`/`model`/`api_key_env`/`api_key_configured`/超时/输出/限流/重试/代理、每日调用与 token 上限、冷却、上下文配置、`prompt_version`、`usage_today`、`cooldown_remaining_seconds`、`budget_exhausted` 与边界说明 |
| `GET` | `/api/decision/llm/calls` | 最近模型调用元数据列表（`limit` 1–100 默认 20）；只含任务/模型/状态/token/耗时/时间，不含提示词、密钥或响应正文 |
| `POST` | `/api/decision/llm/test` | 发送一条最小连接测试请求（不携带本地数据），成功返回 `{ok,model,latency_ms,echo,boundary}`；沿用 LLM 错误码与限流/预算/日志约束 |
| `POST` | `/api/decision/research/compare` | 临时对比本地/外部模型研判草稿（不落库）；支持 `include_stock`/`stock_codes`（仅外部模型）；`mode=team` 时外部侧执行 7 角色流程（市场基本面/新闻舆情/多方/反方风险/保守风险评审/进取风险评审/研判经理），并读取本地历史研判记忆（`research:<id>`，最多 2 篇）与跨交易日相似规则情境（`regime:<date>`，最多 2 例，含可用时的后续指数表现反思）；返回两侧声明/引用差异 `diff` 与 `policy.persisted:false`；外部调用仍受限流/预算/冷却约束 |
| `POST` | `/api/decision/research/stream` | 外部模型 SSE 流式预览（不落库，仅外部 provider，支持 `mode` 为 `explain`/`digest`/`team`，支持 `include_stock`/`stock_codes`）：`meta`/`role`（team 角色进度）/`delta`（未校验实时草稿，team 为经理稿增量）/`done`（已校验草稿）/`error` 事件；team 为 7 次调用，仍受限流/预算/冷却/元数据日志约束，连接关闭取消上游流 |
| `GET` | `/api/decision/alerts` | 本地规则事件提醒（只读派生）：`date=YYYY-MM-DD` 可选；返回严重/提醒/事件计数与事件列表（硬门触发/跳过、Veto、阶段/象限切换、数据缺口）；不写库/审计、不调用外部模型；浏览器通知仅在页面打开且用户授权时生效 |
| `GET` | `/api/decision/paper` | 本地纸面组合：`date=YYYY-MM-DD` 可选；返回当日规则上下文、仓位与 `summary`（`empty`/`within_cap`/`over_cap`/`cap_unknown`、action cap 对照、展示常量提醒）；只读 |
| `POST` | `/api/decision/facts/sync` | 网关汇总 T1 事实（无请求体）：交易日 15:05（Asia/Shanghai）后或非交易时段，从本地网关读取涨跌停明细、上证指数日线、A 股列表/停牌/快照与昨日涨停股日线，按 D27/D36 计算最新收盘交易日事实并单事务写 `market_daily_fact`/`kline_bars` 与 `decision.fact.sync` 审计；F10 概况缺失/不完整时调用 `helpers.market_stat` 补全目标日涨跌家数/成交额（不覆盖已有 F10 值，`diagnostics`/`inputs.summary_source` 标明来源）；其余缺失/不完整字段留空并返回 `diagnostics`；交易时段 409 `market_session_open`，数据未稳定 409，网关错误 502；不改规则/门控、不调用外部模型、不下单 |
| `POST` | `/api/decision/facts/backfill` | 历史区间回填 T1 事实：请求体 `{start_date, end_date, skip_existing?: true}`，仅上海今天之前的历史交易日、单次最多 60 个自然日；读取历史指数日线、F10 涨跌停与昨日涨停股历史日线，按 D27/D36 计算并单事务写 `market_daily_fact`/`kline_bars` 与 `decision.fact.backfill` 审计；`big_loss_count` 恒留空并写诊断；`skip_existing` 默认跳过已有事实、`false` 才覆盖；返回逐日结果与诊断；非法日期/区间 400，网关失败 502 且不写库 |
| `POST` | `/api/decision/facts/import` | 本地导入 T1 市场日事实（`facts`）与/或 `sh000001` 指数日线（`index_bars`）：校验后单事务写 `market_daily_fact`/`kline_bars` 并写 `decision.fact.import` 审计；返回新增/更新、缺失核心字段与 `same_day_unavailable`；不改规则/门控、不调用外部模型、不下单 |
| `GET` | `/api/decision/layers` | 读取 T2–T4 分层事实（正式 v1 列集）：`date=YYYY-MM-DD` 可选，省略取三表最新日；返回题材日事实、个股涨停日事实、百日新高板块日事实、计数与缺失字段汇总；`stock_limits` 含可选 `theme_code`；只读、不写审计、不调用外部模型 |
| `POST` | `/api/decision/layers/import` | 本地显式导入 T2–T4 分层事实：请求体 `{source?, themes?, stock_limits?, new_high_leaders?}`，至少一类；`stock_limits` 可带可选 `theme_code`；单事务 upsert 三表并写 `decision.layer_facts.import` 审计；非法字段/重复主键/超限 400 且整批不写入；不推导缺失字段/题材归属、不改规则/门控、不调用外部模型、不下单 |
| `GET` | `/api/decision/layers/rules` | T2–T4 正式诊断 v1（只读派生）：`date=YYYY-MM-DD` 可选，省略取三表最新日；按正式 v1 规则/参数输出 R-L-01~04、R-T-01~04、R-S-01~02 诊断状态/证据/缺失输入，R-S-03~07 未纳入 v1、为 `not_enabled`；`diagnostic_only:true`，不参与动作许可/门控/摘要/回放/纸面/问答，不写库/审计、不调用外部模型、不下单；非法日期 400，无事实 404 `layer_facts_no_data` |
| `POST` `PUT` `DELETE` | `/api/decision/paper/positions` / `/{id}` | 本地纸面仓位草稿 CRUD：`POST {trade_date, code, name?, theme?, weight_pct, note?}`，`PUT` 改 `code/name/theme/weight_pct/note`，`DELETE` 删除；写 `decision_paper_positions` 与 `decision.paper.position.*` 审计，不改事实/规则/门控、不下单；重复代码 409 `paper_position_exists`，不存在 404 `paper_position_not_found`，总权重 >100% 400 |
| `GET` `POST` | `/api/decision/research` | 研判运行列表（`trade_date`、`limit` 1–50 默认 20）/ 生成研判稿（`trade_date?`、`provider?` 默认 `local_explainer`，可选 `openai_compatible`、`idempotency_key?` ≤128、`include_stock?`、`stock_codes?`）；外部模型需设置启用并配置完成，本地 provider 携带上下文标志（含 `include_stock`）返回 400 `llm_context_requires_external`，输出经引用/政策校验；新建 201 并写审计，幂等重放 200 `reused:true` |
| `GET` | `/api/decision/research/{id}` | 单次研判详情：运行、报告、逐条声明与解析后的引用、步骤与工具轨迹与 `policy`（provider/external_model）；不存在 404 `research_run_not_found` |
| `GET` `POST` | `/api/decision/replay` | D40 纸面回放列表（`limit` 1–50 默认 20）/ 登记并运行（`from?`、`to?`、`pre_registration` 必填 ≤2000）；新建 201 并写审计，无 T+1 收益 409 `decision_replay_no_returns`，无事实 404 `decision_no_data` |
| `GET` | `/api/decision/replay/{id}` | 单次回放详情：登记信息与聚合结果（双模式/双基准/分年/覆盖审计）；不存在 404 `decision_replay_not_found` |
| `GET` | `/api/decision/replay/{id}/export` | 导出回放 `format=json\|csv`（默认 json），附件下载；CSV 为双基准/双模式整体与分年指标表；非法 format 400 |
| `GET` `POST` | `/api/decision/briefs` | 简报表（`kind` 可筛选、`limit` 1–50，含 `provider`/`citations`）/ 手动生成 `{kind:"post_close"\|"pre_open", date?, provider?, include_stock?, stock_codes?}`；本地 provider 携带上下文标志（含 `include_stock`）返回 400 `llm_context_requires_external`；同键复用 200 `reused:true`，新建 201 并写审计；外部模型手动失败不回退；定时自动简报默认不读个股上下文 |
| `GET` | `/api/decision/briefs/{id}` | 单条简报详情；不存在 404 `decision_brief_not_found` |
| `POST` | `/api/sql` | 只读 SQL：单条 `SELECT`/`WITH`/`EXPLAIN`，最多 500 行，5 秒中断 |
| `GET` | `/api/sql/schema` | 全部表的列名与类型（缓存 60 秒，`?refresh=true` 可绕过） |
| `GET` | `/api/data/payloads` | 原始载荷列表（`dataset` `code` `limit` `offset` `format=csv`） |
| `GET` | `/api/data/payloads/{id}` | 单条载荷原文 |
| `GET` | `/api/data/klines` | K 线（`code` `period` `format=csv`） |
| `GET` | `/api/data/quotes` | 快照（`code` `format=csv`） |
| `GET` | `/api/data/minutes` | 分时（`code` `trade_date` `format=csv`） |
| `GET` | `/api/data/ticks` | 逐笔（`code` `trade_date` `format=csv`） |
| `GET` | `/api/data/f10` | F10 文档目录（`code` `entry` `format=csv`）；`f10_documents` 仍按 `(code, entry, section)` 保留最新载荷，不同请求参数变体见 `stock_f10_raw_rows` 与 typed 表的 `query_key` |
| `GET` | `/api/data/f10/document` | 单份 F10 原文（`code` `entry` `section`，缺参 400）；同一 `(code, entry, section)` 只返回最近一次成功落库的载荷，不区分 `query_key` |
| `GET` | `/api/data/f10/detail` | 本地 F10 详情正文（`detail_type`、`record_id` 必填，缺参 400）；读取 `stock_detail_bodies`，不存在 404 `detail_not_found`；返回标题、正文、`content_hash`、`source`、`fetched_at`、`run_id` 与原始行；只读不触网 |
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
| `GET` | `/api/stocks/{code}/shareholder-controllers` | F10 控股股东与实际控制人历史分页（`limit`/`offset`，按报告期倒序） |
| `GET` | `/api/stocks/{code}/top-shareholders` | F10 十大股东历史分页（`limit`/`offset`，按报告期/排名/股东名称排序） |
| `GET` | `/api/stocks/{code}/shareholder-changes` | F10 重要股东持股变动历史分页（`limit`/`offset`，按变动起止日倒序） |
| `GET` | `/api/stocks/{code}/shareholder-change-plans` | F10 股东增减持计划历史分页（`limit`/`offset`，按最新公告日倒序） |
| `GET` | `/api/stocks/{code}/institutions` | F10 机构持股汇总历史分页（`limit`/`offset`，按报告期倒序、来源升序） |
| `GET` | `/api/stocks/{code}/institution-types` | F10 机构持股类型分布历史分页（`limit`/`offset`，按报告期倒序、机构类型/来源升序） |
| `GET` | `/api/stocks/{code}/profit-forecasts` | F10 盈利预测历史分页（`limit`/`offset`，按预测起始年度倒序） |
| `GET` | `/api/stocks/{code}/profit-forecast-actuals` | F10 盈利预测历史实际值分页（`limit`/`offset`，按年份倒序） |
| `GET` | `/api/stocks/{code}/finance-diagnoses` | F10 财务诊断历史分页（`limit`/`offset`，按报告期倒序、分区/来源升序） |
| `GET` | `/api/stocks/{code}/violations` | F10 违规处理（`wgcl`）分页（`limit`/`offset`，按处理日期倒序） |
| `GET` | `/api/stocks/{code}/guarantees` | F10 对外担保（`dbmx`）分页（`limit`/`offset`，按报告期倒序） |
| `GET` | `/api/stocks/{code}/northbound-holdings` | F10 沪深股通持股（`bszj`）分页（`limit`/`offset`，按指标日期倒序） |
| `GET` | `/api/stocks/{code}/allotment-dates` | F10 增发获配日期（`zfpg_bgq`）分页（`limit`/`offset`，按获配日期倒序） |
| `GET` | `/api/stocks/{code}/allotment-details` | F10 增发获配明细（`zfpg`）分页（`limit`/`offset`，按获配日期倒序） |
| `GET` | `/api/stocks/{code}/index-changes` | F10 指数调入调出（`gsgk` section 9）分页（`limit`/`offset`，按调整日期倒序） |
| `GET` | `/api/stocks/{code}/shareholder-rankings` | F10 同行业股东户数排名（`thygdrs`/`ranking`）分页（`limit`/`offset`，按原始行序） |
| `GET` | `/api/stocks/{code}/top-circulating-snapshots` | F10 十大流通股东快照（`ltgd`/`top_circulating`）分页（`limit`/`offset`，按报告期倒序） |
| `GET` | `/api/stocks/{code}/bond-holders` | F10 十大债券持有人（`sdzqcyr`/`bonds`）分页（`limit`/`offset`） |
| `GET` | `/api/stocks/{code}/overall-ratings` | F10 个股综合评分（`ggzp` section `pf`）分页（`limit`/`offset`，按评分日期倒序） |
| `GET` | `/api/stocks/{code}/research-reports` | F10 研究报告（`gszx` section `gsyj`）分页（`limit`/`offset`，按报告日期倒序） |
| `GET` | `/api/stocks/{code}/supervision-measures` | F10 监管措施（`gszx` section `jgcs`）分页（`limit`/`offset`，按发布日期倒序） |
| `GET` | `/api/stocks/{code}/finance-reviews` | F10 财报点评（`cwfx_cbdp`）分页（`limit`/`offset`，按点评日期倒序） |
| `GET` | `/api/stocks/{code}/news-cache` | F10 公告/新闻/路演缓存（`CWSearch.tzx_rcache`）分页：`kind=gg\|xw\|ly`（可选，非法 400）、`from`/`to`、`limit`/`offset`；按 `issue_date` 倒序 |
| `GET` | `/api/stocks/{code}/digest` | F10 公司动态摘要（`zxts`/`zxtstzzhd`）原始行分页：`section=tips\|profile\|events\|news\|announcements\|reports\|roadshows\|interaction`（可选，非法 400）、`limit`/`offset`；只返回原始行 JSON（方法文档未确认字段映射） |
| `GET` | `/api/stocks/{code}/f10/raw` | F10 原始行分页：可选 `entry`、`section`、`query_key`、`limit`/`offset`（默认 200，上限 2000）；返回 `columns`/`row`/`row_cells`/`row_key`/`result_set`/`row_ordinal`/`source`/`fetched_at`/`run_id`；只读不触网 |
| `GET` | `/api/stocks/{code}/data-status` | 画像/财务/估值/报表/股本/股东/分红/主营构成/股本变动/回购/限售流通/解禁明细/控股股东/十大股东/股东变动/增减持计划/机构汇总/机构类型/盈利预测/预测实际/财务诊断/违规处理/对外担保/北向持股/增发获配/指数变动/股东结构补充/综合评分/研报/监管措施/财报点评/公告新闻路演缓存/F10 原始行存在性（`present`/`raw_only`/`missing`）、缺失字段与报表类型、抓取时间、是否超过 7 天、规范化版本与只读策略；另含 `digest_sections` 与 `institution_holdings_status` |
| `POST` | `/api/stocks/{code}/projection/rebuild` | 从已有本地 F10 文档/财务快照重建该股规范化投影并返回计数（含新表与 raw 行计数）；投影重算 `query_key` 并按 variant 幂等重写；不访问外网 |
| `GET` | `/api/sectors`、`/api/sectors/catalog` | 板块目录分页：`category`、`namespace`、`source`（别名）、`q`（代码/名称/别名）、`watched`、`limit`/`offset`；返回 `{items,total,limit,offset,degraded,warnings}` |
| `GET` | `/api/sectors/overview` | 板块总览：`days`（1–14，默认 7）、`as_of`、`category`、`namespace`、`source`、`q`、`watched`、`sort`（`watched`/`name`/`date`/`change_pct`/`main_net`）、`limit`/`offset`；返回 `{as_of,days,items,total,limit,offset,degraded,warnings}`，每项含单一 `series_source`/`flow_source`、`seven_day`、`chart_metric`、`latest`、`flow_latest`、`stale`、`status` 与单位/混源 warning |
| `GET` | `/api/sectors/flow-ranking` | 资金流排行：参数同总览，固定按 `main_net` 排序 |
| `GET` | `/api/sectors/status` | 板块限流诊断（参数/请求/完成/重试/连续失败/冷却/最近成功与错误）、`cache_entries/hits/misses/coalesced`、六表 `counts`、`last_snapshot_at`、`last_flow_at`、`sources`（`tdx:disabled`、`em:available`、`kph:available`、`cninfo:unverified`）；不访问上游 |
| `GET` | `/api/sectors/{sector_id}` | 板块详情：`days`、`as_of`、`source`、`include_raw`；返回 `sector`、`watch`、`aliases`、`series_source`、`seven_day`、`latest`、`chart_metric`、`flow_source`、`flow_latest`、`meta`（单位/陈旧/来源/混源/warnings），`include_raw` 附加目录与同源原始行 |
| `GET` | `/api/sectors/{sector_id}/members` | 成员分页：`q`、`source`、`limit`/`offset`、`refresh`；`refresh=true` 显式刷新，失败且本地非空时保留本地并 `degraded:true`，本地为空返回 502 |
| `GET` | `/api/sectors/{sector_id}/snapshots` | 交易日快照：`days`/`as_of` 或 `from`/`to`、`source`、`limit`/`offset`、`include_raw`；缺值保持 null，不补 0 |
| `GET` | `/api/sectors/{sector_id}/flows` | 资金流：`scope=sector\|member`（默认 `sector`）、`days`/`as_of` 或 `from`/`to`、`source`、`limit`/`offset`、`include_raw`；返回 `flow_source`、`unit_note` 与含 `extra` 的行 |
| `GET` | `/api/sectors/{sector_id}/news` | 本地关联新闻/电报匹配：`from`/`to`、`keyword`、`limit`/`offset`；按名称/别名/前 200 成员精确匹配，不访问上游、不返回正文 |
| `GET` `POST` `DELETE` | `/api/sectors/watchlist`、`/api/sectors/watchlist/{sector_id}` | 观察列表查询 / 添加（`{sector_id,note?}`）/ 删除；写 `sector.watchlist.add|remove` 审计 |
| `GET` `POST` `DELETE` | `/api/sectors/{sector_id}/aliases` | 别名查询 / 新增（`{alias,note?}`）/ 删除（JSON body `{alias}`）；写 `sector.alias.add|remove` 审计 |
| `GET` | `/api/sectors/stock/{code}` | 个股所属板块：默认本地查询；`refresh=true` 手动查询东财并匹配本地目录（缓存 300 秒、不写库），返回 `{code,items,source,degraded,warnings}` |
| `POST` | `/api/sectors/refresh`、`/api/sectors/{sector_id}/refresh` | 显式刷新（`/sync` 为同义路由）：`kind` 为 `catalog`/`members`/`snapshot`/`flow`；返回 `{ok,kind,sector_id,source,upserted,degraded,warnings,diagnostics}`；冷却 429、预算 504、上游 502、开盘啦目标不在 Top-N 422、未配置客户端 503 `gate_uncovered` |
| `POST` | `/api/sectors/tasks` | 创建板块采集任务：`kind`、`source`、`sector_ids`、`codes`、日期/类型/调度/模式等；强制 `concurrency=1`，按 dataset+source+排序后的板块/代码去重（已存在返回 200 `created:false`，新建 201 并写 `sector.task.create` 审计）；`sector.member_flow` 仅任务支持 |
| `GET` | `/api/export/{dataset}` | 统一导出 CSV；可选 `from`/`to`（`YYYY-MM-DD`，含端点，可只传一端）按各数据集业务日期过滤；新闻优先用完整发布日期，缺失或不完整时按首次发现日期；非法或倒置区间返回 400；多数据集或 `format=zip` 打包，带 RFC 5987 中文文件名；原有 `limit`/`offset` 仍有效；板块数据集支持 `sector-catalog`（别名 `sectors`）/ `sector-members` / `sector-snapshots` / `sector-flows` / `sector-watchlist` / `sector-aliases`，可加 `sector_id`、`source`、`code`、`scope=sector\|member`（flows）与日期过滤，列定义见 [`SECTOR_CENTER.md`](SECTOR_CENTER.md)；个股投影另支持 `stock-profile` / `stock-financials` / `stock-valuation` / `stock-statements` / `stock-share-capital` / `stock-shareholder-counts` / `stock-dividends` / `stock-business-composition` / `stock-capital-changes` / `stock-buybacks` / `stock-restricted-listings` / `stock-restricted-details` / `stock-shareholder-controllers` / `stock-top-shareholders` / `stock-shareholder-changes` / `stock-shareholder-change-plans` / `stock-institutions` / `stock-institution-types` / `stock-shareholder-rankings` / `stock-top-circulating-snapshots` / `stock-bond-holders` / `stock-overall-ratings` / `stock-profit-forecasts` / `stock-profit-forecast-actuals` / `stock-finance-diagnoses` / `stock-violations` / `stock-guarantees` / `stock-northbound-holdings` / `stock-allotment-dates` / `stock-allotment-details` / `stock-index-changes` / `stock-f10-raw-rows` / `stock-research-reports` / `stock-supervision-measures` / `stock-finance-reviews` / `stock-news-cache` / `stock-detail-bodies`（个股类需 `code`，`stock-f10-raw-rows` 可加 `entry`/`section`/`query_key` 过滤，`stock-news-cache` 可加 `kind`/`from`/`to`，`stock-detail-bodies` 用 `detail_type`/`record_id`，财务报表可选 `report_type=zcfzb\|lyb\|xjllb`，主营构成可按 `report_date` 过滤；缺失值导出为空单元格） |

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
  | `f10*` / `hy*` / 含 `board` | `f10_documents` | 整份 `ResultSets` 信封按 `entry`+`section` 存为文档；主键取 `code`，板块类方法取 `hy`；同一 `(code, entry, section)` 只保留最近一次载荷，不同请求参数由 typed/raw 表的 `query_key` 区分 |
  | 名称含 `finance` | `financial_snapshots` | 按 `(code, updated_date)` 存一份财务截面；股本/金额按文档口径换算 |
  | 名称含 `capital` | `capital_changes` | 按 `(code, change_date, category)` 存，`c1..c4` 随类别解释 |

  其他 dataset 只保留原始载荷。`f10` 文档不含交易日期，因此不参与水位推进；
  分时/逐笔用任务参数里的 `trading_date`/`trade_date`/`date` 作为交易日，缺省取当日。
  F10 与财务快照落库时还会在同一事务内更新个股规范化投影（见下节），原始载荷仍是唯一事实来源。

### F10 查询维度、原始行与投影（schema v37–v39）

`f10` 载荷落库时，除继续写入 `f10_documents`（仍为 `(code, entry, section)` 主键、最新载荷覆盖）外，
还会在同一个事务中写入 `stock_f10_raw_rows` 并按 `docs/methods/F10-*.md` 已确认字段投影到下列 typed 表：

- **`query_key`**：`q1:` + SHA-256(`entry` + 换行 + gateway 实际返回的 `request_body` 序列化 JSON)。
  `request_body` 取自行情返回而非任务模板，`Params` 数组、`ReqId`、`key`（如 `CWSearch.tzx_rcache`
  的 `gg:0_000034`）、日期等差异会得到不同键，因此同一 `entry`/`section` 的多组请求参数可并存于
  typed/raw 表。`f10_documents` 本身未加 `query_key` 列，同 `(code, entry, section)` 仍只保留最新载荷。
- **`section` 归一**：由实际 `request_body` 推导——`zbyz`/`fhrz_zfhpmx`/`ggzp`/`cwzd`/`idreq` 取 `Params[0]`，
  `zlcc`/`gdyj`/`ybpj`/`gszx`/`zxts` 取 `Params[1]`，`gsgk`（调用方为 `default` 时）与 `fhrz_zfhpmx`
  取 `Params[0]`，`cwfx_cbdp` 归为 `finance_review`，`gdyj_jgcgmx` 归为 `institution_holdings`，
  `zxtstzzhd` 归为 `interaction`；`gdyj` 动作映射为文档分区名（`gdrs→count`、`thygdrs→ranking`、
  `kggd→controller`、`ltgd→top_circulating`、`sdgdbgq→top`、`sdzqcyr→bonds`、`cgbd→changes`、
  `jgcg→institutions`、`jgcgz→institution_types`、`gdzjcjh→plan`），`zxts` 子命令映射为
  `tips`/`profile`/`events`/`news`/`announcements`/`reports`/`roadshows`，`tzx_rcache` 取 `key` 前缀
  `gg`/`xw`/`ly`；无法从载荷证明时回落调用方 section（空为 `default`），不猜测。
- **`source`**：已映射 F10 方法为 `f10.<方法名>:<section>`（如 `f10.governance:wgcl`、
  `f10.shareholders:ranking`、`f10.company_news:gsyj`、`f10.cache_list:gg`、`f10.detail:cwfx`），
  未映射 entry 沿用 `<entry>:<section>`。typed/raw 行均带 `source`、`fetched_at`、`run_id`。
- **`stock_f10_raw_rows`**：所有 F10 载荷的每个 `result_set` 每一行都写入原始行表
  （`columns_json` 保序、`row_cells_json` 保留 `row_cells` 重复列原位置、`row_json` 保存原始行、
  `row_key = r:<SHA-256(row_json)>`、`result_set` 与 `row_ordinal` 从 0 起保留完全相同的重复行），
  主键 `(code, entry, section, query_key, result_set, row_ordinal, source)`。重新投影同一 variant 前先删除
  该 `(code, entry, query_key)` 的旧 raw 行再写入，不同 `query_key` 互不覆盖；未映射分区只写 raw 并计入
  `raw_only_sections`。该方法文档未确认字段含义的 digest（`zxts`/`zxtstzzhd`）、`gsgk` 的
  0/3/4/5/6/20/21/23 分区、`gdyj` 的 `institution_holdings`、`ggzp` 非 `pf` 分区、`ybpj` 非 `ylyctj`
  分区、`cwzd` 未映射分区、`fhrz` 非 `fh` 动作等均保持 raw-only，不猜测标签/单位。
- **v37 typed 表**（均以 `query_key`+`source` 区分 variant，`raw_json` 保留整行）：
  - `stock_violations`：`CWServ.tdxf10_gg_zbyz` `wgcl`，`rec_id`/`T003`/`T004`/`T007`/`T008`/`T009`/`T006` 投影到 `detail_id`/`filing_date`/`progress`/`penalty_decision`/`penalty_published_date`/`case_type`/`extension`。
  - `stock_guarantees`：`zbyz` `dbmx`，`N001`–`N005`/`N008`–`N012` 投影到 `report_date`/`guarantor`/`guaranteed_party`/`amount`/`currency`/`guarantee_type`/`completed_text`/`related_party_text`/`actual_date`/`term`。
  - `stock_northbound_holdings`：`CWServ.tdxf10_gg_zlcc` `bszj`，`N001`–`N006` 投影到 `metric_date`/`holding_pct`/`holding_shares`/`change_shares`/`change_pct`/`close_price`；其他分区 raw-only。
  - `stock_allotment_dates`：`CWServ.tdxf10_gg_fhrz_zfhpmx` `zfpg_bgq`，行内 `rq` 归一日期。
  - `stock_allotment_details`：同 Entry `zfpg`，`rq`（缺失回退请求 `Params[2]` 日期）/`T004`/`T002`/`T003`/`id`/`T007`/`T008`/`T012`/`T009`/`T006`/`jjrq` 投影到获配日期/机构名/股东 ID/明细参数/明细标记/获配数量/申购数量/获配金额/锁定期/机构类型/解禁日。
  - `stock_index_changes`：`CWServ.tdxf10_gg_gsgk` section `9`，`N001`–`N006` 投影到 `announce_date`/`direction`/`index_name`/`announce_day_pct`/`adjust_date`/`adjust_day_pct`；section `8` 仍补充画像。
- **v38 typed 表**：
  - `stock_shareholder_rankings`：`gdyj` `thygdrs`/`ranking`，`zqdm`/`zqjc`/`sc`/`T003`/`T005` 与 `row_order`；该分区文档无报告期字段，不伪造日期。
  - `stock_top_circulating_snapshots`：`gdyj` `ltgd`/`top_circulating`，`rq` + `T004`/`T019` 投影到 `report_date`/`total_shares`/`circulating_shares`（其他流通股东列仅存 `raw_json`）。
  - `stock_bond_holders`：`gdyj` `sdzqcyr`/`bonds`，`zqcode`/`zqname`/`T004`/`T005`。
  - `stock_overall_ratings`：`CWServ.tdxf10_gg_ggzp` 仅 `pf`，`N007` 作为 `as_of_date`，`N001`–`N006`/`N008`–`N012`/`N018` 投影到总分、行业/市场排名与总数、跑赢市场、资金/基本面/新闻/题材评分、行业名与股票名；`N007` 缺失或非 `pf` 分区仅保留 raw。
- **v39 typed 表**：
  - `stock_research_reports`：`CWServ.tdxf10_gg_gszx` `gsyj`，`T011`（`detail_id`）、`T039`（标题）、`T004`（评级）、`T009`（分析师）、`T012`（日期）、`nflag`、`ybdz`。
  - `stock_supervision_measures`：`gszx` `jgcs`，`N001`–`N005` 投影到发布日期/对象/措施/内容/链接；文档未列记录 ID，`detail_id` 不设。
  - `stock_finance_reviews`：`CWServ.tdxf10_gg_cwfx_cbdp` `finance_review`，`rec_id`/`bt`/`jg`/`rq` 到 `detail_id`/`title`/`institution`/`review_date`。
  - `stock_news_cache`：`CWSearch.tzx_rcache` `gg`/`xw`/`ly` 按 kind 映射：`gg` 取 `issue_date`/`title`/`tableid`/`rec_id`/`typecode`/`typename`/`url`/`redistime`/`source`；`xw` 取 `issue_date`/`title`/`tableid`/`rec_id`/`redistime`/`source`/`relatecolumn`（`url` 未文档化保持 NULL）；`ly` 取 `title`/`roadshow_type`/`start_date`/`start_time`/`end_time`/`summary`/`url`（`rec_id` 未文档化保持 NULL）；其他 kind raw-only。
  - `stock_detail_bodies`：`CWServ.tdxf10_gg_idreq`，按请求 `Params[0]`/`Params[1]` 得 `detail_type`/`record_id`，`Title`/`Txt` 投影到 `title`/`content` 与 `content_hash`，主键 `(detail_type, record_id, query_key, source)`。
- **重建与历史兼容**：`POST /api/stocks/{code}/projection/rebuild` 读取本地 `f10_documents`（同 `(code, entry, section)` 只取最新）与 `financial_snapshots`，逐份重算 `query_key` 并幂等重写 typed/raw 行；旧版本写入的行 `query_key=''` 仍可读取。`stock_limit_daily`（T3 规则事实）表结构不变、不新增写入路径，F10 原始行与 typed 表均不写入或影响它。
- **保留与缺失**：缺失数值保持 `NULL`，不伪造 0、单位或中文标签；未确认列保留在 `raw_json`。新表当前未加入 `prune_task_data_before`/全局保留清理的专用删除规则（仅 `f10_documents` 仍在任务清理中），`stock_f10_raw_rows` 会随每次成功投影保留原始行，长期运行需后续清理策略。

### 个股数据投影（schema v27）

`f10` 落库与 `financial_snapshots` 写入会投影到 `stock_profiles`、`stock_financial_periods`、`stock_financial_metrics`、`stock_valuation_snapshots`；
所有投影行带 `source`、`fetched_at`、`run_id`，缺失字段保持 `NULL`，不以 0 或猜测值填充：

- **画像**：`CWServ.tdxf10_gg_comreq` 的 `request_body.Params[0]="gpquery"` 取名称/市场（`T003`/`sc`）；`"rdtcgn"` 取主题概念（`t001`/`t002`）；`CWServ.tdxf10_gg_gsgk` 的 section `8` 取证券类别/上市日期（`T035`/`T031`）；`corporate.finance_batch` 财务快照补充行业/地区/上市日期/股本/股东户数。未确认字段的 section（如 `gsgk` section 0）不解析、不猜测；同名文档冲突时以最新原始载荷为准。
- **财务**：`corporate.finance_batch` 快照按 `(code, updated_date, "snapshot")` 建立财务期间，并把已换算为元/股/户的字段写成命名指标（`eps`/`bvps`/`total_assets`/`net_assets`/`revenue`/`net_profit`/`operating_profit`/`total_shares`/`float_shares`/`shareholders`）；未提供公告日/可用日时保持 `NULL`，不伪造时间点。gpcw 位置化财报仍原样保留，不强行映射字段名。
- **估值**：`HQServ.hq_nlp_gpsj` 的 `result_sets` 行按 `DATE`（`YYYYMMDD`/`YYYY-MM-DD`）归一日期，投影 `PETTM`/`PEBFW`/`PBMRQ`/`PBBFW`/`PCFOCFTTM`/`PSTTM`/`PEG`/`AVGMVM`/`ALIQMV` 到估值快照；整行均无可识别估值字段则跳过。
- **财务报表**：`CWServ.tdxf10_gg_cwfx` 的 `request_body.Params[1]`（`zcfzb`/`lyb`/`xjllb`）与行内 `nhytype`（0 通用企业、1 银行、2 券商、3 保险）决定模板；仅复用已验证的 `etdx::f10::fields` 字典生成 `field_label`，重复列保留 `field_key` 的 `__2` 投影名，未映射列保留原始键并把 `field_label` 置空，`unit` 不猜测保持 `NULL`，`field_note` 保留口径说明。缺少 `nhytype`、未知模板或 `rtype` 与请求类型冲突时整份报表跳过，原始文档仍保留；gpcw 位置化财报仍原样保留。
- **主营业务构成**：`CWServ.tdxf10_gg_jyfx` 仅在请求动作为 `zygc`/`composition` 时投影主营构成（报告期取行内 `rq`，缺失时回退请求参数；`N000` 分类、`N001` 序号、`N002` 构成名称、`N003` 主营收入、`N004` 收入占比、`N005` 主营成本、`N006` 成本占比、`N007` 毛利、`N008` 利润占比、`N009` 毛利率）。缺少构成名称或全部数值字段均为空的行跳过，其他分区不解析，缺失字段保持 `NULL`。
- **股本结构扩展**：`CWServ.tdxf10_gg_gbjg` 在动作 `gbbd`/`changes` 时投影股本变动（`T002` 变动日期；`T003` 变动后总股本、`T004` 变动前总股本、`T006` 变动数量、`T007` 变动比例、`T008` 变动原因码），在 `gphg`/`buyback` 时投影股票回购（`N001` 最新公告日缺省回退 `N004`；`N002` 进度、`N004` 首次公告日、`N005` 已回购数量、`N006` 已回购占比、`N007` 回购均价、`N008` 拟回购金额上限、`N009`/`N010` 起止日、`N021` 用途、`closep` 最新收盘价），在 `xslt`/`restricted` 时投影限售流通（`T003` 解禁日、`T011` 公告日、`T013` 起始日、`T010` 解禁股份数、`T014` 解禁数量（万股）、`T004` 解禁市值（万元）、`cur` 查询日期、`T012` 状态、`T006` 股份来源、`price` 相关价格）；`CWServ.tdxf10_gg_gbjg_xsjjmx` 投影限售解禁明细（`T007` 股东名称必填，`T003` 解禁日缺省回退请求日期；`T004` 解禁数量、`T011` 公告日、`xsyy` 解禁原因、`cur` 查询日期），明细数量按原始数值保存、不推断单位。缺少关键日期/名称或全部数据字段为空的行跳过，其他动作不解析，缺失值保持 `NULL`。
- **股东研究扩展**：`CWServ.tdxf10_gg_gdyj` 在动作 `kggd`/`controller` 时投影控股股东与实际控制人（`T001` 报告期；`kggd` 控股股东、`sjkzr` 实际控制人、`zzkzr` 最终控制人、`T004`/`T006` 控股与合计持股比例、`t005` 控股数量、`T008`/`T009` 控制链文本、`N005` 控制人摘要、`N006` 公司全称），在 `sdgdbgq`/`top` 时投影十大股东（`rq` 报告期、`gd` 股东名称、`cgs` 持股数、`bl` 持股比例、`xz` 股份性质、`lb` 股东类别、`stp` 排名），在 `cgbd`/`changes` 时投影重要股东持股变动（`qs`/`jz` 起止日、`T005` 股东名称、`T006` 成交均价、`T007` 变动数量、`T008` 变动后持股数、`T009` 变动方式、`T011` 身份），在 `gdzjcjh`/`plan` 时投影股东增减持计划（`N001` 最新公告日、`N002` 方向、`N003` 股东名称、`N004` 股东身份、`N005` 拟变动数量上限、`N006` 拟变动上限占比、`N008` 拟变动资金上限、`N009`/`N010` 起止日、`N011` 进度、`N012` 详情记录 ID；`N007` 保留字段不解析）。缺少关键日期/名称或全部数据字段为空的行跳过，其他分区不解析，缺失值保持 `NULL`。
- **机构持股与类型分布**：`CWServ.tdxf10_gg_gdyj` 在动作 `jgcg`/`institutions` 时投影机构持股汇总（`T002` 报告期必填；`T003` 机构家数、`T005` 持股数量合计、`T006` 持股变动数量、`T007` 持仓市值、`T008` 持股比例、`T010` 持仓市值占比、`T014` 户均持股），在动作 `jgcgz`/`institution_types` 时投影机构类型分布（报告期取 `request_body.Params[3]` 归一日期，缺失则跳过该载荷；`T003` 机构类型必填、`T005` 持股数量、`T008` 持股比例、`T012` 变动市值、`sT012` 变动说明）。缺少关键日期/类型或全部数据字段为空的行跳过，其他动作不解析，缺失值保持 `NULL`。
- **盈利预测与财务诊断**：`CWServ.tdxf10_gg_ybpj` 仅在请求动作为 `ylyctj`/`forecast` 时投影盈利预测：按 `result_sets` 位置读取 `table0`（`nyear` 预测起始年度、`flag` 对齐标记）、`table1`（`T036/T037/T038` 未来三年预测 EPS、`T033/T034/T035` 归母净利润、`T021/T022/T023` 营业收入）、`table2`（`T002` 年份、`T055` 历史 EPS、`T018` 历史归母净利润）、`table4`（`t023` 预测机构数量）；缺少起始年度或全部预测/机构字段为空时跳过预测行，实际值行缺少年份或全部数值为空时跳过，其他分区不解析，文档未标注单位按原样数值保存。`CWServ.tdxf10_gg_cwzd` 仅投影文档确认的能力诊断分区 `yynl`/`ylnl`/`cznl`/`cznl2`/`xjl`/`zczl`（`N002` 报告期；`N000` 股票名称、`N001` 对比行业、`N003` 排名、`N004` 排名变化、`N005` 评价等级码、`N006` 综合评分、`N007` 分位）与 `zzyj`（`N001` 报告期、`N002` Z 值），其他分区与未确认指标列不解析，缺失值保持 `NULL`。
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
  最多重试 2 次（指数退避）；429 遵守 `Retry-After` 进入冷却，签名错误/403 使用配置的冷却（默认 15 分钟），
  超时/连接失败/5xx 重试耗尽使用不超过 60 秒的短冷却；冷却期内不再发起请求。控制台采集与实时页共用同一
  客户端和限流状态。仅供个人研究参考，请保留原文链接并遵守财联社使用条款，不要批量转售或绕过付费内容。
- **新浪财经 7×24**：`source=sina`，`scope_key=news:sina:all`，`kind=telegraph`；按 `page` 正向分页
  （网关返回 `next_page`），完整 `rich_text` 写入 `news_bodies`（`detail_type=sina_content`），不调用
  `f10.detail`。`SinaClient` 无请求签名，但使用独立的新浪限流/重试/冷却/超时/代理设置与独立客户端限流状态，
  接口同样为未公开文档的公网 HTTPS，可能限流或变更；请遵守新浪财经使用条款。超时/连接失败/5xx 重试
  耗尽与财联社一样进入不超过 60 秒的短冷却，403/429 才使用配置的完整冷却；成功请求后清除 `last_error`，
  错误记录会附带来源与请求路径。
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
- **F10 公司资讯/公告/路演与正文**：`news.company` 走 `f10.company_news`（请求默认 `section=gsyj`，
  任务参数只发送 `code`/`page`/`page_size`）；`announcements`/`roadshow`/`digest` 分别走
  `f10.announcements`/`f10.roadshows`/`f10.digest`，其中 `digest` 固定发送 `section:"news"`、
  非分页且不推进水位。`f10.cache_list`（`gg`/`xw`/`ly`）、`f10.company_news` 的 `jgcs`/`finance_review`、
  `f10.digest` 其余分区与 `f10.detail` 通过通用 F10 采集路径（`dataset=f10.*` 或 `method=f10.company_news`/
  `f10.cache_list`/`f10.digest`/`f10.detail`）落库，分别投影到 `stock_news_cache`、`stock_research_reports`/
  `stock_supervision_measures`/`stock_finance_reviews`、`stock_f10_raw_rows` 与 `stock_detail_bodies`，
  不写入 `news_articles`；`news_articles` 表结构未新增 F10 feed 维度列，原有 `scope_key` 与去重语义不变。
- **正文抓取落库**：非电报作用域在 `news.body.enabled=1` 且 `news.body.detail_type` 非空时调用
  `f10.detail`；成功后除写 `news_bodies(article_id, detail_type)` 外，还按 `detail_type`+`record_id`
  写入 `stock_detail_bodies`（`source=f10.detail:<detail_type>`），供 `GET /api/data/f10/detail` 读取。
  当前未实现按 feed 分区的 `detail_type` 注册表白名单，配置值会直接发送给网关；空/空白类型仍拒绝并写
  `news.body_unknown` 审计。方法文档与 [`acceptance/v3.6.0.md`](acceptance/v3.6.0.md) 涉及 `cwfx`、`sjqd`、`xw`；
  2026-12-24 实网复核仅热点题材 `sjqd` 返回 `Title`/`Txt` 并可投影到 `stock_detail_bodies`，财报点评 `cwfx`
  与行业资讯/研报 `xw` 在多个真实 `rec_id` 上均返回上游占位单行 `{"0":0}`（保留原始行、不投影正文，
  `/api/data/f10/detail` 返回 404），不作为可读正文来源并保持默认关闭；`sjqd` 不得用于市场新闻
  （实测返回空 `Content`），其他未确认类型保持关闭。
- **F10 采集路径与限流**：通用 F10 任务经 `run_task` → `call_with_retry`（按任务 `timeout_ms`、重试与并发
  分片）→ `persist_f10` → `project_f10_payload_in_batch`；`persist_f10` 的代码来源依次为
  `params.code`/`params.hy`、载荷 `code`、`request_body.Params[0]`（`gszx`/`cwfx_cbdp`/`zxts`/`zxtstzzhd`）
  或 `CWSearch.tzx_rcache` 的 `key`；`f10.detail` 允许空 `code` 文档键以便只投影正文。
  生产网关仅按连接池大小限制并发（`ThrottledRpc` 进程级并发上限），**没有** F10 专用请求间隔限流器或
  `f10.news.*` 间隔/字节配额；F10 不接入 `news.cls`/`news.sina`/`cninfo`/`market` 的独立限流器，
  生产 `TdxClient` 也未接入这些代理设置。真实源采集时需控制任务并发/重试并观察网关错误，避免放大请求。
- **深链**：我的数据页深链仍只解析 `code` 与 `from=telegraph`，未增加 `tab` 参数；决策台各 Tab 深链
  （`#/decision?tab=...`）不受本批影响。

### 巨潮资讯（CNINFO）

独立页面 `#/cninfo` 与个股详情「巨潮公告」区块接入巨潮资讯公开披露，包含公告/PDF、互动易问答、公司资料与数据中心四个 Tab：
公告按公司目录 `org_id` 分页查询，PDF 仅在打开时按需缓存；互动易按股票与回复状态查询；公司资料组合 IRM 公司头与公司介绍；
数据中心覆盖公司概况/介绍、主要指标、历史分红、十大股东/流通股东、股本结构、股东户数、基金持仓、限售解禁、股权质押、再融资、诚信情况与所属板块。
所有请求共用独立巨潮限流器（默认 5 秒间隔、20% 抖动、1 次重试、30 分钟冷却），状态见 `/api/cninfo/status`。
采集任务 dataset 支持 `cninfo.announcements`、`cninfo.irm`、`cninfo.profile`、`cninfo.datacenter`；数据中心任务参数 `datacenter_dataset` 指定数据集。
完整接口、设置、表结构与边界见 [`CNINFO.md`](CNINFO.md)。超时/连接失败/5xx 重试耗尽同样只进入不超过
60 秒的短冷却，403/429 才使用配置的完整冷却；成功请求后清除 `last_error`，错误记录附带来源与请求路径。

### 公共数据源限流设置

财联社、新浪 7×24 与市场雷达使用各自独立的限流/重试/超时/代理参数，分别在「设置 → 财联社 7×24」、
「设置 → 新浪财经 7×24」与「设置 → 市场雷达」中修改，均需重启控制台后生效。市场雷达内部所有公网来源
（财联社、财联社 api3、东方财富 push2ex/push2delay、同花顺、开盘啦实时/历史、问财）共用同一相邻请求
间隔限流器；403/429 进入全源冷却，超时/连接失败/5xx 重试耗尽只进入 `min(cooldown_seconds, 60)` 秒的
短冷却，且该短冷却按来源隔离，单个上游故障不会锁住其他面板。状态接口同时提供
`global_cooldown_remaining_ms` 与 `upstream_cooldowns`（`{ upstream, remaining_ms }` 列表），前端分别显示
“全源冷却”和“部分来源冷却”；`last_error` 会追加来源与请求路径（如 `operation deadline elapsed [levizhang /getCookie phase=connect]`），
并在任意请求成功后清空 `last_error` / `last_error_at`：

| 键 | 默认 | 范围 | 作用 |
| --- | --- | --- | --- |
| `news.cls.min_interval_ms` | 1200 | 800–60000 | 相邻请求最小间隔（毫秒） |
| `news.cls.jitter_percent` | 15 | 0–50 | 在最小间隔上增加的随机抖动百分比 |
| `news.cls.max_retries` | 2 | 0–5 | 超时/连接失败/5xx 的最大重试次数 |
| `news.cls.retry_base_delay_ms` | 2000 | 100–60000 | 指数退避基础延迟（毫秒） |
| `news.cls.cooldown_seconds` | 900 | 30–7200 | 签名错误/403/429 后的冷却秒数；超时/连接失败/5xx 重试耗尽使用 `min(值, 60)` 秒 |
| `news.cls.timeout_ms` | 8000 | 1000–60000 | 单次请求连接与读取总超时（毫秒） |
| `news.cls.proxy` | 空 | ≤512 字符 | 可选 HTTP(S) 代理地址，如 `http://127.0.0.1:7890`；留空直连；保存前校验 URL |
| `news.sina.min_interval_ms` | 1200 | 800–60000 | 新浪 7×24 独立相邻请求最小间隔（毫秒），与财联社互不共享 |
| `news.sina.jitter_percent` | 15 | 0–50 | 新浪在最小间隔上增加的随机抖动百分比 |
| `news.sina.max_retries` | 2 | 0–5 | 新浪超时/连接失败/5xx 最大重试次数 |
| `news.sina.retry_base_delay_ms` | 2000 | 100–60000 | 新浪指数退避基础延迟（毫秒） |
| `news.sina.cooldown_seconds` | 900 | 30–7200 | 新浪 403/429 后的冷却秒数；超时/连接失败/5xx 重试耗尽使用 `min(值, 60)` 秒 |
| `news.sina.timeout_ms` | 8000 | 1000–60000 | 新浪单次请求连接与读取总超时（毫秒） |
| `news.sina.proxy` | 空 | ≤512 字符 | 新浪独立可选 HTTP(S) 代理地址；留空直连；保存前校验 URL |
| `market.min_interval_ms` | 1200 | 800–60000 | 市场雷达所有公网来源共用的相邻请求最小间隔（毫秒） |
| `market.jitter_percent` | 15 | 0–50 | 市场雷达在最小间隔上增加的随机抖动百分比 |
| `market.max_retries` | 2 | 0–5 | 市场雷达超时/连接失败/5xx 最大重试次数 |
| `market.retry_base_delay_ms` | 2000 | 100–60000 | 市场雷达指数退避基础延迟（毫秒） |
| `market.cooldown_seconds` | 900 | 30–7200 | 市场雷达 403/429 后的全源冷却秒数；超时/连接失败/5xx 重试耗尽按来源使用 `min(值, 60)` 秒 |
| `market.timeout_ms` | 8000 | 1000–60000 | 市场雷达单次请求连接与读取总超时（毫秒） |
| `market.proxy` | 空 | ≤512 字符 | 市场雷达可选 HTTP(S) 代理地址；留空直连；保存前校验 URL |
| `cninfo.min_interval_ms` | 5000 | 800–60000 | 巨潮公告/互动易/公司资料/数据中心/PDF 共用相邻请求最小间隔（毫秒） |
| `cninfo.jitter_percent` | 20 | 0–50 | 巨潮在最小间隔上增加的随机抖动百分比 |
| `cninfo.max_retries` | 1 | 0–5 | 巨潮超时/连接失败/5xx 最大重试次数 |
| `cninfo.retry_base_delay_ms` | 5000 | 100–60000 | 巨潮指数退避基础延迟（毫秒） |
| `cninfo.cooldown_seconds` | 1800 | 30–7200 | 巨潮 403/429 后的冷却秒数；超时/连接失败/5xx 重试耗尽使用 `min(值, 60)` 秒 |
| `cninfo.timeout_ms` | 15000 | 1000–60000 | 巨潮接口单次请求超时（毫秒） |
| `cninfo.pdf_timeout_ms` | 30000 | 1000–120000 | 巨潮 PDF 下载超时（毫秒） |
| `cninfo.proxy` | 空 | ≤512 字符 | 巨潮可选 HTTP(S) 代理地址；留空直连；保存前校验 URL |
| `cninfo.daily_request_budget` | 200 | 1–10000 | 巨潮每日请求预算（状态展示/调度参考） |
| `cninfo.max_pages_per_query` | 5 | 1–20 | 巨潮单次同步默认最大页数 |
| `sector.min_interval_ms` | 5000 | 5000–60000 | 板块中心独立相邻请求最小间隔（毫秒），串行且抖动只增加等待 |
| `sector.jitter_percent` | 20 | 0–50 | 板块中心在最小间隔上增加的随机抖动百分比 |
| `sector.max_retries` | 1 | 0–5 | 板块中心超时/连接失败/5xx 的最大重试次数 |
| `sector.retry_base_delay_ms` | 2000 | 100–60000 | 板块中心指数退避基础延迟（毫秒） |
| `sector.cooldown_seconds` | 1800 | 30–7200 | 板块中心 403/429 后的冷却秒数；超时/连接失败/5xx 重试耗尽使用 `min(值, 60)` 秒 |
| `sector.timeout_ms` | 15000 | 1000–60000 | 板块中心单次请求总超时（毫秒） |
| `sector.operation_budget_ms` | 90000 | 10000–300000 | 板块中心单次刷新/操作累计预算（毫秒） |
| `sector.max_sectors_per_run` | 20 | 1–200 | 板块中心单次任务/刷新最多处理的板块数 |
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
| `decision.llm.context_max_chars` | 6000 | 500–20000 | 新闻/市场缓存/个股事实上下文共享的最大字符数；超出返回 `400 llm_context_too_large` |
| `decision.llm.news_max_items` | 8 | 1–30 | 单次研判/问答附带本地新闻的最大条数（只读已落库数据） |
| `decision.brief.provider` | `local_deterministic` | `local_deterministic` / `openai_compatible` | 定时简报生成方式；外部模型失败或未就绪时自动回退本地 |

模型 API Key 只从环境变量 `ETDX_LLM_API_KEY` 读取（启用外部模型时必填；本地无鉴权端点可填任意非空占位值），不提供设置写入接口，也不会写入数据库或日志；控制台不会自动读取 `.env` 文件，请通过系统环境或启动脚本注入（可让启动脚本加载被忽略的 `.env`）。每次外部模型调用只写元数据日志 `llm_call_log`（任务/模型/提示词版本/状态/错误码/token/耗时/时间），不保存提示词、密钥或响应正文。

F10 个股采集（含 `f10.company_news`/`f10.cache_list`/`f10.digest`/`f10.detail`）没有独立的间隔限流设置，也未接入上述
`news.cls`/`news.sina`/`cninfo`/`market` 限流器或代理配置：它受任务 `timeout_ms`/重试、采集并发分片与网关连接池并发
上限约束。受控真实源采集应限制任务并发、避免重试风暴，并在 429/连续超时/认证失败时停止并记录。

板块中心使用独立的 `sector.*` 限流器（上表 8 项；默认 5 秒间隔、20% 抖动、1 次重试、30 分钟冷却、15 秒超时与 90 秒操作预算），
只约束板块中心自己的 F10/Market/东财客户端与刷新/采集请求，不与市场雷达、F10 个股采集或巨潮共享间隔与冷却状态；
对应设置键在 `/api/settings` 中为 `sector.*`，修改后需重启控制台生效。板块中心复用市场代理 `market.proxy`，没有独立的 `sector.proxy`。
F10 历史板块接口另有串行限流（最小间隔 ≥300ms、每个上海自然日 ≤200 次）。板块中心状态与缓存统计见 `GET /api/sectors/status`。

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
Schema v31 增加 `stock_capital_changes`、`stock_buybacks`、`stock_restricted_listings`、`stock_restricted_details`，规范化 F10 股本变动、股票回购、限售流通与限售解禁明细（缺少关键日期/名称或全部数据字段为空的行跳过，缺失字段保持空值）；
Schema v32 增加 `stock_controllers`、`stock_top_shareholders`、`stock_shareholder_changes`、`stock_shareholder_change_plans`，规范化 F10 控股股东/实际控制人、十大股东、重要股东持股变动与股东增减持计划（仅投影对应动作，缺少关键日期/名称或全部数据字段为空的行跳过，缺失字段保持空值）。
Schema v33 增加 `stock_institutions`、`stock_institution_types`，规范化 F10 机构持股汇总与机构类型分布（仅投影 `jgcg`/`jgcgz` 动作，缺少关键日期/类型或全部数据字段为空的行跳过，缺失字段保持空值）。
Schema v36 增加 `stock_profit_forecasts`、`stock_profit_forecast_actuals`、`stock_finance_diagnoses`，规范化 F10 盈利预测（首/次/第三年预测与历史实际）与财务诊断（仅文档确认分区/字段，缺失值保持空值）。
Schema v37 增加 F10 原始行表 `stock_f10_raw_rows` 与治理/持仓/获配/指数变动规范化表 `stock_violations` / `stock_guarantees` / `stock_northbound_holdings` / `stock_allotment_dates` / `stock_allotment_details` / `stock_index_changes`（所有 F10 载荷的完整结果集行都保留原始 JSON；未确认分区只写 raw，缺失字段保持 `NULL`）。
Schema v38 增加 F10 股东结构补充与个股总评规范化表 `stock_shareholder_rankings` / `stock_top_circulating_snapshots` / `stock_bond_holders` / `stock_overall_ratings`（仅投影文档确认字段，机构持股明细与非 `pf` 总评分区只保留原始行）。
Schema v39 增加 F10 公司资讯与正文规范化表 `stock_research_reports` / `stock_supervision_measures` / `stock_finance_reviews` / `stock_news_cache` / `stock_detail_bodies`（公告/新闻/路演按 kind 投影；digest 未确认字段只保留原始行；`news_articles` 表结构不变）。
Schema v40 增加板块中心表 `sector_catalog` / `sector_members` / `sector_snapshots` / `sector_flows` / `sector_watchlist` / `sector_aliases` 与 `sector.` 数据集新鲜度预期（附加式迁移，不改动 v37–v39 个股表与数据）。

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
`stock_financial_statements`、`stock_share_capital`、`stock_shareholder_counts`、`stock_dividends`、`stock_business_compositions`、`stock_capital_changes`、`stock_buybacks`、`stock_restricted_listings`、`stock_restricted_details`、`stock_controllers`、`stock_top_shareholders`、`stock_shareholder_changes`、`stock_shareholder_change_plans`、`stock_institutions`、`stock_institution_types`、`stock_profit_forecasts`、`stock_profit_forecast_actuals`、`stock_finance_diagnoses`、
`stock_violations`、`stock_guarantees`、`stock_northbound_holdings`、`stock_allotment_dates`、`stock_allotment_details`、`stock_index_changes`、`stock_f10_raw_rows`、`stock_shareholder_rankings`、`stock_top_circulating_snapshots`、`stock_bond_holders`、`stock_overall_ratings`、`stock_research_reports`、`stock_supervision_measures`、`stock_finance_reviews`、`stock_news_cache`、`stock_detail_bodies`、
`cninfo_companies`、`cninfo_announcements`、`cninfo_document_cache`、`cninfo_irm_questions`、`cninfo_company_profiles`、
`cninfo_datacenter_records`、`cninfo_datacenter_sync`、
`sector_catalog`、`sector_members`、`sector_snapshots`、`sector_flows`、`sector_watchlist`、`sector_aliases`。

`admin_users` 与 `admin_sessions` 是 3.4.8 之前登录体系留下的历史表，代码中已无任何读写。
schema v6 迁移会 `DROP TABLE IF EXISTS` 把两者删掉；升级前 `Store` 会在数据库旁写入
`<库名>.pre-v6.bak`，删除不可撤销时仍有一份可回退的副本。

schema 版本当前为 **40**，迁移只向前。v3–v6 增加财务/股本/索引与运行分片快照；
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
v31 增加 F10 股本结构扩展规范化表 `stock_capital_changes` / `stock_buybacks` / `stock_restricted_listings` / `stock_restricted_details`（仅投影对应股本结构动作与解禁明细 Entry，缺少关键日期/名称或全部数据字段为空的行跳过）；
v32 增加 F10 股东研究核心规范化表 `stock_controllers` / `stock_top_shareholders` / `stock_shareholder_changes` / `stock_shareholder_change_plans`（仅投影 `kggd`/`sdgdbgq`/`cgbd`/`gdzjcjh` 动作，缺少关键日期/名称或全部数据字段为空的行跳过）。
v33 增加 F10 机构持股规范化表 `stock_institutions` / `stock_institution_types`（仅投影 `jgcg`/`jgcgz` 动作，缺少关键日期/类型或全部数据字段为空的行跳过）；
v34 增加巨潮公司目录、公告元数据与按需 PDF 缓存表 `cninfo_companies` / `cninfo_announcements` / `cninfo_document_cache`；
v35 增加巨潮互动易问答、公司资料与数据中心记录/同步表 `cninfo_irm_questions` / `cninfo_company_profiles` / `cninfo_datacenter_records` / `cninfo_datacenter_sync`。
v36 增加 F10 盈利预测/实际值与财务诊断规范化表 `stock_profit_forecasts` / `stock_profit_forecast_actuals` / `stock_finance_diagnoses`（仅投影文档确认字段与分区，缺失值保持空值）；
v37 增加 F10 原始行表 `stock_f10_raw_rows` 与治理/持仓/获配/指数变动表 `stock_violations` / `stock_guarantees` / `stock_northbound_holdings` / `stock_allotment_dates` / `stock_allotment_details` / `stock_index_changes`（所有 F10 结果集行保留原始 JSON 与 `query_key`，未确认分区只写 raw）；
v38 增加股东结构补充与个股总评表 `stock_shareholder_rankings` / `stock_top_circulating_snapshots` / `stock_bond_holders` / `stock_overall_ratings`；
v39 增加 F10 资讯/研报/监管/点评/公告路演缓存与详情正文表 `stock_research_reports` / `stock_supervision_measures` / `stock_finance_reviews` / `stock_news_cache` / `stock_detail_bodies`（digest 未确认字段只保留原始行；不修改 `news_articles`）；
v40 增加板块中心表 `sector_catalog` / `sector_members` / `sector_snapshots` / `sector_flows` / `sector_watchlist` / `sector_aliases` 与 `sector.` 新鲜度预期。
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
  `f10*` 除 `f10_documents` 外还会写 `stock_f10_raw_rows` 与文档确认的 typed 表，未确认分区只保留原始行。
- **F10 查询变体与旧文档键**：`f10_documents` 仍以 `(code, entry, section)` 为主键，同一组合的不同
  请求参数（不同日期/`ReqId`/`Params`）只保留最新载荷；完整变体保存在 `stock_f10_raw_rows` 与 typed 表的
  `query_key` 维度。`/api/data/f10/document` 不接收 `query_key`，也不做多 variant 冲突检测（直接返回最新）。
- **F10 分页与窗口沿用通用采集**：F10 任务仍使用通用 `params.page` 偏移分页（`max_pages > 1` 才启用，
  `gateway_params` 只移除配置对象），没有 F10 专用 `page_number`/短页判据；增量/回填模式还会按通用的
  `news.*`/`f10.*` 规则推断并注入 `start_date`/`end_date`（显式 `params.window`/`start_date` 优先），
  若具体端点不接受这些参数需在任务里显式声明窗口或使用 `full` 模式。
- **F10 板块只归档不建列，板块中心另走适配器**：`f10.hy_*`（板块行情/资料/成分）返回的列名是 `T001…T0xx`，没有任何字段
  标签，硬造列等于编造语义。控制台仍把整份 `ResultSets` 存进 `f10_documents`，主键用 `hy`
  （如 `881319`）；需要结构化列时先确认列序含义再加适配器。板块中心只把已确认字段解析到
  `sector_*` 表（F10 `board_trading`/`board_flow` 的确认列及东财/开盘啦字段），未确认字段保留
  `raw_json`/`extra_json`，金额与涨跌幅单位保持 `unknown`；CNINFO `sector_plate` 未验证，不抓取；
  `tdx` 板块通道禁用。板块数据保留策略尚未调用 `prune_sector_*`；`/api/catalog` 也未登记
  `/api/sectors*` 与 `/api/export/sector-*` 条目。详见 [`SECTOR_CENTER.md`](SECTOR_CENTER.md)。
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
  不含交易所节假日历。决策台个股只读联动（`GET /api/decision/stocks/{code}`、`/diagnostics` 与
  `include_stock`/`stock_codes`）只读取本地已落库个股 typed/raw 事实，按业务日期与抓取日期过滤，
  缺失/仅原始行不补值、不触发上游请求，诊断层 `S-D-01~07` 为 `diagnostic_only`，不参与 P0 动作许可、
  门控、订单、纸面或回放。完整口径与限制见 [`DECISION_CONSOLE.md`](DECISION_CONSOLE.md)。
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
