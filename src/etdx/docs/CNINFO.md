# 巨潮资讯（CNINFO）

巨潮资讯是控制台的只读公开披露来源，覆盖 **公告与官方 PDF、互动易问答、公司资料、数据中心** 四类数据。
所有请求都经过控制台内置的巨潮独立限流器；数据落本地 SQLite，原始上游载荷与官方链接保留用于溯源。
该模块不接券商、不产生交易指令，也不修改决策规则或 LLM 政策。

## 页面与入口

- 独立页面：`#/cninfo`，包含「公告」「互动易」「公司资料」「数据中心」四个 Tab。
- 个股详情：`#/data?code=000001` 的「巨潮公告」区块展示最近公告与最近 3 条互动易问答，并可跳转独立页。
- 导航与命令面板：侧栏「情报 → 巨潮」与命令面板均可直达。
- 设置：`设置 → 巨潮限流` 配置请求间隔、抖动、重试、冷却、超时、代理、每日预算与单次最大页数。

### 公告

- 按股票代码或名称解析公司目录（`topSearch/query`），再用 `hisAnnouncement/query` 分页查询公告。
- 支持关键词、分类、公告类型、日期范围与 `auto/cache/remote` 三种来源；`auto` 优先本地缓存，本地无结果才请求上游。
- 公告行保存标题、发布时间、分类/类型、官方详情 URL 与 PDF 地址；`announcement_id` 幂等 upsert。
- PDF 仅在用户点击时按需拉取，校验静态域名、`.pdf` 路径、`%PDF-` 魔数与 10 MiB 上限后写入 `cninfo_document_cache`（最多 200 条 / 256 MiB，按最旧抓取时间淘汰）。

### 互动易

- 使用 CNINFO 公司目录中的 `org_id`（即 IRM `secId`，例如 `gssz0000001`）调用 `company/question`。
- 支持关键词、日期范围、回复状态（全部/已回复/未回复）与 `auto/cache/remote`。
- 保存问题、公司回复、提问/回复时间、是否回复与官方详情 URL；相同 `question_id` 幂等更新。
- 公司目录没有缓存时先解析目录，再查询互动易；不会绕过限流直接批量抓取。

### 公司资料

- 由 IRM 公司头信息（`company/company`）与巨潮公司介绍（`dataCenter/getCompanyIntroduction`）组合而成。
- 字段包括证券简称/全称、行业、市场、网址、邮箱、电话、注册/办公地址、经营范围、主营业务、公司简介、
  注册资本、成立/上市日期、法定代表人、董事长、实际控制人、所属概念。
- 默认读本地缓存，`refresh=true` 强制刷新；原始介绍 JSON 保存在 `raw_introduction` 供追溯。

### 数据中心

- 支持数据集：`company_info`（公司概况）、`introduction`（公司介绍）、`main_indicators`（主要指标）、
  `dividend`（历史分红）、`top10_stockholders`（十大股东）、`top10_circulating_stockholders`（十大流通股东）、
  `stock_structure`（股本结构）、`stockholder_num`（股东户数）、`fund_holdings`（基金持仓）、
  `lift_ban`（限售解禁）、`equity_pledge`（股权质押）、`financing`（再融资）、`integrity`（诚信情况）、
  `sector_plate`（所属板块）。
- 每个数据集按股票代码替换保存原始记录 JSON；`main_indicators` 会把 `year` 与 `middle` 两个序列拆成独立记录。
- `main_indicators` 需要上游 `getCompanyInfo` 返回的 `sign`，客户端会在同一限流器下额外请求一次并附带该参数。
- 默认读本地缓存，`refresh=true` 或 `POST /api/cninfo/datacenter/sync` 强制刷新；`cninfo_datacenter_sync` 记录最近抓取时间与条数。

## HTTP 接口

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/cninfo/companies` | 公司目录检索：`q`、`limit`（1–20）、`refresh`；本地优先，空结果或 `refresh=true` 查上游并 upsert |
| `POST` | `/api/cninfo/companies/refresh` | 强制按 `q` 刷新公司目录 |
| `GET` | `/api/cninfo/announcements` | 公告查询：`code`、`q`、`category`、`announcement_type`、`from`、`to`、`page`（1–100）、`page_size`（1–30）、`source=auto\|cache\|remote`、`refresh` |
| `POST` | `/api/cninfo/announcements/sync` | 同步公告到本地：`code`、可选 `org_id`/`column`/`from`/`to`/`category`/`keyword`/`page_size`/`max_pages` |
| `GET` | `/api/cninfo/announcements/{id}` | 读取本地公告详情 |
| `GET` | `/api/cninfo/announcements/{id}/pdf` | 按需获取并缓存 PDF；响应头 `x-cninfo-cache: hit\|miss`，`application/pdf`、`nosniff` |
| `GET` | `/api/cninfo/irm/questions` | 互动易问答：`code`、`q`、`answered`、`from`、`to`、`page`、`page_size`、`source`、`refresh` |
| `POST` | `/api/cninfo/irm/sync` | 同步互动易问答到本地：`code`、可选 `org_id`/`from`/`to`/`keyword`/`page_size`/`max_pages` |
| `GET` | `/api/cninfo/profile` | 公司资料：`code`、`refresh`；本地优先，缺失或刷新时查上游并 upsert |
| `GET` | `/api/cninfo/datacenter` | 数据中心：`code`、`dataset`、`refresh`；返回 `{source,code,dataset,label,items,sync}` |
| `POST` | `/api/cninfo/datacenter/sync` | 强制刷新一个数据集：`{code, dataset}` |
| `GET` | `/api/cninfo/status` | 限流诊断与本地计数：公司、公告、互动易、公司资料、数据中心、PDF 缓存 |
| `GET` | `/api/export/cninfo-announcements` | 按公告筛选导出 CSV |
| `GET` | `/api/export/cninfo-irm` | 按互动易筛选导出 CSV |
| `POST` | `/api/cninfo/tasks` | 创建每日同步任务：`{code, dataset?: announcements\|irm\|profile\|datacenter, datacenter_dataset?, from?, to?, keyword?, schedule_kind?, schedule_expr?, enabled?, max_pages?}`；默认 18:30 |

审计：同步、创建任务、数据中心刷新分别写 `cninfo.sync`、`cninfo.irm.sync`、`cninfo.task.create`、
`cninfo.datacenter.sync` 与 `cninfo.collect`。不记录密钥或响应正文。

## 调度与采集

`POST /api/cninfo/tasks` 创建的任务 dataset 为以下之一：

| dataset | 说明 |
| --- | --- |
| `cninfo.announcements` | 按股票分页同步公告，默认 `page_size=30`、`max_pages=5` |
| `cninfo.irm` | 按股票分页同步互动易问答 |
| `cninfo.profile` | 刷新公司资料（1 次运行，`Refresh` 模式） |
| `cninfo.datacenter` | 刷新单个数据中心数据集，参数 `datacenter_dataset` 必填或默认 `company_info` |

采集执行沿用任务暂停/取消语义：公告与互动易在页间检查暂停/取消并保留已落库页；公司资料与数据中心为单次请求。
每页/每次写入后更新 `dataset_state` 并写审计；失败不会写成功水位。

## 限流与设置

巨潮公告、互动易、公司资料、数据中心与 PDF 共用同一个 `CninfoClient` 限流器（`NewsRateControl`），
默认间隔 5 秒、抖动 20%、最多 1 次重试、失败冷却 30 分钟；冷却期内不再请求，接口返回 `429 cninfo_cooldown`。
上游响应过大或非 JSON（含风控 HTML）返回 `502 cninfo_upstream_error` / `cninfo_response_too_large`，
非法参数返回 `400 invalid_cninfo_request`。

| 键 | 默认 | 范围 | 作用 |
| --- | --- | --- | --- |
| `cninfo.min_interval_ms` | 5000 | 800–60000 | 相邻巨潮请求最小间隔（毫秒） |
| `cninfo.jitter_percent` | 20 | 0–50 | 在最小间隔上增加的随机抖动百分比 |
| `cninfo.max_retries` | 1 | 0–5 | 超时/连接失败/5xx 最大重试次数 |
| `cninfo.retry_base_delay_ms` | 5000 | 100–60000 | 指数退避基础延迟（毫秒） |
| `cninfo.cooldown_seconds` | 1800 | 30–7200 | 403/429/重试耗尽后的冷却秒数 |
| `cninfo.timeout_ms` | 15000 | 1000–60000 | 公告/互动易/数据中心单次请求超时（毫秒） |
| `cninfo.pdf_timeout_ms` | 30000 | 1000–120000 | PDF 下载超时（毫秒） |
| `cninfo.proxy` | 空 | ≤512 字符 | 可选 HTTP(S) 代理地址 |
| `cninfo.daily_request_budget` | 200 | 1–10000 | 每日请求预算（状态展示/调度参考） |
| `cninfo.max_pages_per_query` | 5 | 1–20 | 单次同步默认最大页数 |

## 数据表（schema v34/v35 引入，当前库 schema v40）

- `cninfo_companies`：公司目录（代码、名称、拼音、分类、`org_id`、交易所列、退市标记）。
- `cninfo_announcements`：公告元数据与官方 URL，`announcement_id` 主键；重复观察只更新 `last_seen_at`/`run_id`。
- `cninfo_document_cache`：按需 PDF 字节缓存，受条数/总字节/单文件大小限制。
- `cninfo_irm_questions`：互动易问答，`question_id` 主键，含是否回复与提问/回复时间。
- `cninfo_company_profiles`：公司资料投影与原始介绍 JSON。
- `cninfo_datacenter_records`：按 `(code, dataset, record_key)` 保存原始记录 JSON。
- `cninfo_datacenter_sync`：每个 `(code, dataset)` 的最近抓取时间与条数。

`schema v36` 起本分支继续追加了 F10 个股扩展（v37–v39）与板块中心（v40）表；巨潮相关表结构未再变更，
巨潮限流器与 F10 个股/新闻采集相互独立。

## 边界

- 巨潮/互动易接口是未公开文档的公网 HTTPS 接口，可能限流、改版或返回风控 HTML；控制台按错误码提示，不静默伪造数据。
- 公司目录以巨潮返回为准；互动易查询需要目录中的 `org_id`，不会猜测或遍历其他股票。
- 数据中心保留上游原始字段名与 JSON 结构，前端按已知字段给出中文标签，未知字段仍原样展示。
- PDF 仅按需缓存，不做全量预下载；清理缓存后再次打开会重新请求上游。
- 所有数据只读展示与导出，不接入下单、交易或规则修改。
