# 市场雷达

市场雷达是控制台新增的只读行情聚合页：把公开的情绪、板块、涨跌停池、历史复盘、盘口异动和人气榜放到同一视图，不落库、不写审计、不参与交易决策台规则计算，也不构成投资建议。

## 功能

前端路由 `#/market`，包含十个按需加载的 Tab：

| Tab | 数据 | 来源 |
| --- | --- | --- |
| 市场情绪 | 财联社市场温度/涨跌分布/涨停梯队；开盘啦涨跌停/ST 统计、涨跌分布、成交额与市场人气（支持历史日期） | 财联社、开盘啦 |
| 板块热度 | 财联社板块热度/轮动/今日风口/风口个股/盘面主线；开盘啦行业/地域/精选板块排行与历史成分股 | 财联社、开盘啦 |
| 指数板块 | 东方财富默认六大/全部指数行情、行业/概念/行业分级板块排行与成分股、个股所属板块；财联社行业板块 | 东方财富、财联社 |
| 涨停池 | 涨停明细、连板数、首封/最后封板时间、开板次数、换手、成交额、流通市值、板块 | 东方财富 |
| 跌停池 | 跌停明细、连续跌停、封单额、最后跌停时间、换手、成交额、板块 | 东方财富 |
| 昨日涨停 | 昨日涨停股今日表现、昨日连板、昨日封板、开盘涨幅、换手、振幅 | 东方财富 |
| 历史复盘 | 开盘啦历史涨停/跌停/风标池、涨停梯队、盘面梳理、涨停复盘 | 开盘啦 |
| 盘口异动 | 东方财富盘口异动列表与个股异动详情 | 东方财富 |
| 人气榜 | 排名、代码、名称、标签（不追加逐股行情请求） | 同花顺 |
| 个股工具 | 财联社个股 K 线（日/周/月/年）与分时；问财自然语言选股（仅手动提交） | 财联社、问财 |

页面只加载当前 Tab（历史复盘只加载当前子视图；个股工具仅在手动提交后查询）的数据，默认不自动轮询；顶部可选择关闭 / 60 秒 / 180 秒自动刷新（默认关闭），开启后仅在页面可见时刷新当前激活 Tab 的查询与状态接口，不自动提交或刷新问财查询；页面隐藏时暂停计时，恢复可见后按剩余周期等待而非立即补发。点击「刷新」会失效当前页面查询并重新读取状态。顶部展示统一限流/重试/冷却与缓存命中/合并计数诊断。

## 数据源与网关方法

所有请求复用 F10 的 HTTP/TLS/DNS/代理传输栈，并按来源设置浏览器/客户端请求头。开盘啦使用 POST 表单（`Content-Type: application/x-www-form-urlencoded; charset=UTF-8`），复用现有 `Work::Post` 传输；其余为 GET。

| 网关方法 | 参数 | 说明 |
| --- | --- | --- |
| `market.emotion` | 无 | 财联社市场情绪 `/v2/quote/a/stock/emotion` |
| `market.sector_heat` | 无 | 财联社板块热度 `/v2/quote/a/plate/plate_heat_list` |
| `market.sector_rotation` | `days`（1–10，默认 4） | 财联社板块轮动 `/v2/quote/a/plate/rotation` |
| `market.limit_up_pool` | `date`（`YYYYMMDD` 或 `YYYY-MM-DD`，可选） | 东方财富涨停池 `/getTopicZTPool` |
| `market.limit_down_pool` | `date`（同上，可选） | 东方财富跌停池 `/getTopicDTPool` |
| `market.yesterday_limit_up` | `date`（同上，可选） | 东方财富昨日涨停 `/getYesterdayZTPool` |
| `market.hot_rank` | `limit`（1–100，默认 100） | 同花顺人气榜 `/fuyao/hot_list_data/out/hot_list/v1/stock` |
| `market.zt_reasons` | 无 | 财联社当日涨停原因 `/quote/index/up_down_analysis` |
| `market.emotion_kph` | `date`（可选；缺省或上海今日走实时，历史日期走历史 host） | 开盘啦市场情绪 `/w1/api/index.php`（`ZhangFuDetail` / `HisZhangFuDetail`） |
| `market.kph_sector_ranking` | `date`、`zs_type`（`industry`/`region`/`selected`，默认 `industry`）、`limit`（1–200，默认 50） | 开盘啦板块排行 `RealRankingInfo`，按 50 条分页 |
| `market.kph_sector_stocks` | `plate_id`（必填）、`date`（必填且严格早于上海今日） | 开盘啦历史成分股 `ZhiShuStockList_W8`，每页 1000、最多 5 页 |
| `market.kph_limit_history` | `date`（必填且严格早于上海今日）、`kind`（`limit_up`/`limit_down`/`wind_vane`，默认 `limit_up`）、`limit`（1–500，默认 50） | 开盘啦历史涨跌停/风标池 `HisDaBanList`，按 50 条分页 |
| `market.kph_limit_ladder` | `date`（可选；实时/历史） | 开盘啦涨停梯队 `GetZhangTingTianTi` |
| `market.kph_market_review` | `date`、`st`（1–100，默认 30）、`page`（1–100，默认 1） | 开盘啦盘面梳理 `GetPMSL_PMLD`，单页 |
| `market.kph_limit_resumption` | `date`（必填且严格早于上海今日）、`st`（1–100，默认 100）、`page`（1–100，默认 1） | 开盘啦涨停复盘 `GetPlateInfo_w38`，单页 |
| `market.cls_wind` | 无 | 财联社今日风口 `/v2/todayTuyere`（`api3.cls.cn`） |
| `market.cls_wind_stocks` | `plate_code`（必填） | 财联社风口个股 `/v2/quote/a/plate/tuyere/stocks` |
| `market.cls_mainline` | 无 | 财联社盘面主线 `/v2/dingPan/mainline`（`api3.cls.cn`） |
| `market.em_changes` | `change_type`（8201–8218/64/128，默认 `8201`）、`filter_st`（默认 `true`）、`limit`（1–2000，默认 200） | 东方财富盘口异动 `/getAllStockChanges`，默认过滤北交与 ST |
| `market.em_change_detail` | `code`（必填）、`market`（必填）、`date`（可选，默认上海当日） | 东方财富个股异动详情 `/getStockChanges` |
| `market.em_index_quotes` | `all`（默认 `false` 默认六大指数；`true` 全部） | 东方财富指数行情 `push2delay` `/api/qt/clist/get` |
| `market.em_sectors` | `sector_type`（`industry`/`concept`/`industry_l1`/`industry_l2`/`industry_l3`，默认 `industry`） | 东方财富板块排行 `/api/qt/clist/get`，按 200 条分页、最多 10 页 |
| `market.em_sector_stocks` | `sector_code`（必填） | 东方财富板块成分股 `/api/qt/clist/get`，按 200 条分页、最多 10 页 |
| `market.em_stock_belongs` | `stock_codes`（必填，逗号/空格分隔，最多 50 个） | 东方财富个股所属板块 `/api/qt/ulist.np/get` |
| `market.cls_sector_industry` | 无 | 财联社行业板块 `x-quote.cls.cn` `/web_quote/plate/plate_list` |
| `market.cls_stock_kline` | `stock_code`（必填）、`kline_type`（`daily`/`weekly`/`monthly`/`yearly`，默认 `daily`）、`limit`（1–500，默认 50）、`offset`（0–100000，默认 0） | 财联社个股 K 线 `/quote/stock/kline` |
| `market.cls_stock_timeline` | `stock_code`（必填） | 财联社个股分时 `/quote/stock/tline` |
| `market.wencai_query` | `query`（必填，≤200 字符）、`page`（1–100，默认 1）、`perpage`（1–100，默认 50） | 问财自然语言选股（先取 Cookie 再查询 `iwencai.com/stockpick/load-data`） |
| `market.diagnostics` | 无 | 当前限流/重试/冷却状态与最近成功/错误时间 |

日期统一按 Asia/Shanghai 计算，支持 `YYYYMMDD` 与 `YYYY-MM-DD`；非法日期、未来日期以及仅历史接口的当日日期返回参数错误。财联社请求按现有规则附加 `sign` 参数，签名与新闻客户端共用实现。

## 控制台接口

| 方法 | 路径 | 缓存 | 说明 |
| --- | --- | --- | --- |
| `GET` | `/api/market/emotion` | 15 秒 | 代理 `market.emotion` |
| `GET` | `/api/market/sector-heat` | 15 秒 | 代理 `market.sector_heat` |
| `GET` | `/api/market/sector-rotation?days=` | 15 秒 | 代理 `market.sector_rotation` |
| `GET` | `/api/market/limit-up?date=` | 15 秒 | 代理 `market.limit_up_pool` |
| `GET` | `/api/market/limit-down?date=` | 15 秒 | 代理 `market.limit_down_pool` |
| `GET` | `/api/market/yesterday-limit-up?date=` | 15 秒 | 代理 `market.yesterday_limit_up` |
| `GET` | `/api/market/hot-rank?limit=` | 60 秒 | 代理 `market.hot_rank` |
| `GET` | `/api/market/zt-reasons` | 15 秒 | 代理 `market.zt_reasons` |
| `GET` | `/api/market/status` | 不缓存 | 代理 `market.diagnostics`（含 `global_cooldown_remaining_ms` 与 `upstream_cooldowns`），并附带缓存观测字段 `cache_entries` / `cache_hits` / `cache_misses` / `cache_coalesced` |
| `GET` | `/api/market/emotion-kph?date=` | 15 秒 | 代理 `market.emotion_kph` |
| `GET` | `/api/market/kph/sector-ranking?date=&zs_type=&limit=` | 15 秒 | 代理 `market.kph_sector_ranking` |
| `GET` | `/api/market/kph/sector-stocks?plate_id=&date=` | 300 秒 | 代理 `market.kph_sector_stocks` |
| `GET` | `/api/market/kph/limit-history?date=&kind=&limit=` | 300 秒 | 代理 `market.kph_limit_history` |
| `GET` | `/api/market/kph/limit-ladder?date=` | 15 秒 | 代理 `market.kph_limit_ladder` |
| `GET` | `/api/market/kph/market-review?date=&st=&page=` | 15 秒 | 代理 `market.kph_market_review` |
| `GET` | `/api/market/kph/limit-resumption?date=&st=&page=` | 300 秒 | 代理 `market.kph_limit_resumption` |
| `GET` | `/api/market/cls/wind` | 30 秒 | 代理 `market.cls_wind` |
| `GET` | `/api/market/cls/wind-stocks?plate_code=` | 30 秒 | 代理 `market.cls_wind_stocks` |
| `GET` | `/api/market/cls/mainline` | 30 秒 | 代理 `market.cls_mainline` |
| `GET` | `/api/market/changes?change_type=&filter_st=&limit=` | 15 秒 | 代理 `market.em_changes` |
| `GET` | `/api/market/changes/detail?code=&market=&date=` | 60 秒 | 代理 `market.em_change_detail` |
| `GET` | `/api/market/em/index-quotes?all=` | 15 秒 | 代理 `market.em_index_quotes` |
| `GET` | `/api/market/em/sectors?sector_type=` | 15 秒 | 代理 `market.em_sectors` |
| `GET` | `/api/market/em/sector-stocks?sector_code=` | 60 秒 | 代理 `market.em_sector_stocks` |
| `GET` | `/api/market/em/stock-belongs?codes=` | 300 秒 | 代理 `market.em_stock_belongs` |
| `GET` | `/api/market/cls/sector-industry` | 30 秒 | 代理 `market.cls_sector_industry` |
| `GET` | `/api/market/cls/stock-kline?stock_code=&kline_type=&limit=&offset=` | 60 秒 | 代理 `market.cls_stock_kline` |
| `GET` | `/api/market/cls/stock-timeline?stock_code=` | 15 秒 | 代理 `market.cls_stock_timeline` |
| `GET` | `/api/market/wencai?query=&page=&perpage=` | 60 秒 | 代理 `market.wencai_query` |

缓存是进程内短 TTL 缓存（最多 256 条，写入时清理过期条目并按最旧插入淘汰），重启即清空；同 key 的并发请求会合并为一次上游调用，所有等待者共享成功或失败结果，成功结果写入缓存而失败结果不缓存；多个标签页或页面切换不会重复请求上游。上游失败时返回 `market_gateway_error` 并附带下一步提示；缺少必填查询参数返回 400 `invalid_request`。

## 限流与安全

市场雷达与财联社/新浪 7×24 独立计限；财联社、财联社 api3、东方财富 push2ex/push2delay、同花顺、开盘啦实时/历史、问财 Cookie 服务共用同一个市场雷达限流器，默认参数：

| 键 | 默认 | 范围 |
| --- | --- | --- |
| `market.min_interval_ms` | 1200 | 800–60000 |
| `market.jitter_percent` | 15 | 0–50 |
| `market.max_retries` | 2 | 0–5 |
| `market.retry_base_delay_ms` | 2000 | 100–60000 |
| `market.cooldown_seconds` | 900 | 30–7200 |
| `market.timeout_ms` | 8000 | 1000–60000 |
| `market.proxy` | 空 | ≤512 字符 |

- 相邻请求至少间隔 `min_interval_ms`，并叠加 0–N% 随机抖动（只会增加，不会缩短下限）。
- 仅对超时、连接失败和 5xx 重试，按 `retry_base_delay_ms × 2^N` 退避；429 优先遵守 `Retry-After`。
- 403、429 进入全源冷却并使用 `cooldown_seconds`；超时、连接失败和 5xx 重试耗尽只进入 `min(cooldown_seconds, 60)` 秒短冷却，该短冷却按来源隔离，其他来源仍可继续请求。冷却期内不再请求该来源，状态通过 `market.diagnostics` / `GET /api/market/status` 暴露：`global_cooldown_remaining_ms` 为全源冷却剩余，`upstream_cooldowns` 为按剩余时间降序排列的 `{ upstream, remaining_ms }` 列表，`cooldown_remaining_ms` 保持兼容并取二者最大值。
- `last_error` 记录失败来源、请求路径与失败阶段（例如 `F10 HTTP status failure (http 500) [eastmoney_delay /api/qt/clist/get phase=response]`），状态同时保留 `last_error_at`；任意来源成功后清空 `last_error` / `last_error_at`，避免恢复后仍显示旧错误。
- Windows 系统 DNS 配置路径会过滤未指定作用域的 IPv6 link-local、`fec0::/10` 占位 DNS、未指定/广播/多播地址并去重，按 `prefer_ipv4` 优先排列 IPv4 名称服务器；成功解析结果进程内缓存最多 60 秒（最多 64 条），失败不缓存。
- 开盘啦与东方财富分页接口有明确页数/条数上限，避免一次刷新放大成大量请求；问财每次查询串行发起 Cookie 与问财页面两个请求，同样受共享间隔约束；宁可慢也不并发打满。
- 设置页「设置 → 市场雷达」可修改全部参数，均需重启控制台后生效。

## 限制

- 上游均为未公开文档的公网接口，可能变更或限流；缺失字段返回 `null` 或空数组，不做猜测填充。
- 人气榜只返回榜单字段（`quote_enriched=false`），`price` / `change_pct` / `change_amt` 固定为 `null`，避免一次刷新放大成大量逐股请求。
- 开盘啦历史接口仅支持上海昨日及更早日期；当日数据走实时接口（涨停复盘 `limit_resumption` 仅历史）。
- 涨停原因仅支持当日；非交易日或上游尚未更新时列表可能为空。
- 本功能只读展示，不写数据库、不写审计、不调用外部模型，不接入决策台动作/门控/摘要/回放。
- 已补齐 levistock 剩余的东方财富指数/板块、财联社行业板块与个股 K 线/分时，以及问财自然语言选股；问财依赖第三方 Cookie 服务 `api.levizhang.com/getCookie` 与页面抓取，稳定性和合规风险由使用者自行判断，仅支持手动查询，不自动轮询。
- levistock 的 `news_cls.py` 与现有 `news.cls_telegraph`（财联社 7×24 全部/加红/公司等分类）等价；`utils/trade_day.py` 由现有 `workdays.*` 与交易日历覆盖，不重复接入第三方交易日接口。
- 财联社 K 线/分时与东方财富指数行情可能与 TDX 数据不同源，仅作只读参考；代码输入仅支持 6/0/3/920 开头或已带 sh/sz/bj 前缀的 A 股代码。
- F10 公司资讯/公告/路演缓存/研报/详情正文与市场雷达不是同一来源，不在此页展示；其采集、投影与只读接口见 [CONSOLE.md](CONSOLE.md)。
- 请遵守各数据源使用条款，仅作个人研究参考。
