# 板块中心

板块中心是本地控制台 `#/sectors` 页面对应的只读板块资料库：把板块目录/成分、交易日快照、板块与成分资金流、
观察列表、别名归档到本地 SQLite，提供本地查询、CSV 导出和显式刷新/采集任务。
它不构成投资建议，不自动交易，也不保存任何交易指令。

入口与相关文档：

- 页面路由：`#/sectors`（左侧导航「板块中心」）
- 个股所属板块：我的数据页 `#/data` 个股详情内的「所属板块」面板
- 市场雷达：`#/market?tab=sectors` 与 `#/market?tab=indices` 提供「在板块中心查看」互链
- 控制台总体说明、通用任务/限流/导出约定见 [`CONSOLE.md`](CONSOLE.md)
- 公开行情来源字段与限制见 [`MARKET_RADAR.md`](MARKET_RADAR.md)
- 决策台只读上下文与引用规则见 [`DECISION_CONSOLE.md`](DECISION_CONSOLE.md)

## 1. Schema 实际版本与表结构

> **版本说明**：设计稿曾把板块中心规划为 schema v38，但实际实现时 v38 已由同批 F10 个股
> 股东结构补充/个股总评表占用（v39 为 F10 资讯研报/监管/点评/公告路演缓存与正文）。
> 板块中心最终落在 **schema v40**（`MIGRATION_40`，`SCHEMA_VERSION = 40`），六张表只追加、
> 不修改 v37–v39 的任何个股表；从 v39 升级到 v40 前自动写 `<库名>.pre-v39.bak`（已有则复用）。

六张表与索引：

| 表 | 主键 | 关键列 / 说明 |
| --- | --- | --- |
| `sector_catalog` | `sector_id` | `source` 为命名空间（`tdx`/`em`/`kph`），`sector_code`、`sector_name`、`category`（默认 `other`）、`level`、`parent_id`、`member_count`、`raw_json`、`fetched_at`、`run_id`；`(source, sector_code)` 唯一；按 category/name 建索引 |
| `sector_members` | `(sector_id, stock_code)` | `stock_name`、`exchange`、`weight`、`in_date`、`source`、`raw_json`、`fetched_at`、`run_id`；索引 `(stock_code, sector_id)` 与 `(sector_id, fetched_at)` |
| `sector_snapshots` | `(sector_id, trade_date, source)` | `index_value`、`change_pct`、`change_pct_unit`（默认 `unknown`）、`turnover_amount`、`amount_unit`（默认 `unknown`）、`turnover_rate`、`amplitude`、`up_count`、`down_count`、`member_count`、`lead_stock_code`、`lead_stock_name`、`lead_stock_change_pct`、`raw_json`、`fetched_at`、`run_id`；索引 `(trade_date DESC, sector_id)` |
| `sector_flows` | `(sector_id, trade_date, source, stock_code)` | `stock_code` 默认空字符串：空=板块汇总，非空=成员明细；`main_net`、`main_net_ratio`、`super_large_net`、`large_net`、`medium_net`、`small_net`、`main_buy_net`、`amount_unit`（默认 `unknown`）、`ratio_unit`（默认 `unknown`）、`extra_json`、`raw_json`、`fetched_at`、`run_id`；索引 `(sector_id, trade_date)` 与 `(stock_code, trade_date)` |
| `sector_watchlist` | `sector_id` | `note`、`created_at`、`updated_at` |
| `sector_aliases` | `(alias_key, sector_id)` | `alias`、`note`、`created_at`、`updated_at`；别名大小写折叠后的 `alias_key` 与 `sector_id` 组合唯一；索引 `sector_id` |

迁移同时向 `dataset_expectations` 追加 `sector.` 数据集的新鲜度预期（max lag 24 小时、stale lag 72 小时）。
`sector_members` 主键不含 `source`：同一 `(sector_id, stock_code)` 只保留一条来源的最新成员行。
`sector_catalog.source` 表示命名空间/来源适配器；`sector_snapshots`/`sector_flows`/`sector_members.source`
表示上游来源（如 `f10`、`em`、`kph`、`money_flow.daily`），两者含义不同。

`sector_id` 统一为 `{namespace}:{code}`，命名空间只允许 `tdx`、`em`、`kph`；`cninfo` 的板块结构未验证，
`cninfo:<...>` 会被解析拒绝。股票代码经归一化为 6 位数字，按号段推断 `sh`/`sz`/`bj` 交易所。

## 2. 只读边界与数据源

### 2.1 只读边界

板块中心的 `GET` 接口只读本地 SQLite，不访问上游。只有以下显式动作会访问公网/网关：

- `POST /api/sectors/refresh`、`POST /api/sectors/{sector_id}/refresh`（以及别名 `/sync`）
- `GET /api/sectors/{sector_id}/members?refresh=true`
- `GET /api/sectors/stock/{code}?refresh=true`
- 板块采集任务（`sector.*` dataset）的显式运行/调度执行

前端不自动轮询、不自动刷新关联接口；刷新按钮同一时间只允许一个请求在途，失败不自动重试，需人工再次触发。

### 2.2 数据源适配矩阵

| 来源 / 命名空间 | 用途 | 请求形态 | 可落库内容 | 限制 |
| --- | --- | --- | --- | --- |
| `f10`（`tdx:` 命名空间） | 板块目录/快照/资金流 | F10 `market_report`：`board_trading`（arg `004`，page_size 200）与 `board_flow`（默认 arg `001_1`，page_size 200） | 快照、板块与成员资金流；`board_flow` 汇总行可补最小目录 | 仅 F10 结果集已确认列；`tdx` catalog/members 不支持；F10 回填/指定日期被拒 |
| `em`（`em:` 命名空间） | 目录、成员、快照、资金流（可含逐股查询）、个股所属板块 | `market.em_sectors`、`market.em_sector_stocks`、`market.em_stock_belongs`；控制台直连市场客户端可用时快照走 `em_sector_kline`、资金流走 `em_sector_flow` | 目录/成员/快照/资金流 | 排行响应没有可信交易日时不写快照；只有在直连市场客户端存在时才能刷新 EM 资金流 |
| `kph`（`kph:` 命名空间） | 目录、成员、快照、资金流 | `market.kph_sector_ranking`（`limit=200`）、`market.kph_sector_stocks` | 目录；带可信交易日时写快照与资金流 | 快照/资金流只在排行响应提供可信交易日时落库；目标板块不在 Top-N 时刷新返回 422 |
| `money_flow.daily` | 成员级资金流批量补充 | 网关 `money_flow.daily {codes, include_raw:false, batch_size:75}` | 成员资金流 | 仅通过 `sector.member_flow` 任务；刷新端点拒绝该 kind；单批最多 20 个代码、最多 200 个代码-板块对 |
| `tdx` | 命名空间/股票行情通道 | 板块刷新中 TDX 来源被标记为不可用 | — | 状态接口返回 `tdx: disabled`；`tdx` 目录/成员刷新直接 400 `sector_source_unavailable` |
| `cninfo` | 所属板块候选 | — | — | 未验证，不抓取；在刷新来源解析中被拒绝 |

### 2.3 交易日冻结规则

所有快照/资金流的 `trade_date` 必须是有效日历日期（`YYYYMMDD` 或 `YYYY-MM-DD`，统一归一为
`YYYY-MM-DD`），且不晚于上海当日。周末与节假日**按上游明确返回的交易日接受**（例如 F10 `N001`
返回周末日期时不额外做交易日历判断）。规则要点：

- 上游响应没有可信 `trade_date` 时，不生成快照/资金流，只允许更新目录；返回 warning `trade_date_unverified`。
- 东财/开盘啦排行请求参数里的 `date` 不被当作交易日；只认响应条目/载荷里显式的 `trade_date`。
- F10 `board_trading` 以 `N001` 为交易日；F10 `board_flow` 以汇总行为交易日；东财排行/成分以条目
  `trade_date` 为准；`money_flow.daily` 以记录 `date` 字段为准。
- 采集或请求发生日期**绝不替代**缺失的 `trade_date`；非法格式或未来日期跳过并产生 warning。
- F10 回填（`backfill` 模式、`date`/`from`/`to` 参数）不支持，校验阶段即拒绝 `sector_backfill_unsupported`。

### 2.4 字段映射与单位

当前解析器**不确认任何金额/涨跌幅单位**：

- 所有 `sector_snapshots.change_pct_unit` 与 `amount_unit` 均为 `unknown`；
- 所有 `sector_flows.amount_unit` 均为 `unknown`；
- 仅 `money_flow.daily` 资金流的 `ratio_unit` 为 `percentage_points`，其余来源为 `unknown`；
- 没有来源写入 `yuan` 或 `percent_points` 的涨跌幅单位。

| 来源与接口 | 已映射字段（仅列已确认） | 未确认/仅原始 |
| --- | --- | --- |
| F10 `board_trading` | `N001`→日期、`N002`→`index_value`、`N003`→`turnover_amount`、`N004`→`up_count`、`N005`→`down_count` | `change_pct` 保持 NULL；`N006`–`N010` 仅进 `raw_json`；最新行空值保持 NULL |
| F10 `board_flow` | 汇总行（`N002 == "板块"` 且 `N003` 为目标代码）：`N001`→日期、`N002`→目录类别/名称线索、`N005`→`main_net`；成员行要求 6 位 `N003` | `N006`–`N010` 进 `extra_json`/`raw_json`；`main_buy_net` 等未确认列不硬造；缺少汇总行 warning `f10_board_flow_summary_row_missing` |
| 东财板块排行/快照 | `sector_code`、`sector_name`、`price`→`index_value`、`change_pct`、`up_count`/`down_count`、领涨股代码/名称/涨跌幅 | 单位全 `unknown`；无条目 `trade_date` 时不写快照 |
| 东财板块 K 线 | `trade_date`、`close`→`index_value`、`change_pct`、`amount`→`turnover_amount`、`turnover_rate`、`amplitude` | 单位全 `unknown` |
| 东财板块资金流 | `main_net`、`main_net_ratio`、`super_large_net`、`large_net`、`medium_net`、`small_net` | `main_buy_net` 为 NULL；单位 `unknown`/`unknown` |
| 东财板块成分/所属板块 | `stock_code`、`stock_name`、交易所号段推断 | 其余字段仅原始 |
| 开盘啦排行 | `plate_id`/`plate_name`、`zs_type`（缺省 `industry`）、`stock_count`→`member_count`、`net_inflow`→`main_net` | `index_value`/`turnover_amount` 为 NULL；`net_inflow_5d`、`change_pct2`、`amount`、`buy_amount`、`sell_amount` 进 `extra_json`；单位 `unknown`；仅可信交易日写快照/资金流 |
| 开盘啦成分 | `code`/`name`，交易所号段推断 | 其他字段仅原始 |
| `money_flow.daily` | 按 6 位股票代码匹配本地成员并展开到多个板块：`date`、`main_net`、`main_ratio`→`main_net_ratio`、`main_super_large_net`→`super_large_net`、`main_large_net`→`large_net`、`main_medium_net`→`medium_net`、`main_small_net`→`small_net`、`main_buy_net` | `amount_unit=unknown`、`ratio_unit=percentage_points`；非法日期/代码、未映射代码产生 warning；最多 200 对 |

前端只在 `amount_unit === "yuan"` 时做万/亿格式化，只在 `ratio_unit === "percentage_points"` 时追加 `%`；
其余一律按原始数值展示并带「单位未确认」提示，不做任何换算。资金流接口固定返回
`unit_note: "金额单位未确认，按原始值展示，不换算为元"`。

## 3. 7 日窗口与缺失语义

- **7 日 = 最近 7 个不同交易日**，按 `trade_date` 去重降序取最多 7 天，不是 7 个自然日。
  `as_of` 缺省为上海今日；返回窗口只包含 `trade_date <= as_of` 的记录。
- **缺失不补 0**：窗口由该板块所有可用来源的最近 7 个不同交易日共享确定；所选来源在某交易日
  没有记录时保留该日期的空槽位（值全为 `NULL`），折线在该处断开。窗口内实际有 N 个非空点就计 N 个，
  不做前值填充、不插值、不以 0 代替。快照/资金流金额、比例、家数缺失保持 `NULL`，导出中为空单元格。
- 接口 `days` 参数范围 1–14、默认 7；存储层查询上限更宽（1–366），用于显式日期范围查询。
- 单源规则：图表/序列一次只选一个 `source`，绝不把不同来源的点拼在同一条线上。选择顺序为
  窗口内非空点数最多者优先；并列时按来源优先级 `f10` < `em` < `kph`（资金流包含 `money_flow.daily` 排在其后），
  再按最新 `fetched_at` 降序、`source` 升序决定。快照序列选择会跳过 `tdx` 来源。
  窗口内点数少于 `days` 但非空时返回 warning `partial_series`。
- `chart_metric`：默认用 `index_value`；只有当至少 2 个点带 `change_pct` 且 `change_pct_unit == "percent_points"`
  时才改用 `change_pct`；两者都不满足则为 `null`。当前来源单位均为 `unknown`，因此通常返回 `null`
  （前端仍可展示原始 `change_pct` 值并标注单位未确认）。
- 显式起止日期查询（`from`/`to`）返回区间内全部来源行供核对；图表/JSON 序列仍按上面单源规则取数。
  响应中的 `sources`/`mixed_source` 用于提示本地存在多来源，图表只展示选定来源。
- 列表/总览的 `latest` 与 `seven_day` 都基于同一选定来源；`status` 为 `empty`、`stale` 或 `ok`。
  陈旧判定：目录 `fetched_at` 超过 72 小时，或 `as_of` 与最新交易日相差超过 7 天。

## 4. 资金流口径

- 板块汇总与成员明细同存 `sector_flows`，靠 `stock_code=''`（汇总）与非空（成员）区分；
  `scope=sector` 只读汇总行，`scope=member` 只读成员行。
- 主键 `(sector_id, trade_date, source, stock_code)` 允许同一板块同一天同时保留汇总和多个成员行，
  也允许不同来源分别落库；不会用一个来源的行覆盖另一个来源。
- 序列接口默认 `scope=sector`，使用单源选择规则取一份来源；显式 `from`/`to` 时返回区间内
  指定来源（若有 `source`）或全部来源的原始行。成员明细序列同样单源，并返回 `flow_source` 与
  `available_sources`，不做跨来源合并。
- `extra_json` 保留来源特有字段（如开盘啦的 5 日净流入、买入/卖出额、涨跌幅2 等），前端以原始
  字段展示；未确认字段不提升为固定列。
- 成员级资金流通过 `sector.member_flow` 任务补充：把请求股票代码或 `sector_ids` 展开为本地
  `sector_members` 的成员关系，一次批量请求 `money_flow.daily`，再按代码落成成员行；如果没有任何
  映射则不发起上游请求并存一条空结果。未映射代码/不属于指定板块的成员会记录 warning。
- 所有资金流金额单位均为 `unknown`，接口、面板与 LLM 上下文都只按原始值引用，不换算为元/亿元；
  仅 `money_flow.daily` 的占比为百分点。

## 5. 限流、缓存与任务

### 5.1 独立限流器

板块中心有独立的进程级 `sector.*` 限流设置（8 项，修改后需重启控制台生效）：

| 键 | 默认 | 范围 | 作用 |
| --- | --- | --- | --- |
| `sector.min_interval_ms` | 5000 | 5000–60000 | 相邻请求最小间隔（毫秒）；进程内串行，抖动只增加等待 |
| `sector.jitter_percent` | 20 | 0–50 | 在最小间隔上增加的随机抖动百分比 |
| `sector.max_retries` | 1 | 0–5 | 超时/连接失败/5xx 的最大重试次数 |
| `sector.retry_base_delay_ms` | 2000 | 100–60000 | 指数退避基础延迟（毫秒） |
| `sector.cooldown_seconds` | 1800 | 30–7200 | 403/429 后的冷却秒数；超时/连接失败/5xx 重试耗尽使用 `min(值, 60)` 秒短冷却 |
| `sector.timeout_ms` | 15000 | 1000–60000 | 单次上游请求总超时（毫秒） |
| `sector.operation_budget_ms` | 90000 | 10000–300000 | 单次刷新/操作累计预算（毫秒） |
| `sector.max_sectors_per_run` | 20 | 1–200 | 单次任务/刷新最多处理的板块数 |

限流作用域：

- 仅约束板块中心自己创建的 F10/Market 客户端与刷新、采集 RPC；**不与市场雷达、F10 个股采集或巨潮共享**
  间隔与冷却状态（市场雷达/F10 个股任务保持原有限流与代理配置）。
- 进程内串行等待，不允许并发突发；每次实际请求都经过同一节奏控制，重试同样受间隔与预算约束。
- 403/429 进入配置的完整冷却，超时/连接失败/5xx 重试耗尽进入 `min(cooldown_seconds, 60)` 秒短冷却；冷却中刷新接口返回 `429 sector_cooldown`（带 `retry_after_ms` 与
  `Retry-After` 响应头），前端不自动重试。
- F10 历史接口另有一把独立串行限流器：最小间隔 ≥300ms、每个上海自然日最多 200 次，用于 F10
  `board_trading`/`board_flow` 请求；它与 `sector.*` 节奏叠加生效。
- 运行中的限流字段、请求/完成/重试/连续失败计数、冷却剩余、最近成功/错误与缓存统计由
  `GET /api/sectors/status` 返回。任务运行报告中的 `retries` 字段固定为 0（实际重试次数见限流诊断）。

### 5.2 缓存

- 控制台只对「个股所属板块」的显式实时查询使用独立缓存：key 为 `em_stock_belongs:<code>`，
  TTL 300 秒（5 分钟），同 key 并发请求合并、失败不缓存。
- 板块总览、详情、快照、资金流、成员、新闻等只读接口没有额外进程内缓存，直接读 SQLite。
- 没有通用 60 秒快照缓存；重复查看本地数据不会触发上游请求。
- 市场代理配置复用设置中的 `market.proxy`；没有单独的 `sector.proxy` 设置键。

### 5.3 采集任务

板块任务使用通用任务表与运行器，但强制单并发、无分片（单分片执行），并要求启动时注入板块执行上下文；
缺少上下文时任务直接失败且不发起任何上游请求。

| dataset / method | 刷新 kind | 主要参数 | 默认 `max_records` | 说明 |
| --- | --- | --- | --- | --- |
| `sector.catalog` | `catalog` | `source`（`em`/`kph`）、`sector_type`/`zs_type`、`arg`、`categories` | 5000 | `em` 目录刷新要求非空 `sector_type`；`f10` 目录不支持；`tdx` 目录需类别但当前通道不可用 |
| `sector.members` | `members` | `source`、`sector_ids`（≤20） | 5000 | 成员替换按 `(sector_id, source)` 删除后写入；空结果不删除旧成员 |
| `sector.snapshot` | `snapshot` | `source`、`sector_ids`（≤20）或 `codes`（≤200）、`date`/`from`/`to` | 1000 | F10 不支持日期/区间回填；东财/开盘啦受可信交易日约束 |
| `sector.flow` | `flow` | `source`、`sector_ids`（≤20）或 `codes`（≤200） | 5000 | 上述来源限制；东财资金流刷新依赖直连市场客户端 |
| `sector.member_flow` | `member_flow` | `codes`（≤20）、可选 `sector_ids`（≤20） | 200 | 固定 `source=money_flow.daily`；展开本地成员关系批量拉取；刷新端点不支持 |

创建任务（`POST /api/sectors/tasks`）通用约束：

- 允许字段：`kind`、`source`、`sector_ids`、`codes`、`date`、`from`、`to`、`sector_type`、`arg`、
  `zs_type`、`categories`、`schedule_kind`（默认 `manual`）、`schedule_expr`、`enabled`（默认 `true`）、
  `mode`（默认 `full`，可选 `full`/`incremental`/`backfill`/`refresh`）、`max_records`、`name`、
  `concurrency`（默认 1，且只能为 1）。
- 非目录类任务的 `sector_ids` 必须已存在于本地目录，否则 404 `sector_not_found`。
- 按 `dataset + source + 排序后的 sector_ids + 排序后的 codes` 去重；已存在时返回既有任务与
  `created:false`（HTTP 200），否则创建并写 `sector.task.create` 审计（HTTP 201，含 `created:true`）。
- 拒绝未知参数、非法 `sector_id`/代码、来源与命名空间/kind 不匹配（`sector_source_mismatch`）、
  F10 回填（`sector_backfill_unsupported`）、并发不为 1（`sector_concurrency_invalid`）、
  超限（`sector_limit_exceeded`，如超过 20 个板块/200 个代码/20 个 member_flow 代码）。
- 任务校验在创建/更新/执行三处生效；直接插入数据库绕过校验的坏任务在执行时也会失败且不发请求。

执行语义：

- 任务在 `sector.*` 分支运行：支持暂停/取消/恢复（按板块间与操作间检查点协作生效），已完成板块
  保留，部分失败不阻塞其他板块，最终状态反映成功/部分失败；单次运行写入原始载荷、typed 表、
  `change_log` 与检查点；审计写 `sector.collect`。
- 目标解析：`catalog` 为来源级单目标；其他 kind 按 `sector_ids` 排序后逐板块执行，若只传股票代码，
  F10 代码会映射为 `tdx:<code>` 板块目标，其他来源在当前成员关系中解析并记录 `stock_not_in_sector:<code>`。
- `member_flow` 为一次批量 RPC，不逐板块；无本地映射时不发上游请求。
- 单次运行受 `sector.max_sectors_per_run`、操作预算、限流冷却约束；达到预算或冷却时停止剩余目标。

## 6. HTTP API

所有板块 JSON 错误沿用 `{"error":{"code","message","hint"}}`；非法 `sector_id` 返回 400 `invalid_sector_id`，
不存在的目录/观察/别名分别返回 404 `sector_not_found` / `sector_watch_not_found` /
`sector_alias_not_found`。`sector_id` 路径参数格式为 `^[a-z0-9_]{2,16}:[A-Za-z0-9_.-]{1,64}$`。
分页 `limit`/`offset` 在总览/目录默认 50、上限 200；成员、快照、资金流默认 100、上限 500；新闻默认 20、
上限 100；导出默认/上限 2000。日期参数统一 `YYYY-MM-DD`，非法返回 400；`days` 默认 7、范围 1–14。
布尔查询参数接受 `true`/`false`/`1`/`0`。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/sectors`、`/api/sectors/catalog` | 板块目录分页：`category`、`namespace`、`source`（别名，过滤来源/命名空间）、`q`（代码/名称/别名，忽略大小写）、`watched`、`limit`/`offset`；返回 `items`（含 `aliases`、`watched`、`note`、`latest_trade_date`、`fetched_at`）、`total`、`limit`、`offset`、`degraded:false`、`warnings` |
| `GET` | `/api/sectors/overview` | 板块总览：`days`、`as_of`、`category`、`namespace`、`source`、`q`、`watched`、`sort`（`watched` 默认 / `name` / `date` / `change_pct` / `main_net`）、`limit`/`offset`；返回 `{as_of,days,items,total,limit,offset,degraded:false,warnings}`；SQL 中完成过滤/排序/分页后再取每页序列，每项含 `latest`、`seven_day`、`flow_latest`、`series_source`、`flow_source`、`chart_metric`、`stale`、`status`、`mixed_source`、`sources`、`warnings` |
| `GET` | `/api/sectors/flow-ranking` | 资金流排行：参数同总览但固定按 `main_net` 排序；无本地数据时返回空列表与提示 warning |
| `GET` | `/api/sectors/status` | 返回限流诊断字段、`cache_entries/hits/misses/coalesced`、`counts`（六表计数）、`last_snapshot_at`、`last_flow_at`、`sources`（`tdx:disabled`、`em:available`、`kph:available`、`cninfo:unverified`）；不访问上游 |
| `GET` | `/api/sectors/{sector_id}` | 板块详情：`days`、`as_of`、`source`、`include_raw`；返回 `sector`、`watch`（未观察为 null）、`aliases`、`series_source`、`latest`、`chart_metric`、`seven_day`、`flow_source`、`flow_latest`、`meta`（`amount_unit`/`change_pct_unit`/`ratio_unit`/`stale`/`sources`/`mixed_source`/`warnings`）；`include_raw` 附加目录与选定日期同源快照/资金流原始 JSON |
| `GET` | `/api/sectors/{sector_id}/members` | 成员分页：`q`、`source`、`limit`/`offset`、`refresh`；`refresh=true` 走显式刷新，冷却 429、预算 504；上游失败且本地非空时保留本地并 `degraded:true` + warning，本地也为空返回 502 |
| `GET` | `/api/sectors/{sector_id}/snapshots` | 快照：`days`/`as_of` 或 `from`/`to`、`source`、`limit`/`offset`、`include_raw`；显式区间返回区间内全部来源行，否则最多取 `days` 个不同交易日并去重；缺失值保持 null |
| `GET` | `/api/sectors/{sector_id}/flows` | 资金流：`scope=sector\|member`（默认 `sector`）、`days`/`as_of` 或 `from`/`to`、`source`、`limit`/`offset`、`include_raw`；返回 `flow_source`、`unit_note`、`items`（含 `extra` 对象）；`include_raw` 额外给 `raw_json`/`extra_json` |
| `GET` | `/api/sectors/{sector_id}/news` | 本地关联新闻/电报：`from`/`to`、`keyword`、`limit`/`offset`；由板块名称、别名、前 200 个成员代码在本地 `news_articles`/`news_bodies` 精确匹配（不访问上游、不返回正文）；返回 `keywords`、`items`（含 `news_category`、`stocks`、`matched_by`）、`total`；成员超过 200 时 warning `members_truncated_to_200` |
| `GET` `POST` | `/api/sectors/watchlist` | 观察列表；`POST {sector_id,note?}`（note≤200，目录必须存在），新增 201、已存在 200，写 `sector.watchlist.add` 审计 |
| `DELETE` | `/api/sectors/watchlist/{sector_id}` | 移除观察，写 `sector.watchlist.remove` 审计；不存在返回 404 |
| `GET` `POST` `DELETE` | `/api/sectors/{sector_id}/aliases` | 别名列表 / 新增 / 删除；`POST {alias,note?}`（alias 1–64 字符且无控制字符，note≤200），写 `sector.alias.add`；`DELETE` 通过 JSON body `{alias}` 指定别名（目录须存在），写 `sector.alias.remove` |
| `GET` | `/api/sectors/stock/{code}` | 个股所属板块只读本地查询；`refresh=true` 时调用 `market.em_stock_belongs` 实时匹配本地目录（含别名，忽略大小写），未匹配项 `sector_id:null` 并给 warning，不写数据库；返回 `{code,items,source:"empty\|local\|live\|merged",degraded,warnings}`；实时过期缓存 300 秒，失败保留本地并 `degraded:true` |
| `POST` | `/api/sectors/refresh` | 显式刷新入口，body `{kind,sector_id?,source?,date?,from?,to?,sector_type?,arg?,zs_type?,categories?}`；`kind` 必填（`catalog`/`members`/`snapshot`/`flow`，`member_flow` 在此被拒）；路径与 body 的 `sector_id` 不一致返回 400 `sector_id_mismatch`；返回 `{ok,kind,sector_id,source,upserted:{catalog,members,snapshots,flows},degraded,warnings,diagnostics}` |
| `POST` | `/api/sectors/{sector_id}/refresh` | 同上，`sector_id` 由路径提供；`/api/sectors/{sector_id}/sync` 与 `/api/sectors/sync` 为同义路由 |
| `POST` | `/api/sectors/tasks` | 创建板块采集任务，参数与去重见上一节；返回任务摘要与 `created` |
| `GET` | `/api/export/{dataset}` | 板块中心导出数据集：`sector-catalog`（别名 `sectors`）、`sector-members`、`sector-snapshots`、`sector-flows`、`sector-watchlist`、`sector-aliases`；支持 `sector_id`、`scope`（仅 flows，`sector`/`member`）、`source`、`code`、`from`/`to`、`limit`/`offset`；缺失数值为空格子 |

刷新错误映射：冷却 429 `sector_cooldown`（含 `retry_after_ms` 与 `Retry-After`）；操作预算 504
`sector_budget_exceeded`；上游失败 502 `sector_upstream_error`；存储失败 500 `sector_store_error`；
开盘啦目标不在 Top-N 422 `sector_not_in_ranking`；没有配置受控客户端 503 `gate_uncovered`；
来源不支持/未验证 400 `sector_source_unavailable`；东财目录刷新缺 `sector_type` 400
`sector_type_required`；任务执行缺少板块上下文时 503 `sector_rpc_unavailable`（且不发请求）。

CSV 导出列：

| 数据集 | 列 |
| --- | --- |
| `sector-catalog` / `sectors` | `sector_id,namespace,sector_code,sector_name,category,level,parent_id,member_count,fetched_at,run_id` |
| `sector-members` | `sector_id,stock_code,stock_name,exchange,weight,in_date,source,fetched_at,run_id` |
| `sector-snapshots` | `sector_id,trade_date,source,index_value,change_pct,change_pct_unit,turnover_amount,amount_unit,turnover_rate,amplitude,up_count,down_count,member_count,lead_stock_code,lead_stock_name,lead_stock_change_pct,fetched_at,run_id` |
| `sector-flows` | `sector_id,trade_date,source,stock_code,main_net,main_net_ratio,super_large_net,large_net,medium_net,small_net,main_buy_net,amount_unit,ratio_unit,extra_json,fetched_at,run_id` |
| `sector-watchlist` | `sector_id,note,created_at,updated_at` |
| `sector-aliases` | `alias_key,alias,sector_id,note,created_at,updated_at` |

导出时 `sector-catalog` 按目录分页，`sector-members`/`sector-snapshots`/`sector-flows` 按目录聚合最多
2000 行再按 `code`/`source` 过滤分页（快照/资金流还支持 `from`/`to`）；观察列表与别名忽略
`limit`/`offset`，只按 `sector_id` 过滤。`extra_json` 原样输出。

## 7. 前端 UI

- 路由 `#/sectors`，导航项「板块中心」；页面把 `sector`、`category`、`watched`、`q` 同步到 URL 查询串，
  支持 `#/sectors?sector=<id>` 深链选中，也支持从市场雷达跳转 `#/sectors?q=<名称>`。
- 总览：筛选（分类、观察、关键词）、排序（观察优先/名称/日期/涨跌幅/主力净额）、分页；每行展示
  选定来源、最新快照、7 日走势与资金流摘要；空态、降级、单位未确认与多来源 warning 明确展示。
- 顶部状态条：展示冷却剩余、限流参数、请求/重试/失败、缓存命中/合并、六表计数、各来源状态与最近时间。
- 详情面板：
  - 基本资料、观察开关与备注、别名新增/删除；
  - 7 日图（纯 SVG，无图表库）：`综合`/`涨跌幅`/`成交额`/`主力净额` 切换、图表/表格切换、
    悬浮提示；无数据处断线不补值；综合线在存在 `change_pct` 时按累计原始涨跌展示，否则显示指数相对首点的
    变化或原始值；下方汇总卡（7 日累计涨跌、成交额原始合计、主力净额、净流入天数、最大流入/流出）均按原始值
    并标注单位未确认；箭头/配色仅作展示，不构成预测；
  - 资金流面板：板块汇总/成员明细切换，按原始单位展示金额与分档净额，`extra` 字段原样展示；
  - 成员表：分页、搜索、代码可跳转 `#/data?code=...&from=sectors`，展示来源/采集时间/陈旧标记；
  - 关联新闻：本地匹配结果，标题/来源/匹配方式/板块新闻分类/关联股票展示，电报跳转
    `#/telegraph?tab=history&keyword=...`，可跳转相关个股；
  - 导出按钮：目录、成员、快照（带来源/日期）、资金流（带 scope/来源/日期）、别名、观察列表。
- 手动刷新按钮：只对当前选中板块发起一次 `POST /api/sectors/{sector_id}/refresh`（kind=snapshot），
  同一时间只允许一个刷新在途，禁止自动重试；`members?refresh=true` 由成员面板触发；
  「个股所属板块」默认只读本地，点击「查询东财板块」才带 `refresh=true` 访问上游，失败保留本地。
- 市场雷达：板块/指数工具面板提供「在板块中心查看」链接；`#/market?tab=...` 支持 URL 深链切换。
- 设置页：新增「板块中心」限流面板，可编辑 8 个 `sector.*` 键并提示需重启。
- 个股详情页：显示该股所属本地板块徽章，点击跳回 `#/sectors?sector=...`；支持 `from=sectors` 返回提示。

### 决策台只读上下文

研判、问答、简报请求可带 `include_sectors`（UI 文案「附本地板块事实」）；默认关闭，本地确定性
provider 会拒绝该标志，外部 OpenAI 兼容模型才可携带。上下文只读取本地已落库数据（不触发上游）：

- 优先观察列表（按 `updated_at` 倒序），再取最近有快照/资金流的板块，去重后最多 6 个；
- 每个板块最多一行、单行截断 400 字符；快照序列取 `as_of` 前 7 个交易日单源，资金流取汇总口径
  最近 2 个交易日单源；无快照且无资金流点的板块跳过；
- 行内给出目录名称/类别/别名、`series_source`/`flow_source`、最新日期指标与单位、近 7 日序列、
  资金流与采集时间，并带「未知单位仅按原值引用」提示；
- 引用标识为 `sector:<id>`，必须出现在有效引用列表内；提示词明确禁止把未知单位换算成元/百分比，
  禁止据此给出交易指令；输出仍受原有引用/策略校验约束。

## 8. 限制与未覆盖

- **schema 版本**：设计稿为 v38，实际为 v40；本文档以实际实现为准。
- **保留策略未清理板块表**：存储层提供 `prune_sector_snapshots_before` / `prune_sector_flows_before` 及单测，
  但控制台保留策略任务当前**没有调用**这两个方法；板块快照/资金流不会被 `snapshot_days` 自动清理，
  需要手工维护或后续接入。
- **`/api/catalog` 未登记板块路由**：REST 目录清单没有追加 `/api/sectors*` 与 `/api/export/sector-*` 条目；
  接口本身可用，但接口目录里查不到这些路由。
- **单位未验证**：除 `money_flow.daily` 占比外，金额/涨跌幅单位均为 `unknown`；不换算、不推断。
  因而 `chart_metric` 通常不回退到百分比。
- **部分来源未启用/未验证**：`tdx` 板块通道禁用；`cninfo` 所属板块未验证不抓取；东财资金流刷新
  依赖控制台带直连市场客户端；开盘啦快照/资金流要求排行响应自带可信交易日；开盘啦刷新只支持
  目标在 Top-N（200）内；东财排行若无响应交易日只更新目录不写快照。
- **无跨来源合并**：同一板块的不同来源数据分别保存，图表只选一个来源；别名/名称不自动合并，
  请用别名与观察列表人工整理。`matched_by` 的板块匹配也是精确/包含匹配，不做语义消歧。
- **无 F10 历史回填**：F10 不支持指定日期或区间回填，`backfill` 校验即拒。
- **无自动实时推荐/推送**：页面不轮询、不自动刷新；不提供投资建议、目标价、自动交易或下单。
- **成员表主键不含来源**：同一板块同一股票只能保留一条成员记录（按来源覆盖）。
- **任务运行计数**：任务报告 `retries` 固定为 0，不反映底层限流器重试；以 `/api/sectors/status` 诊断为准。
- **缓存范围有限**：只有个股所属板块实时查询有 300 秒缓存；其他板块接口无额外缓存。
- **无新增网关/MCP 方法**：板块中心复用现有网关 RPC（`f10.market_report`、`market.*`、`money_flow.daily` 等），
  不注册新的网关方法或 MCP 工具。
- **导出限制**：导出最多 2000 行；成员/快照/资金流跨全部目录时先取前 2000 行聚合再过滤，
  超大库可能截断，请指定 `sector_id` 缩小范围。

## 9. 验证命令

以下命令均在仓库根目录执行（Rust 工具链需把
`/home/qtt19/.rustup/toolchains/1.89.0-x86_64-unknown-linux-gnu/bin` 加入 `PATH`）：

```bash
export PATH="/home/qtt19/.rustup/toolchains/1.89.0-x86_64-unknown-linux-gnu/bin:$PATH"
cd /home/qtt19/Easy-tdxquant

# 定向测试
cargo test -p etdx --lib sector
cargo test -p etdx-store --lib sector
cargo test -p etdx-console --lib api_sectors
cargo test -p etdx-console --lib sector
cargo test -p etdx-console --lib llm_context

# 前端
cd crates/etdx-console/web-src
npm run check
npm test -- --run src/views/sectors.test.tsx src/components/sector-seven-day-chart.test.tsx \
  src/components/sector-flow-panel.test.tsx src/components/stock-sector-panel.test.tsx
cd /home/qtt19/Easy-tdxquant

# 文档与镜像
.venv/bin/python scripts/package/sync_docs.py --check
.venv/bin/python -m mkdocs build --strict
.venv/bin/python scripts/verification/check_pages_links.py site

# 工作区检查
git diff --check
git status --porcelain
```

全量质量门禁（实施后发布前应执行）见 [`CONSOLE.md`](CONSOLE.md) 对应章节或 CI 配置：
`cargo fmt --all -- --check`、`cargo check --workspace --all-targets --locked`、
`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`、
前端 `npm run check` / `npm test`。
