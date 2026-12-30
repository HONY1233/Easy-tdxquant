# 变更记录

> 说明：v3.4.0–v3.6.0 为本分支早期本地开发版本记录；当前发布版本线已统一锁定为 v3.3.8（与上游主分支同步）。

## 本分支未发布（schema v37–v40）

- **交付方向切换（2026-12-26）**：不再构建或发布 Windows 单文件 EXE，移除 `.github/workflows/windows-unified-exe.yml`、`scripts/release/build_windows_exe.py` 与 `scripts/release/sign_windows.ps1`，`publish.yml` 的 Windows job 替换为通用 Linux x86_64 控制台 job；新增 `scripts/release/package_console.py` 生成确定性的 `dist/etdx-console-<版本>-linux-x86_64.tar.gz` 与 `dist/SHA256SUMS-console.txt`，打包前用 `objdump -T` 校验最高 GLIBC 符号版本不超过 2.34（运行要求 Linux x86_64 + glibc 2.34+，不绑定发行版），发布流水线在解包后的临时目录冒烟 `/api/health` 与首页标题并随 GitHub Release 上传。README、控制台与发布政策文档同步为 Linux 原生控制台 + 浏览器访问。
- **公共数据源稳定性修复**：F10/Market/News/CNINFO 共用的 Windows 系统 DNS 路径过滤不可路由的占位 IPv6、未指定作用域 link-local 和无效地址并去重，优先 IPv4 名称服务器，成功解析结果缓存最多 60 秒（最多 64 条）；市场雷达的失败冷却拆分为全源（403/429）与按来源隔离的短冷却（超时/连接失败/5xx 重试耗尽，最长 60 秒），财联社/新浪/巨潮重试耗尽同样使用不超过 60 秒的短冷却；市场状态新增 `global_cooldown_remaining_ms` 与 `upstream_cooldowns`，前端区分“全源冷却”与“部分来源冷却”；板块中心重试耗尽同样使用不超过 60 秒的短冷却；`last_error` 追加来源、请求路径与失败阶段（如 `operation deadline elapsed [levizhang /getCookie phase=connect]`），并在成功请求后清空 `last_error` / `last_error_at`。
- **界面 P0 骨架**：首页顶部接入只读 G1–G5 阶段门控条与 `GET /api/workbench/gates`（上游未就绪时下游显示禁用与缺口，不伪造通过）；新增 `LayerSplit` 将决策台规则输出与可选解释分层，新增可展开 `ProvenanceTag` 并在个股画像来源展示；保留 `#/stock?code=` 与 `#/data?code=` 深链兼容。
- **界面 P1 研究增量**：侧栏按「值守 / 研究 / 决策 / 情报 / 数据」重排，新增 `#/stock?code=` 个股工作台，在 `#/data` 全量 F10 投影上增加个股抬头（本地快照现价/涨跌、行情自选态、研究自选快捷加入、F10 较旧与来源诊断）、纯 SVG 本地日/周/月 K 线与分时图（只读 `/api/data/klines`、`/api/data/minutes`，不自动触网、未新增图表依赖、缺失不插值）、六分区跳转导航与 S-D-01~07 只读事实诊断面板（`diagnostic_only`，缺失保持 UNKNOWN）；新增 `#/watchlist` 自选与选股页，研究分组仅存本机 `localStorage`，选股只过滤本地个股投影；实时行情自选池仍由 `/api/watchlist` 独立管理；个股抬头新增所属板块/巨潮公告快捷跳转，决策台在 G3 非就绪时显示门控缺口提示并链接首页 G1–G5；自选筛选表增加本地提示列（F10 较旧、缺财务/估值、PE 高低分位）；市场雷达增加盘前/盘中/盘后时段预设（仅切换页签，不触发自动请求）；已用真实 Edge headless/CDP 验收首页、个股工作台、自选选股、决策台、市场雷达、移动端与浅色主题，并修复周/月 K 线图无障碍标签与自选页搜索框宽度。
- **F10 个股投影与原始行（schema v37–v39）**：新增 `stock_f10_raw_rows` 保存所有 F10 结果集原始行（按 `query_key` 区分请求参数变体）；新增治理/担保/北向/增发获配/指数变动（v37）、股东结构补充/个股总评（v38）、研报/监管措施/财报点评/公告新闻路演缓存/详情正文（v39）typed 表；`query_key` 由 gateway 实际 `request_body` 生成，缺失保持 `NULL`，未确认分区（digest 等）只写原始行。
- **个股 API、导出与面板**：新增 16 个只读 `/api/stocks/{code}/*` 路由、`/api/data/f10/detail`、对应 CSV 导出与我的数据页 F10 面板（治理、北向/增发、指数变动、股东补充/总评、研报/监管/点评/公告路演、正文、原始行与 digest）；`overview`/`data-status` 增加 `present`/`raw_only`/`missing` 状态与计数；`projection/rebuild` 幂等重投影新表。详见 [CONSOLE.md](CONSOLE.md)。
- **F10 资讯采集**：`f10.company_news`/`f10.cache_list`/`f10.digest`/`f10.detail` 通用 F10 任务路径落库并投影；正文抓取成功后同步写入 `stock_detail_bodies`；`news_articles` 表结构不变。F10 采集沿用任务超时/重试与网关并发上限，未新增 F10 专用间隔限流器或代理配置。2026-12-24 实网限流验证：`f10.digest` 其余 6 分区、`finance_review`/`gsyj` 列表、路演/digest 任务与 `cwfx` 任务均成功落库并可读；`f10.detail` 仅 `sjqd` 返回 `Title`/`Txt`，`cwfx`/`xw` 多个真实 `rec_id` 只返回上游占位 `{"0":0}`（保留原始行、不生成正文）。
- **决策台个股只读联动**：新增 `/api/decision/stocks/{code}` 与 `/diagnostics`（版本化 `S-D-01~S-D-07` 观察诊断，`diagnostic_only` 且不影响规则/门控/订单/纸面），QA/研判/对比/流式/简报支持外部模型 `include_stock`/`stock_codes` 与 `stock:<code>:<section>:<key>` 引用；本地问答新增 `stock` 固定意图。详见 [DECISION_CONSOLE.md](DECISION_CONSOLE.md)。
- **板块中心（schema v40）**：设计稿原定 schema v38，但 v38/v39 已被同批 F10 个股迁移占用，实际以 `MIGRATION_40` 附加式新增 `sector_catalog`/`sector_members`/`sector_snapshots`/`sector_flows`/`sector_watchlist`/`sector_aliases` 与 `sector.` 新鲜度预期，不改动 v37–v39 个股表；升级前写 `.pre-v39.bak`。新增独立 `#/sectors` 页面、纯 SVG 7 日图、资金流/成员/新闻面板、个股详情「所属板块」、市场雷达与设置页联动，以及 `/api/sectors/*` 只读查询、观察/别名 CRUD、显式刷新与 `sector.*` 采集任务；6 个 CSV 导出数据集。新增独立 `sector.*` 限流（默认 5 秒串行间隔、20% 抖动、1 次重试、30 分钟冷却、15 秒超时、90 秒操作预算、单次最多 20 个板块）与 F10 历史限流（≥300ms、每日 200 次）；默认只读本地，仅显式刷新/任务/个股所属板块查询访问上游。7 日窗口按 7 个不同交易日计算，缺失不补 0、不插值，序列按单源选择且不跨源拼接；金额与涨跌幅单位未确认时保持 `unknown` 并按原始值展示，仅 `money_flow.daily` 占比为百分点。决策台研判/问答/简报支持只读 `include_sectors` 与 `sector:<id>` 引用。限制：保留策略未清理板块表、`/api/catalog` 未登记板块路由、`tdx` 禁用、`cninfo` 未验证、F10 不支持日期回填。详见 [SECTOR_CENTER.md](SECTOR_CENTER.md)。

## v3.3.8

- 新增巨潮资讯（CNINFO）只读模块：独立 `#/cninfo` 页面与个股详情区块，覆盖公告/官方 PDF 按需缓存、互动易问答、公司资料与数据中心（公司概况/介绍、主要指标、历史分红、十大股东/流通股东、股本结构、股东户数、基金持仓、限售解禁、股权质押、再融资、诚信情况、所属板块）；新增 schema v34/v35、`/api/cninfo/*` 与 CSV 导出、每日同步任务、共享巨潮独立限流设置（默认 5 秒间隔/20% 抖动/1 次重试/30 分钟冷却）。详见 [CNINFO.md](CNINFO.md)。
- 项目更名：Python 分发包改为 `easy-tdxquant`，导入名改为 `etdx`，Rust crate 与命令行入口统一使用 `etdx` 前缀；仓库与文档站地址同步更新。
- 新增 `MacExClient.goods_kline_batch`（集成上游 PR #36）：按 `ThreadPoolExecutor` 分桶并发、每工作线程独立连接并按主机池轮转获取扩展市场 K 线，保留单线程复用当前客户端与输入顺序返回语义；补充单页接口文档、接口目录（125 项）与测试。
- 版本号与上游主分支同步锁定为 3.3.8。
- 修复统计指数计数缩放：涨跌家数等字段按 `round(值)` 取整，不再额外乘以 10。
- 修复统计资源重复证券行：完全相同的重复行去重保留，冲突重复行按证券与统计表隔离并输出 `diagnostic`，短线指标和每日股本结果附带 `diagnostics` 诊断，正常证券继续返回。
- 修复近期历史分时选择器编码：按 `YYYYMMDD` 的 32 位补码编码，并保留旧常量兼容。
- 修复 GBK 定宽文本字段在 NUL 字节处未截断导致残留内容混入的问题。
- 修复控制台无令牌模式的 CSRF 与 DNS rebinding 风险：拒绝跨站状态变更请求与跨站 WebSocket 握手，并要求回环 Host。
- 修复取消与 Slot 迟到状态转换竞态：取消登记后精确匹配终态退休 wire 的迟到 Transition/首次 wire 发布前取消不再升级为引擎 fatal，转由正常终态退休清理。
- 修复裸 ETF/LOF 与北交所代码在 native 单代码路径无法推断市场的问题，Rust 归一化规则与 Python 对齐（5xxxxx 沪市基金、4xxxxx 北交所、沪市债券段优先）。
- 同步上游 Rust API 逐接口文档与 Python/Rust 接口目录切换，补齐 v3.3.6 / v3.3.7 发布说明，并同步发布 CI 优化与赞助方信息。
- 打包修复：sdist 排除 `crates/etdx-console/web-src/node_modules/**` 与 `dist/**`，避免前端开发依赖被打入源码包。
- 桌面外壳：Windows 图形界面从 `tao`/`wry` 迁移到内嵌 Wails v3 Go 外壳，保持单文件 `etdx.exe`、内嵌 WebView2 运行时和原有冒烟测试接口。

## v3.6.0

- 采集语义：窗口元数据（incremental/backfill/refresh）、水位单调、暂停/继续、记录上限、覆盖对账。详见 [v3.6.0 发布说明](releases/v3.6.0.md)。
- 资讯：home/channel/company 作用域、分页检查点、正文双开关、停用态播种。
- 数据接出：只读 `data_query`、`GET /api/data/changes`、`WS /api/data/stream`（snapshot/task/lagged）、3 个 MCP 数据工具（数据库路径解析、启停、调用日志）。
- 修复采集不写 `change_log`：载荷、投影、检查点与变更记录同一事务。
- 端口目录：`GET /api/catalog` 从注册表生成，272 个网关方法 / 42 个 MCP 工具，`index_close` 改走 7709 指数日线后不再是 `partial`。
- 桌面运维：`ETDX_DATA_DIR` 便携模式、同库单实例复用、`/api/backup` `/api/backups` `/api/restore`（恢复前快照、运行中 409、审计）。
- schema v13：允许 `dataset_state.status='paused'`。
- 控制台 v2：导航 5 常用 + 7 高级；首页状态与动作、采集套餐、接出四通道与实时演示、我的数据搜索/导出/补齐、设置页（备份恢复二次确认、运行自检与一键修复）。
- 接出：限流、WS 一次性票据、7 天调用统计、统一导出、套餐覆盖率与三档速度。
- 板块：`GET /api/boards` 与成分股接口，概念/风格来自 `infoharbor_block.dat`，修复真实文件无代码头导致的整文件解码失败。
- 错误结构统一补 `hint`；日常页除搜索框外不再需要手填。

## v3.5.0

- schema v7–v12 一次到位：`dataset_state` 状态机与新鲜度预期（v7）、行情表保留策略与冗余索引清理（v8）、资讯分类字典与规则（v9）、`kline_bars` 双时态重建（v10）、载荷压缩编码（v11）、分类开关播种（v12）。详见 [v3.5.0 发布说明](releases/v3.5.0.md)。
- 载荷压缩：超过 512 字节的载荷以 zlib 存入 `payload_json`，`payload_enc` 区分明文/压缩，`payload_raw_bytes` 保留未压缩体积，避免界面体积读数静默缩小。
- 新增 `etdx-maintain` 离线维护工具：`report` / `verify` / `compress`，默认 dry-run，`--apply` 前自动快照；独立于控制台二进制，防止误启动。
- `kline_bars` 重建为双时态表：修订不再覆盖，`known_from`/`known_to` 记录版本区间；视图顶替原表名，读路径零改动。
- 网关：WebSocket 关闭帧、服务端心跳、无法解析代码的降级返回。
- 桌面端：复用 WebView2 运行时前逐项核验组件完整性；修复窗口内实时行情不可达。
- 前端测试（vitest + jsdom）进入 CI；Windows 交叉构建与双二进制打包脚本化。

## v3.4.9

- 落库成为原子单元：原始载荷、结构化投影与完成标记共用一个事务，分片中途失败整体回滚，不再出现"有半批 K 线、没有 checkpoint"的不可判定状态。未改代码路径的外部接口不受影响。详见 [v3.4.9 发布说明](releases/v3.4.9.md)。
- 写入批量化：同一分片的行改走 `prepare_cached` 单语句循环，20 000 行的事务开销从 223 ms 降到 28 ms（事务边界对照，非全市场吞吐）。
- 读写分离：`Store` 增加 2 个只读连接槽，43 处读方法不再与写事务排队；`/api/overview` 的 11 个 `COUNT(*)` 加 30 秒缓存并在响应里带 `counted_at`。
- 清理与索引：`prune_change_log_keep` 改按主键定位阈值；四个大表按 2000 行分块删除、块间释放写锁；v5 补 `idx_payloads_fetched`，修掉最左前缀失效导致的全表扫描。
- schema v6：`collection_runs.total_shards` 改为运行开启时的快照（此前按任务定义实时推导，编辑任务会改写历史运行的分母）；`status` 加触发器校验；删除 `admin_users`/`admin_sessions`，迁移前自动写 `<库名>.pre-vN.bak`。
- 采集链面板：采集视图新增一条满宽母线，分片 → 抓取 → 入库 → 可查四站，全线流动，用线宽、速度、亮度区分已过/当前/未到段；并发数画成线条数量。

## v3.4.8

- 控制台前端重写为 Vite + React 19 + TypeScript + Tailwind 4 工程链，`vite-plugin-singlefile` 内联成单 HTML 编进二进制；无 `dist` 时 `build.rs` 回退旧页面。详见 [v3.4.8 发布说明](releases/v3.4.8.md)。
- 新增操作端点：`PUT`/`DELETE /api/tasks/{id}`（运行中 409，删除级联运行历史）、新闻渠道增删启停、`POST /api/sql` + `GET /api/sql/schema` 只读 SQL 探索台（只读连接、500 行、5 秒中断）。
- 运行心跳：每批分片回写 `pages/rows/bytes`，界面画确定型进度条；`/api/runs` 附带 `total_shards`。
- 控制台去除登录：只接受回环绑定，`setup`/`login`/`logout`/`me` 与会话体系删除，审计行为者固定 `local`。

## v3.4.7

- 内嵌的 WebView2 运行时恢复 `mspdf.dll`、`PdfPreview\` 与 `WidevineCdm\`：PDF 预览与受 Widevine 保护的内容重新可用，不再静默降级。
- 冒烟新增能力探测：文件级 `WEBVIEW2_COMPONENTS`，页面内 `WEBVIEW2_CAPS`（`navigator.pdfViewerEnabled` 与 `requestMediaKeySystemAccess('com.widevine.alpha')`），流水线要求两者齐全。详见 [v3.4.7 发布说明](releases/v3.4.7.md)。
- 内嵌运行时解压目录后缀由 `-slim` 改为 `-full`，避免与 3.4.6 的旧目录混用。

## v3.4.6

- 内嵌的 WebView2 运行时改为裁剪版：去掉更新器冗余副本、DRM、PDF、推理组件与多余语言包，exe 从 547 MB 回落。
- 解压目录带 `-slim` 后缀，避免与 3.4.5 解压出的完整运行时混用。详见 [v3.4.6 发布说明](releases/v3.4.6.md)。

## v3.4.5

- `etdx.exe` 内嵌 WebView2 固定版本运行时，首次启动解压到 `%LOCALAPPDATA%\etdx\webview2\<版本>` 并设为浏览器目录，目标机器无需预装任何运行时。
- 新增 `etdx-app/build.rs`：按 `ETDX_WEBVIEW2_ZIP` 决定是否把运行时包编进二进制；未提供时回退系统运行时。
- 冒烟测试先隐藏机器上的 `EdgeWebView` 再启动，通过即证明不依赖系统组件。详见 [v3.4.5 发布说明](releases/v3.4.5.md)。

## v3.4.4

- 发布物改为裸 `etdx.exe`：说明、许可与构建信息全部编译进二进制，不再附带 `USAGE.txt`、`LICENSE`、`build-manifest.json`，也不再打 zip。
- 新增 `etdx usage`、`etdx license`、`etdx about` 三个子命令；`about` 的 `commit` 由发布流水线注入。详见 [v3.4.4 发布说明](releases/v3.4.4.md)。

## v3.4.3

- 发布链收成一条：`Publish` 同时构建 wheel、sdist 与 Windows 单文件 EXE，并由同一处创建 GitHub Release，不再产生草稿或重复资产。
- `crates-io` 与 `pypi` 默认关闭，需仓库变量 `ETDX_PUBLISH_REGISTRIES=true` 才执行；自用分支只向本仓库 Release 发布制品。
- `Windows Unified EXE` 不再响应版本标签，避免与主流水线重复构建。详见 [v3.4.3 发布说明](releases/v3.4.3.md)。

## v3.4.2

- Windows 版收成单个 `etdx.exe`：控制台在同一进程的后台运行时中启动，不再需要并列的 `etdx-console.exe`。
- 新增 `etdx-app` crate 承载统一入口，解开 `etdx-tools` bin 与 `etdx-console` 之间的依赖环；`etdx-tools` 只保留库。
- 构建入口改为 `cargo build -p etdx-app --bin etdx`。安装方式和已知限制见 [v3.4.2 发布说明](releases/v3.4.2.md)。

## v3.4.1

- Windows 单文件版的窗口改为内嵌 WebView2，直接显示本机控制台，替代原来的原生工具窗口。
- 控制台随包分发为同目录的 `etdx-console.exe`，由 `etdx.exe` 管理其生命周期；exe 拉起时数据库默认落在 `%APPDATA%\etdx\console.db`。
- 新增 `ETDX_GUI_SMOKE=1` 无头冒烟，供流水线验证控制台与 WebView2 启动。
- 安装方式和已知限制见 [v3.4.1 发布说明](releases/v3.4.1.md)。

## v3.4.0

- 新增本机管理控制台 `etdx-console`：采集编排（分片、超时、重试、并发、协作式取消）、定时调度、数据浏览与 CSV 导出、MCP 工具管理、保留清理与审计日志，单进程 SQLite 存储。
- 采集结果按数据集写入类型化结构表（快照、K 线、分时、逐笔、F10、财务快照、股本变迁、专业财报），缺失数值写 NULL 而非 0。
- 新增专业财报 `gpcw` 归档下载与解析，不可解析的归档自动回退到最近可用归档并记录失败原因。
- 版本由 `3.4.0-beta.2` 升为 `3.4.0`。安装方式和已知限制见 [v3.4.0 发布说明](releases/v3.4.0.md)。

## v3.4.0-beta.2

- 新增原生 Rust CLI、HTTP/WebSocket 网关和 MCP 服务，可从仓库源码构建，运行时不依赖 Python。
- 网关支持原始行情推送轮询、带订阅上下文的多证券推送解析，以及 F10 集合查询缓存；扩展行情 CLI 支持域名参数。
- 安装方式和已知限制见 [v3.4.0-beta.2 发布说明](releases/v3.4.0-beta.2.md)。

## v3.4.0-beta.1

- 新增纯 Rust SDK；Python 包复用同一 Rust 核心，保留原有调用方式。
- 从同一版本发布 Cargo 与 Python 预发布包。试用方式和已知限制见 [v3.4.0-beta.1 发布说明](releases/v3.4.0-beta.1.md)。

## v3.3.7 - 2026-11-28

- 修复近期分时日期偏差，以及公司资料目录和证券简称末尾乱码。感谢 jerasky 贡献 PR #34 和 #35。
- 详见 [v3.3.7 发布说明](releases/v3.3.7.md)。

## v3.3.6 - 2026-11-27

- 修复全市场统计的涨跌、平盘、总数和涨跌停家数被放大十倍的问题。感谢 jerasky 在 PR #33 中贡献修复。
- 详见 [v3.3.6 发布说明](releases/v3.3.6.md)。

## v3.3.5 - 2026-11-06

- 修复 EX 连接初始化，完整读取响应后再执行业务查询；默认使用市场列表探活。
- 修复 MAC-EX 两个高层探活入口的连接模式和登录命令，补充回归测试并同步文档。
- 详见 [v3.3.5 发布说明](releases/v3.3.5.md)。感谢 anjia0532 在 PR #32 中贡献修复。

## v3.3.3 - 2026-11-06

- 修复实时行情推送路由，订阅默认每 7 秒携带最新服务端行情游标在原连接上续期。
- 订阅自动按每组最多 100 只拆分并独占连接，统一读取推送队列，支持 10 连接、1,000 只股票。
- 订阅结束和异常时释放连接，增加游标、连接分组与清理验证。详见 [v3.3.3 发布说明](releases/v3.3.3.md)。

## v3.3.2 - 2026-10-30

- 修复批量快照 `0x054c` 混入无数据代码时的失败定位及尾部静默丢失；财务 `0x0010` 拒绝 NUL 占位、垃圾代码、非法市场及请求外 / 过量重复记录。
- 两个业务 API 新增 `on_missing="raise"` / `"skip"`，以最多 32 次追加二分请求定位缺失代码，提供 `MissingCodesError` / `MissingCodesWarning`，保留网络和单只损坏异常。详见 [批量缺失处理](BATCH_MISSING.md)。
- 收录 PR #31 的全市场资讯：首页要闻 `market_news()`、频道新闻 `channel_news()` 和静态频道列表 `news_channels()`；新增独立文档与目录入口，目录 124 项，MCP 35 个工具。
- 升级与兼容性说明见 [v3.3.2 发布说明](releases/v3.3.2.md)。感谢 anjia0532 在 PR #31 中贡献市场资讯能力。

## v3.3.1 - 2026-10-30

- 扩展 7615 F10 分区、指数成份股 / 跟踪产品、新股日历、板块分红、指数估值及港美股 / 外盘资料；新增行情订阅和市场 38 宏观指标封装。
- 资金流历史接入 7615，支持 3 / 5 / 10 / 20 / 60 日窗口；MCP F10 响应补充中文字段标签及未映射字段。
- 修复可转债成交价格、K 线数量、裸代码市场识别及完整分页的顺序 / 原文语义。已有手动单位补偿的调用方应移除重复补偿。
- 打断客户端引用环，回收早退探活连接，修正 F10 分区参数与订阅轮询错误处理；子服务调用需保留客户端引用。
- 新增 EX / MAC / MAC-EX 的 53 份完整文档，接口目录增至 121 项，说明 MAC 0x122F 的服务器秒字段与聚合记录语义。
- 详细说明及迁移注意事项见 [v3.3.1 发布说明](releases/v3.3.1.md)。感谢 PR #25 / #26 / #27 / #30 的 anjia0532 和 PR #29 的 ThomasAnderson01。

## v3.3.0 - 2026-10-21

- 新增扩展行情（7727）、MAC（7615）、离线行情文件读写、专业财报和命令行工具。
- 补齐 7709 公司信息目录、正文及板块元信息，新增 K 线 `bar_time` 时间语义和市场统计辅助方法。
- 修复 MAC 请求帧、港股离线成交额、行情文件残尾、代码市场识别、主机默认端口及 IPv6 解析。
- 资金流空数据支持有界主站切换，补齐接口文档及迁移指南。
- 详细说明见 [v3.3.0 发布说明](releases/v3.3.0.md)。感谢 PR #20 贡献者 anjia0532。

## v3.2.3 - 2026-10-05

- 新增 `client.delisted_bars.get()`，查询退市股票的不复权日线，支持自动分页。
- `code` 支持单个字符串、列表或元组；批量返回以标准代码为键的字典，每只股票独立翻页，`batch_size` 控制并发。
- 修复 `max_pages` 参数校验：仅接受正整数或 `None`，无效值在发送请求前报错。
- 修复批量代码校验接受全角等非半角数字的问题，所有代码校验通过后才开始查询。
- 补充退市日线接口参数、返回样本和批量示例，改善参数表在桌面和手机上的显示。

## v3.2.2 - 2026-09-13

- `client.helpers.board_quotes()` 默认查询概念板块，新增 `category` 参数，支持概念、风格、地区、880 行业、一级/二级/三级行业和全部板块。
- 补充板块分类字段、行业编码和各分类输入输出文档。

## v3.2.0 - 2026-09-12

- F10 请求默认优先使用 IPv4，IPv4 连接失败后继续尝试 IPv6；可通过 `prefer_ipv4=False` 恢复系统顺序。连接策略只作用于 F10，不修改全局 DNS，也不串行化并发请求；地址依次尝试，仍使用配置的连接超时。

## v3.1.9 - 2026-09-12

- 修复客户端精度元数据加载时对无前缀 `92xxxx` 代码的市场识别：正确归类为北交所；`900xxx` 仍归类为上海 B 股。

## v3.1.8 - 2026-09-12

- 新增可选的历史成交批量数据入口 `history_batch()` / `all_history_batch()`，支持单代码和代码列表，原有接口签名和返回类型保持不变；成交接口的代码列表能力本身在 `v3.1.7` 已支持。
- 新增 `TradeBatch`，支持按列读取、按索引筛选、按需转换 `TradeTick` / `TradePage`，并支持显式 JSON 导出。
- 池化、单连接和 pin transport 直接复用原始字段块；只实现旧接口的自定义 transport 保持兼容。批量路径不修改 Rust 协议及 ABI。

- 分时 Python 接口及 `etdx_minute`、`etdx_trades` MCP 工具新增代码列表，并通过 `batch_size` 控制并发；`etdx_trades` 对应的 Python 成交接口列表能力不属于本版本新增。
- `TradeBatch` 复用现有 Rust native DTO，本版本未修改 Rust 协议或 ABI。

## v3.2.1 - 2026-09-13

- 新增 `client.helpers.board_quotes()` 和 `client.helpers.board_member_quotes()`：组合 `0x06b9` 板块资料、`0x044d` 当前证券名单和 `0x054c` 批量行情；按 80 个分批，不负责排序，并支持按服务端日期的每日资料缓存与 `refresh=True` 强制刷新。
- 分类行情目录明确区分 `client.quotes.list_by_category()` 底层原始分页接口与 `client.helpers.realtime_rank()` 榜单封装。

## v3.1.7 - 2026-09-07

- 按深交所创业板完整 `30` 号段识别深市创业板股票。
- 修复 `sz302132` 等 `302xxx` 创业板股票被错误归类为 `unknown` 的问题。
- 同步 20% 涨跌幅规则、代码表文档和回归测试。

## v3.1.6 - 2026-09-06

- 按 `0x044d` 代码表的 `decimal` 动态解析股票、ETF 和可转债行情价格。
- 修复可转债快照、旧版行情、分类行情、刷新行情和分时价格放大 100 倍问题。
- 客户端缓存证券精度元数据，推送行情复用同一精度注册表。
- 保持 K 线协议解析不变，并补充动态精度说明。
- 修复 `include_raw` 开关：默认关闭时 `raw_payload` / `record_hex` 为空，显式开启才返回原始内容。

## v3.1.5 - 2026-09-06

- 删除 `LimitBoardLadderRow.ladder_days` 冗余字段，统一使用 `board_level` 表示股票实际板位。
- `consecutive_limit_days` 和原生 `lbts` 访问方式继续对应 `board_level`，避免同一含义出现两个公开字段。
- 完善实时涨停梯队与 F10 涨跌停列表文档，明确数据来源、字段口径、封单方向和接口区别。

## v3.1.4 - 2026-09-05

- 修正涨跌停列表解析：使用 `lbts` 作为单只股票板位，补充 `highest_board_level`、`status`、`reason` 字段。
- 新增 `client.f10.limit_up_down_list()` 与 MCP 工具 `etdx_limit_up_down_list`，旧连板天梯名称继续兼容。
- 补充市场概况、梯队数量与晋级率统计，日期范围按交易日返回对应统计。

## v3.1.3 - 2026-09-05

- `client.bars.get()` 支持传入代码列表，按连接池并发返回以规范化完整代码为键的结果字典；`batch_size` 可限制并发数。
- 新增 `client.f10.limit_board_ladder()` 和 `etdx_limit_board_ladder`，通过 `CWServ.cfg_fx_lbtt` 查询指定日期 / 日期范围的逐股连板明细，并可选返回市场概况。
- 补充连板天梯 F10 模型、字段映射、接口目录和包内文档镜像。

## v3.1.2 - 2026-09-05

- 集合竞价当日和历史查询统一使用专用主站池；普通行情、K 线和成交接口继续使用默认候选主站。
- 创建标准 `TdxClient` 时可对普通和专用候选主站测速，合并重复地址后分别缓存排序结果；首次业务请求不再重复测速。
- 测速只使用临时 TCP 探测连接；普通池、集合竞价池和资金流向池按首次使用建立业务连接并完成握手，后续请求复用连接。
- 补充 `realtime_rank()` 全部服务端排序字段、编号和排序方向说明。

## 修复内容

- 避免集合竞价历史请求因落到普通行情主站而返回空数据。
- MCP 客户端注册表适配构造阶段测速，避免构造客户端时持有注册表锁阻塞其他客户端。
- 集合竞价和资金流向专用池复用同一份排名，关闭客户端时统一释放已创建的连接池。

## v3.1.1 - 2026-09-02

- 资金流向 `0x0ffc` 使用独立主站池，避免与普通行情主站列表混用。
- 协议回归改用仓库内当前 7709 golden fixture，不再下载或对比旧版本 wheel。
- `client.bars.get()` 默认按代码自动识别股票或指数，修复指数 K 线布局解析并补充指数上涨 / 下跌家数。

## v3.1.0 - 2026-09-01

- 新增 `client.money_flow.daily(code)`，接入 7709 `0x0ffc` 日资金流向服务。
- `client.money_flow.daily()` 支持传入代码列表，并按连接池并发返回 `MoneyFlowBatch`。
- 返回主力净额、主买净额及两种口径各自的超大单、大单、中单、小单净额。
- MCP 新增 `etdx_money_flow`，参数和批量规则与 Python API 保持一致。
- 新增资金流向独立详情页、接口目录条目、命令映射、字段说明和真实返回样本。

## v3.0.9 - 2026-08-30

- 成交明细、历史成交明细和 09:25 正式撮合入口现在支持传入代码列表。
- 列表查询返回以规范化完整代码为键的结果字典；底层仍按单股票请求，并按连接池 Slot 并发调度，超出并发数的代码自动排队。
- 同步 API 参考、方法手册、接口目录、包内文档镜像和批量回归测试。

## v3.0.8 - 2026-08-28

- `client.helpers.daily_price_limits()` 现在必须传入 `trade_date`，按指定 T 日计算涨跌停价。
- 参考价改为取 T 日之前最近一根不复权日线；停牌导致没有 T-1 日线时，继续使用最近实际成交日线，找不到则明确返回 `missing_pre_close`，不再使用实时快照兜底。
- 应用 T 日 `0x000f` 权息事件，并输出 `pre_close_trade_date` 和 `pre_close_source`。
- 更新 2026 年 7 月 6 日起主板 ST/*ST 涨跌幅为 10% 的规则。
- MCP 新增 `etdx_daily_price_limits`，`trade_date` 为必填参数；同步 MCP 文档和工具契约。

## v3.0.7 - 2026-08-28

- 修复 Python 3.10 下 `/methods` 枚举 `WorkdayService` slots 描述符时抛出 `TypeError` 的问题。
- 同步 README 版本化接口横幅和赞助图位置测试，恢复 Python 3.10-3.14 主分支 CI。

## v3.0.6 - 2026-08-28

- 新增可选的 FastAPI 跨语言网关 `etdx-http`，通过 HTTP JSON 和 WebSocket RPC 调用公开 API。
- WebSocket 支持桥接原生 `0x0547` 行情增量订阅；普通 RPC 仍然是一问一答，推送频率由 7709 主站决定。
- 默认 `pip install easy-tdxquant` 不增加 FastAPI/Uvicorn 依赖，也不会启动额外服务；网关依赖通过 `easy-tdxquant[http]` 单独安装。
- 新增网关文档、订阅测试、发行包 smoke 检查，并同步包内文档镜像。

## v3.0.5 - 2026-08-27

- `client.corporate.capital_changes()` 和 `adjustment_factors()` 支持代码列表，默认每批 75 只，可通过 `batch_size=1..200` 调整；主站短响应会自动补拉，批次按连接池并发执行。
- `capital_changes()` 覆盖标签 `1..15` 的广义权息、股本变迁、增发、回购、缩股和权证资料；新增 `CapitalChangeBatch` 和 `AdjustmentFactorBatch`。
- 新增 `client.corporate.adjustment_factors()`，仅使用 `0x000f` 标签 `1` 在本地计算事件级前、后复权仿射系数。
- MCP 新增 `etdx_capital_changes` 和 `etdx_adjustment_factors`，与 Python API 的批量参数保持同步；MCP 工具总数为 20 个。
- 修正配股字段映射、标签解析、TCP 拆包和复权事件复合逻辑，并补充多市场和批量回归测试。

## v3.0.4 - 2026-08-22

- 修复 `client.trades.all_today()` 和 `client.trades.all_history()` 的分页展开顺序：主站从 `start=0` 返回最新页时，最终结果现在按时间正序返回。
- 保留服务端原始 `absolute_index`，分页合并不会重新编号，便于定位原始成交记录。
- 增加分页顺序回归测试，覆盖当日和历史成交的多页合并边界。
- 修复 v2.0.5 基线导出器遇到 v3 新增模块、方法、数据类或异常时中断的问题；缺失项现在会显式记录并继续生成对照夹具。
- 同步成交明细方法手册、接口总览和包内文档镜像。

## v3.0.3 - 2026-08-20

- 补充最新 A 股股票、ST 和停牌列表封装。
- 新增每日股本、每日涨跌停价、实时榜单、连板天梯和题材强度排行。
- 新增买卖力道、成交对比的命名入口。
- 短线指标补齐开盘价、昨收、开盘量比、普通流通股本、封单等字段；开盘量比按最近 5 个完整交易日计算。
- 更新 README、接口目录、字段手册和 Helpers 文档，并同步 wheel 内置文档。

## v3.0.2 - 2026-08-17

- 成交明细新增 `actual_trades`，在保留原始 `ticks` 的同时排除非成交的 `status=8` 集合竞价快照；09:25、15:00 和普通盘中成交继续作为真实成交保留。
- 新增 `is_actual_trade`、`is_after_hours_fixed_price` 和 `after_hours_trades`，明确识别 15:05-15:30、`status=5` 的盘后固定价格真实成交。
- 成交明细不再把 `status=8` 的原始数量字段解释为竞价匹配量；完整秒级竞价过程、虚拟匹配量和未匹配量统一以 `client.auctions.series()` 为准。
- 修复显式 `connect()` 握手期间并发 `close()` 时仍切换备用服务器的问题，关闭中断现在会立即停止连接流程，避免无谓的 `CloseTimeout`。
- 21 个 7709 原生接口和 16 个 Helpers 页面新增默认折叠、可复制的真实 JSON 返回样本；F10 原生 Entry 页面不新增样本。

## v3.0.1 - 2026-08-17

- `client.auctions.series(code, date=None)` 现在通过 `0x056a` 同时支持当日和历史集合竞价过程快照，并按主站响应顺序保留全部时间点。
- 删除 `client.trades.auction_today()` 和 `auction_history()`；成交明细仍保留原始混合记录及其分类属性，正式 09:25 撮合入口保持不变。
- `client.helpers.auction_data()` 的历史竞价过程改由 `0x056a` 获取；`0x0fc6` 只负责历史 09:25 正式撮合和前收盘参考价。

## v3.0.0 - 2026-08-16

- Native Engine 改为单 Supervisor、自适应 Tokio runtime；worker 默认按 Slot 数和系统逻辑处理器自动计算并允许手动覆盖，单 worker 使用 current-thread 快速路径，两个以上 worker 使用 multi-thread。
- 默认使用保守的单节点连接；新增 canary 握手、受控分批建连、每服务器连接上限和排名后备服务器补位。
- 新增 Engine 全局 raw/decoded 内存预算和峰值 diagnostics；默认 push 字节上限提高到64 MiB，并增加连接池压力与资源归零合同。
- 保持 `TdxClient`、模块化业务 API、公开 dataclass、异常、Helpers、F10、MCP 和 CLI，完整 7709 构包、解析和网络运行核心迁入 Rust。
- 新增无 Tokio/Python 依赖的协议 crate、Supervisor/Slot runtime crate 和私有 PyO3 ABI3 扩展 crate。
- 21 个命令全部使用强类型 Rust request/response；公开 `etdx.protocol` 继续存在，但只委托无状态 native 入口。
- `SocketTransport` 与 `PooledSocketTransport` 统一使用每 Engine 一个 Rust runtime，并实现有界 FIFO admission、absolute deadline、一次安全重试、pin-local FIFO、低优先级心跳和有界 push。
- 保留 diagnostics 和 `ActorSnapshot` 公开字段名；`actor_alive` 现在映射 Rust Slot task，不再存在 Python Actor 运行核心。
- 增加显式 Python/native ABI 校验，移除纯 Python 7709 fallback；安装版本来自 Cargo/distribution metadata。
- 构建产物改为五个 `cp310-abi3` wheel 和一个 sdist，支持 CPython 3.10-3.14 的首发平台矩阵。
- 新增版本绑定的十轮统一测试、黄金 fixture、故障注入、压力、性能、真实主站和安装证据资产。
- 正式版在五个平台完成 wheel 安装验证后，以同一批文件发布到 PyPI 和 GitHub Release。

## v2.0.5 - 2026-08-14

- `client.helpers.factors(code, anchor_date=...)` 支持把指定日期或此前最近交易日的前复权因子归一为 `1`；不传锚点时保持原有结果。
- `FactorResponse` 新增 `anchor_date`，明确返回因子采用的前复权基准日期；后复权因子不受锚点影响。
- `client.helpers.local_adjusted_kline()` 同步支持前复权锚点，并在返回的 `KlineSeries` 中记录锚点日期。
- 本地复权 K 线明确只支持日 K，避免周线、月线按日因子精确日期匹配时静默产生不正确结果；其他周期继续使用 `client.bars` 服务端复权。
- 本地日 K 复权复用同一次不复权日 K 查询，不再重复请求完整日 K 历史。
- 补充锚点计算、返回字段、示例和周期限制文档。

## v2.0.4 - 2026-08-14

- `client.helpers.auction_data()` 现在按是否传入日期使用明确的数据源：当日使用 `0x056a + 0x0fc5 + 0x054c`，历史只使用 `0x0fc6` 自动分页。
- `AuctionData` 新增 `auction_records`，用于返回历史成交明细中的 `status=8` 集合竞价记录；`series` 继续用于当日 `0x056a` 秒级竞价过程。
- 历史查询从同一份 `0x0fc6` 数据中取得竞价记录、09:25 正式撮合和昨收价格基数，不再使用当前行情补历史数据。
- 开盘价、开盘成交量和开盘成交额只取自 09:25 正式撮合；`0x054c` 当日快照只用于补昨收和计算开盘涨幅。
- 补充聚合接口的参数、返回字段、返回示例和底层数据来源说明。

## v2.0.3 - 2026-08-14

- 修复 `v2.0.2` 版本测试仍断言 `2.0.1`、wheel 冒烟脚本仍断言 17 个 MCP 工具导致 CI 失败的问题。
- `client.helpers.auction_data(include_snapshot=False)` 不再在当前交易日额外请求 09:25 正式撮合。
- `TradePage.has_more` 与空页终止的分页规则保持一致，短页不再被误判为已经结束。
- 更新 README 接口目录横幅和当前版本导航，并修正 Helpers 目录说明数量。

## v2.0.2 - 2026-08-14

- 新增 `client.trades.auction_today()` / `auction_history()`，分别查询当日和历史成交明细中的集合竞价记录。
- 新增 `client.trades.opening_match_today()` / `opening_match_history()`，分别查询当日和历史 09:25 正式撮合。
- 删除原先合并查询的 `client.trades.auction_snapshots()` 和 `client.helpers.auction_0925()` 入口；`client.auctions.series()` 继续用于 `0x056a` 集合竞价过程快照。
- 为拆分后的接口补充独立文档和示例，并整理服务器文件相关文档。

## v2.0.1 - 2026-08-14

- `0x0fc5` 当日成交明细和 `0x0fc6` 历史成交明细现在区分普通成交、`status=8` 集合竞价快照和 09:25 正式撮合，并提供对应筛选属性。
- 09:25 正式撮合拆分为 `client.trades.opening_match_today()` 和 `opening_match_history()`，分别固定使用 `0x0fc5` 与 `0x0fc6`；集合竞价记录拆分为 `auction_today()` 与 `auction_history()`。
- 当日分时、当日成交明细和当日集合竞价明细继续使用 `today()` / `all_today()` / `series()` 公开入口；文档明确“当日”指主站当前保存的交易日。
- 代码表、K 线和成交明细按真实服务端单页上限校验，并按实际返回条数推进分页，直到空页确认结束，避免服务端短页造成漏数。

## v2.0.0 - 2026-08-13

- 移除 `TdxClient` 上全部旧版扁平 `get_*` 兼容入口，统一使用 `codes`、`quotes`、`bars`、`minutes`、`trades`、`auctions`、`corporate`、`resources`、`f10` 和 `helpers` 模块。
- 保留全部 7709 原生协议接口，包括 `0x053e` 的 `client.quotes.legacy()` 和 `0x06b9` 的 `client.resources.read()`。
- 将五档补齐、09:25 快照、除权除息、股本、换手率和本地复权等组合能力归入 `client.helpers`。
- 新增成交明细自动分页和全市场证券分类的模块化入口。
- 更新 MCP、smoke、文档和示例，使仓库内部统一使用 2.0 API。

## v1.3.1 - 2026-08-13

- 修复六位北交所 `92xxxx` 代码被通用上海 `9xxxxx` 规则误判为沪市的问题；上海 B 股 `900xxx` 仍保持沪市识别。
- MCP 自定义行情主站现在会在客户端注册前校验 `host:port`，拒绝缺少端口或端口越界的配置。
- MCP 客户端构造失败时会回滚 pending key 并唤醒同配置等待者，避免后续请求永久等待。

## v1.3.0 - 2026-08-04

- 补全短线指标 21 个字段的中文名称、业务含义、单位和来源/计算口径，并明确自由流通 `Z` 口径、百分比/倍数读法及封单字段的适用条件。
- MCP 服务迁移到 MCP Python SDK 2，修复新版 SDK 安装后无法导入旧 `FastMCP` 的问题。
- MCP 新增五档盘口、分时、成交明细、当日集合竞价、竞价汇总、短线指标、财务报表和公司资讯工具，并发布 8 个内置文档资源。
- MCP 服务现在复用有界的 `TdxClient` 实例，在服务退出时统一关闭；工具参数增加批量数、分页数和超时边界。
- CI 显式安装 MCP optional dependency，并通过 SDK 2 客户端验证工具发现、调用、资源读取和客户端生命周期。
- `0x0547` 增量刷新单次最多接受 100 个代码，避免主站静默截断第 101 个及之后的结果；实时完整五档统一通过 `0x0547` 首次刷新和推送获取。
- MCP 行情客户端按 `host + timeout` 独立初始化，每组使用 4 个连接槽位并支持空闲 LRU 淘汰；同服务器多线程调用不会直接共用同一个 socket，F10 不占用行情客户端槽位，服务退出会等待在途行情调用完成。

## v1.2.0 - 2026-07-19

- 新增 `client.helpers.shortline_indicators()` 和兼容入口 `client.helpers.get_shortline_indicators()`，返回固定 21 个统计资源及短线计算字段。
- 新增 `ShortlineIndicatorTable`、`ShortlineIndicator`、`ShortlineIndicatorsNotReadyError` 和 `TdxStatsDateError`。
- 目标交易日来自 TDX 握手，上一交易日来自上证指数实际日 K；`tdxstat.cfg` 与 `tdxstat2.cfg` 必须日期一致且主导日期覆盖率均不低于 95%。
- 统计资源仅接受目标交易日或上一实际交易日；过期、CFG 日期冲突、低覆盖率及交易日 09:25 前未就绪等情况明确失败，不跨日猜算。
- 已验证统计资源在客户端内存缓存；`refresh_stats=True` 可强制刷新，`client.clear_cache()` 同步清理统计缓存，不新增数据库或磁盘缓存。
- README、Pages 接口目录、API 参考、方法手册、字段手册和短线指标专页同步补充调用及字段口径。

## v1.1.0 - 2026-07-19

- 7709 transport 改为每连接槽位一个单线程非阻塞 `ConnectionActor`。
- 请求使用全池 FIFO admission、exact-once lease 和真正独占的 `pin()` proxy。
- `timeout` 现在覆盖数字 IP/已缓存 endpoint 的排队、连接、握手、发送、响应和一次 retry。
- push queue 改为有界 buffer；溢出会丢弃最旧帧并通过 `PushOverflowError` 明确报告 gap。
- 新增 `max_pending_requests`、`push_queue_size`、`push_queue_bytes`，以及 `PoolBusyError`、`PushOverflowError`、`TransportCloseTimeoutError`。
- `TdxClient`、`TdxClient.from_hosts()`、`PooledSocketTransport` 和 `etdx-smoke` 的 `pool_size` 默认值统一为 `1`；该参数现在必须是正整数，非法值直接抛出 `ValueError`，不再静默截断或改写。
- 自定义 hostname 的首次 DNS 仍使用标准库阻塞解析，但在 Actor 外执行，不占 slot；该解析无法提供严格取消保证。
- Actor fatal 或 close deadline 到期现在 fail-closed，不会悄悄创建替代线程。
