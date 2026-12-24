# 交易决策台（P0 规则 + P1 本地研判 + P2 回放与简报 + P3 本地问答/提醒/纸面组合 + T1 网关汇总/自动调度/历史回填/本地导入）

`#/decision` 是控制台的决策页。它把已落库的市场日事实交给确定性规则引擎，输出相位、
方向、位置、象限、D38 方向否决、硬门检查与允许/禁止动作；P1 Phase A 把这些规则输出
整理为追加式本地离线解释稿（含声明、引用与校验结果）；P2 Phase A 在历史页提供 D40
纸面回放（事前登记、确定性重算、双模式/双基准与覆盖审计），Phase B 提供本地确定性
盘后/盘前简报、回放 JSON/CSV 导出与可选定时生成；P3 Phase A 在今日页提供本地受限
只读问答（固定意图、规则/决策引用，不是自由对话），Phase B 提供本地规则事件提醒
（只读派生事件 + 可选浏览器通知），Phase C 提供本地手工纸面仓位与当日规则 action cap 的
对照检查；数据页支持收盘后从本地网关手动/定时汇总最新交易日 T1 市场日事实与
`sh000001` 指数日线、按区间回填历史交易日、以及把显式提供的 JSON 以本地文件导入，
并在写库时记录审计。默认全部本地确定性、不调用外部模型；可选的 OpenAI 兼容 LLM 增强
（`decision.llm.enabled`，默认关闭）只用于研判稿与只读问答，API Key 仅从
`ETDX_LLM_API_KEY` 读取，不写入数据库或日志。今日/研判/简报另支持按决策日只读关联本地已落库的
个股 F10 typed/raw 事实（`GET /api/decision/stocks/{code}` 与 `/diagnostics`，以及 `include_stock`/
`stock_codes` 上下文），不触网、不写库、不改变规则/门控/订单/纸面。当前仍**没有**远程推送/Webhook、
行情下单或任何自动交易能力。

## 边界

- **规则先算，Agent 只能解释**：P0 的确定性规则是唯一判定来源。P1 研判层只读取规则
  输出与证据，做研究、解释、反方复核与清单，不能写事实/参数/规则、不能越过硬门、
  不能给出下单动作，也没有执行/下单路由。
- **决策只读、研判/回放追加写、纸面组合本地草稿**：`GET /api/decision/*` 只读（含
  `/api/decision/news` 新闻/电报上下文、`/api/decision/alerts` 规则事件提醒与
  `/api/decision/paper` 纸面组合查询，以及 `/api/decision/stocks/{code}` 与
  `/api/decision/stocks/{code}/diagnostics` 只读个股事实/诊断）；
  `POST /api/decision/ask` 虽然使用 POST 请求体，但只读取规则目录/决策结果，不写库、不写审计；
  `POST /api/decision/research` 只向 `research_*` 表追加运行包，`POST /api/decision/replay`
  只向 `decision_replays` 追加回放登记与结果，`POST /api/decision/briefs` 只向
  `decision_briefs` 追加简报并在新建时写一条 `audit_log`。纸面组合的
  `POST/PUT/DELETE /api/decision/paper/positions*` 只写本地草稿表 `decision_paper_positions`
  与 `decision.paper.position.*` 审计；`POST /api/decision/facts/sync`（仅交易日 15:05
  Asia/Shanghai 后或非交易时段）、`POST /api/decision/facts/backfill`（仅上海今天之前的历史日期）
  与 `POST /api/decision/facts/import` 是三条显式 T1 数据写入接口；开启自动汇总后调度器也只在上述
  门控下写同一事实表/指数日线。
  它们只写 `market_daily_fact`、`sh000001` 日线（`kline_bars`）与一条 `decision.fact.sync` /
  `decision.fact.backfill` / `decision.fact.import` 审计：网关汇总把缺失/不完整字段留空并返回诊断，
  历史回填对无法可靠重建的 `big_loss_count` 恒留空并报告诊断，导入不推导或补造字段；
  回放、研判与简报没有更新/删除接口；以上都不改 `settings`、规则参数、门控或采集任务。
- **本地确定性优先，外部模型显式可选**：默认研判 provider 是 `local_explainer`，完全确定性、
  不联网、不调用外部模型；响应显式返回 `external_model:false`。可选 provider
  `openai_compatible` 仅在 `decision.llm.enabled=true` 且配置完成时可用，调用 OpenAI 兼容
  `/chat/completions`，模型输出仍须通过同一引用与政策校验；未启用时返回 `400 llm_disabled`，
  未知 provider 返回 `400 research_provider_unavailable`。D40 回放仍只在本地用同一规则引擎与历史可用数据重算。
- **不造数据**：缺失字段保持 `NULL`，规则按 UNKNOWN/skipped 处理；不使用校准 CSV 或模拟值。
- **无执行**：P0–P3 均不接券商或交易接口。
- **个股只读事实隔离**：个股上下文与版本化诊断层只读取本地已落库 typed/raw 行并按决策日本地过滤；
  缺失保持 missing/UNKNOWN、仅原始行标 `raw_only`、不补值不猜测字段/单位；诊断规则 `S-D-01~S-D-07`
  固定 `diagnostic_only:true`、`affects_rules/gates/orders/paper:false`，不参与 P0 动作许可、门控、
  摘要、回放或纸面，也不调用外部模型或访问上游。

## 页面结构

- 路由：`#/decision`，六个 Tab：`今日 / 研判 / 历史 / 组合 / 规则 / 数据`。
- Tab 同步到 URL：`#/decision?tab=research|history|paper|rules|data`；指定交易日：`#/decision?date=2026-04-02`。
  在历史中点「查看当日」会带上 `date` 跳回今日；研判、组合与今日共享同一 `date`。
- **今日**：交易日选择（默认最新已落库事实）、只读问答（默认本地固定意图，支持日期/
  规则编号/决策/Veto/缺口/硬门与个股固定意图；可勾选「使用外部模型」在设置启用后调用 OpenAI 兼容接口，
  外部模型可另勾选「附本地个股事实」并填最多 3 个代码）、状态链（相位/方向/位置/象限/Veto/动作流）、
  本地规则提醒（只读派生事件、严重/提醒/事件计数、可选浏览器通知）、允许与禁止动作、
  阶段与预算、三条轴、硬门检查、描述层提示、证据与事实抽屉；下方附「个股只读事实」面板
  （输入 6 位代码并显式提交后查询，按决策日只读展示分区状态、provenance、raw_sections 与 S-D-01~07 诊断，
  无自动轮询）。
- **研判**：选择交易日并点击「生成研判稿」，调用 `POST /api/decision/research` 生成
  解释稿（默认本地离线；勾选「使用外部模型」且设置已启用时调用 OpenAI 兼容接口，可另勾选
  「研判附本地个股事实」并填最多 3 个代码）；展示历史研判列表、当前报告标题/摘要/正文、逐条声明与判定徽标、
  引用标签（规则/硬门/字段/跳过/人工红线/新闻/市场/个股）、步骤轨迹与工具调用轨迹；页内按实际 provider
  标注是否调用外部模型。无数据或未到可用时间时显示接口错误，不显示伪造报告。下方附
  **本地确定性简报**（外部模型可勾选「简报附本地个股事实」，定时自动简报默认不含个股上下文）：
  手动生成盘后复盘/盘前简报、查看正文，并可开关自动复盤/盘前定时生成与选择整点时间；
  研判页与简报面板中的个股事实面板同样只在显式提交后查询、按所选决策日过滤。
- **历史**：按日期区间查询，默认最近 30 条，最新在前；展示相位/band/cap、方向·位置、
  象限、Veto、允许动作、硬门状态与跳过计数；未到可用时间的交易日不会列出并单独计数。
  下方附 **D40 纸面回放**：填写起止日期（可选）与必填事前登记后运行，左侧为追加式回放
  历史，右侧展示双模式/双基准三件套、分年指标、覆盖/触发统计与口径说明，并提供
  “导出 JSON / 导出 CSV”链接。
- **组合**：本地手工纸面仓位（代码/名称/题材/权重/备注）按交易日增删改查；展示当日规则
  上下文（阶段/方向/位置/象限/Veto/允许与禁止动作/action cap）与纸面组合检查（总权重、
  规则 cap、`over_cap` / `single_stock_cap_exceeded` / `cap_unknown` 提醒、超限说明）；
  明确标注仅为本地草稿，不改规则、不接券商、不下单。
- **规则**：展示规则版本、编译参数、规则目录（生效/描述层/挂起/未启用）、阶段预算表、
  禁用 band（`B3/B4/B5`）、`hi3` 描述标签、人工红线与未启用项。
- **数据**：展示 `market_daily_fact` 与上证指数日线的就绪情况、缺失核心字段、待接入项和
  P0 字段口径表；提供「网关汇总 T1 事实」面板（开关自动盘后汇总与时间、收盘后从本地网关汇总
  最新交易日，展示输入样本、缺失核心字段与诊断）、「历史回填 T1 事实」面板（起止日期、默认
  跳过已有事实、逐日状态/诊断）和「本地导入 T1 事实 JSON」面板（粘贴或选择 JSON 文件，导入事实与
  `sh000001` 日线，显示新增/更新、缺失核心字段和当日不可用提示），另有「T2–T4 分层事实」
  面板（正式 v1 列集：题材/个股涨停/百日新高板块，个股可选 `theme_code`；本地 JSON 显式导入与按日期
  只读展示）与「T2–T4 规则诊断」面板（按日期只读展示 R-L/R-T/R-S-01~02 正式诊断 v1 状态、证据与缺失输入，
  R-S-03~07 未纳入 v1 而未启用，明确标注仅诊断、不接入动作许可），并可跳转采集/我的数据；不自动猜测或补造数据。

## 输入事实

### `market_daily_fact`（schema v15）

每个交易日一行，主键 `trade_date`（`YYYY-MM-DD`）。所有数值可空，缺失不补零：

| 字段 | 单位 | 说明 |
| --- | --- | --- |
| `up_count` / `down_count` | 家 | 上涨/下跌家数；广度提示与 R-M-04 亏钱效应泛滥判定 |
| `limit_up_count` / `limit_down_count` | 家 | 涨停/跌停家数；冰点候选 `≤30`、`zt>30` 与 `dt>zt` |
| `broken_count` / `broken_rate` | 家 / 百分点 [0,100] | 炸板家数与炸板率；`H-HEAT-01 > 45` 为硬门 |
| `promotion_1to2` / `promotion_2to3` | 比例 [0,1] | 晋级率；`promotion_2to3 == 0` 仅作描述提示 |
| `prev_limit_premium` / `prev_lianban_premium` | 百分点（±%） | 昨日涨停/连板溢价，用于 R-E-01 |
| `max_ladder_height` | 板 | 最高板高度；位置轴与 M4 `hi60` 的分子 |
| `big_loss_count` | 家 | 大面家数；较前一日下降视为收敛 |
| `heat_synthetic` | 分 [0,100] | 热度合成，当前仅展示 |
| `turnover_wan_yi` | 万亿 | 成交额；冰点确认要求当日 > 前 5 日均值 |
| `index_pct` | 百分点 | 上证涨跌幅，当前仅展示/校验 |
| `data_version` | 文本 | 事实数据版本，进入摘要与响应 |
| `source_run_ids` | 文本（可空） | 来源采集运行 |
| `available_at` | UTC ISO-8601 | 事实可用时间；必须不晚于交易日 `15:00 Asia/Shanghai`（`07:00Z`） |
| `captured_at` | UTC ISO-8601 | 落库/抓取时间 |

### 指数上下文

`R-M-03`、`R-M-04`、`R-M-05` 的指数分支读取 `kline_bars` 中
`code='sh000001'`、`period='day'`、`adjust='none'` 的日线 `low`/`close`，按交易日取值。
该表没有 `available_at`，按交易日收盘后可用处理。缺少指数日线时：

- `R-M-05` 的「修复→冰点（收盘 < KP）」与冰点确认三条件的分支跳过，原因记入 `skipped`；
- `R-M-04` 为 `skipped`，**不默认通过**；
- 动作合成遇到任何 skipped 硬门只保留 `持有/卖出`，不新增风险。

## 确定性规则（P0 已编码）

所有阈值集中在 `RuleParams::default()`，版本常量为
`rules-2026-12-20.1` / `params-2026-12-20.1`；改阈值必须同时升级两处版本。

| 规则 | 口径 |
| --- | --- |
| `R-E-01` 方向 | 需前一交易日与当日数据。`s_prem = prev_limit_premium > 0`，`s_lprem = prev_lianban_premium > 0`，`s_dd = big_loss_count(t-1) > big_loss_count(t)`；`s_prem+s_lprem+s_dd >= 2` → 赚钱（PROFIT），否则亏钱（LOSS）。首个交易日或任一输入缺失 → UNKNOWN。 |
| `R-E-02` 位置 | 锚点 = 最近冰点候选日（`limit_up_count <= 30`，含当日）；`pos_h = max_ladder_height(t) / max(max_ladder_height(anchor..t))`；`>=0.8` → 高位，否则低位；无锚点、高度缺失或峰值 ≤0 且当前高度不可用 → UNKNOWN。 |
| `R-E-03` 象限 | 方向 × 位置 → 低位赚钱 / 高位赚钱 / 高位亏钱 / 低位亏钱；任一轴 UNKNOWN → UNKNOWN。 |
| `R-E-04` 约束合成 / D38 Veto | D38：方向=亏钱且 `prev_limit_premium < 0` 且 `big_loss_count(t) >= big_loss_count(t-1)` → 强否决 `{新增,加仓,补仓,接力,持有}`（清仓）；其余亏钱 → 半否决 `{新增,加仓,补仓,接力}`（可持有）；赚钱 → 空；方向 UNKNOWN → 不生成 veto。`卖出` 永不被 veto。 |
| `R-E-05` 切换留痕 | 记录前一日相位/象限/veto 与 phase/direction/position/quadrant/veto 变化，填入 `transition.axis_flip_evidence`。 |
| `R-M-03` 冰点簇/KP | 候选日 `limit_up_count <= 30`；相邻候选日间隔 `<=3` 个交易日归同一簇；KP = 簇内指数 `low` 最小值。当前簇只由截至当日已出现的候选日计算；用于 `R-M-04` 的已完成簇要求最后候选日距今 `>=4` 个交易日，避免未来函数。 |
| `R-M-04` 指数走弱锁 | 用严格已完成簇 KP：指数连续 2 日收盘 `< KP` 且（`down/(up+down) >= 0.8` 或 `limit_down > limit_up`）触发锁定；锁定持续到收盘 `>= KP` 且亏钱效应不再泛滥（即日解除，现实需人工确认）。锁定期间 `cap=0`，仅保留 `卖出`。缺 KP/指数日线/家数 → `skipped`。 |
| `R-M-05` M4 状态机 | 状态只在 `{PRE, 冰点, 修复, 发酵, 退潮}`。`hi60 = max_ladder_height / max(max_ladder_height 最近60日) >= 0.8`。转移：`PRE→冰点`（候选）；`冰点→修复`（非候选且 `方向UP ∧ zt>30` 或冰点确认三条件成立）；`修复→冰点`（候选或 `方向DOWN ∧ 收盘<KP`）；`修复→发酵`（当日与前一交易日都 `hi60 ∧ 方向UP`）；`发酵→退潮`（方向 DOWN）；`退潮→修复`（当日与前一交易日都 `方向UP ∧ 低位赚钱`）。`高潮/分歧` 不是阶段；`B3/B4/B5` 不启用；`hi3` 仅描述标签。 |
| `R-M-05` 冰点确认三条件 | 非候选日、`index_low >= KP`、当日成交额 > 前 5 日均值、`prev_limit_premium > 0` 且 `index_close > 前一日 index_close`（前 5 日均值样本不足记 skipped）。 |
| `H-HEAT-01` | 硬门：`broken_rate > 45` 触发，仅保留风险降低动作（`卖出`）；`<=45` 通过；缺失 → `skipped`。 |
| `H-HEAT-02` / `H-HEAT-03` | **描述层提示**：`promotion_2to3 == 0` / `(up/(up+down)) < 0.2`。只展示，不作硬门、不改变动作许可（D35）。 |
| `R-E-06` | 挂起（D39 后 M4 无分歧阶段）。 |
| `R-M-01` / `R-M-02` | 未启用：环境状态、五步子相位仅保留为文档描述，当前 band 只查 M4 相位表。 |
| 三红线 | 退潮期、连板断层、题材一日游未编码为判定式，规则页标记「人工核对」，不伪造通过/告警。 |

### 阶段 band 与动作

- 相位固定映射：`PRE → 约束 UNKNOWN（只减不增）`；`冰点 → B0 冻结 cap 0`；
  `修复 → B1 试错 cap 3`；`发酵 → B2 确认 cap 5`；`退潮 → B6 切换 cap 1`。
- P0 阶段原始 allow（合取前）：
  - `PRE`：空（UNKNOWN，不给出许可）
  - `冰点`：`卖出`
  - `修复`：`新增 / 持有 / 卖出`
  - `发酵`：`新增 / 加仓 / 补仓 / 接力 / 持有 / 卖出`
  - `退潮`：`新增 / 持有 / 卖出`
- 合取顺序：阶段 allow → 象限 UNKNOWN 时剔除 `新增/加仓/补仓/接力`（只减不增）→
  剔除方向 veto → `H-HEAT-01` 或 `R-M-04` 触发时仅保留 `卖出` → 任一硬门 `skipped` 时
  仅保留 `持有/卖出`。`R-M-04` 触发时 `cap=0`。
- 约束合成是**保守收窄**：任何 veto/硬门都不会扩大许可；`卖出` 不被方向 veto 否决。
- 单票 30%、单票连板 20%、持仓 3–5 只、同题材不叠加目前只是响应/页面展示常量，尚未接入仓位计算。
- API 字段名为 `cap_pct`，数值沿用 B 表“成”单位（1 成 = 10%）：例如 B1=3 表示 3 成（30%）。
  页面/研判稿按“3 成（30%）”展示；D40 回放仓位公式 `cap/10` 即 3/10=0.30。

> **P0 实现口径说明**：上述阶段原始 allow 与「硬门 skipped 只保留持有/卖出」是控制台在文档
> 未给出完整阶段 allow 表时的保守实现，已写在规则页与本文档，便于审阅调整；它们不影响
> D38/H-HEAT/D39 已定公式。

## 研判层（P1 Phase A：本地离线解释稿）

研判层独立于规则与事实，只追加记录本次解释过程与产物（schema v16）：

| 表 | 作用 |
| --- | --- |
| `research_runs` | 一次研判运行：`trade_date`、`decision_digest`、`facts_digest`、规则/参数版本、`provider`、`status`、可选 `idempotency_key`（UNIQUE）、`error`、时间戳 |
| `research_steps` | 运行步骤轨迹（序号、`kind`、状态、摘要） |
| `research_reports` | 报告正文：`title` / `summary` / `body` / `disclaimer`，不设推荐、目标价、止损或下单字段 |
| `research_claims` | 逐条声明：`claim_type` 仅 `observation / rule_explanation / counter_review / checklist`，`citations_json`，`verdict` 仅 `supported / unsupported / unchecked` |
| `research_tool_calls` | 只读工具轨迹：工具名、参数 JSON、结果摘要、状态与错误 |

运行包（run + steps + report + claims + tool_calls）在单个 SQLite 事务中写入；
`research_runs.idempotency_key` 唯一，重放同一键返回已有运行并把 `reused` 置为 `true`，
不新增记录也不重复写审计。表间以外键 `ON DELETE CASCADE` 关联运行，但当前没有删除接口。

### 本地离线解释器与校验

- `local_explainer` 读取与 `/api/decision/day` 完全相同的确定性 `RuleDecision`，生成
  标题/摘要/正文/免责声明、步骤与工具轨迹（`decision.read` / `facts.snapshot`），
  以及观察、规则解释、反方复核（证据缺口/skipped/缺失字段）、人工核对清单等声明。
- 每条声明必须给出非空引用，引用语法限定为：`rule:<id>`、`gate:<id>`、`hint:<id>`、
  `skipped:<id>`、`field:<fact_key>`、`manual:red_lines`（多角色研判另允许本地历史研判记忆
  `research:<run_id>` 与跨交易日相似规则情境 `regime:<trade_date>`，仅限本次已载入的历史运行/情境；
  可选本地上下文另允许 `news:<id>`、`market:<key>` 与个股事实 `stock:<code>:<section>:<key>`，
  仅限本次实际载入且已产生 citation 的条目，缺失/仅原始行不产生引用）；引用必须能在本次决策/事实快照
  或已载入上下文/记忆中解析。
- 策略校验拒绝建议/指令式措辞（如“建议买入/卖出/加仓/减仓/清仓”“推荐买入/卖出”
  “目标价”“止损”“止盈”“下单”“委托买入/卖出”“必涨”“稳赚”）。引用缺失、引用不可解析
  或命中禁用措辞的声明记为 `unsupported`；合法声明记为 `supported`。
- 免责声明固定为：仅解释确定性规则输出与证据缺口，不修改规则/参数/门控/事实，
  不构成投资建议，不提供下单指令。
### 可选外部模型 provider（`openai_compatible`）

- 默认关闭；在「设置 → LLM 增强」配置 `decision.llm.base_url`、`decision.llm.model`、
  超时/输出长度/最小请求间隔/重试/代理、每日调用/token 上限、失败冷却、上下文长度与新闻条数，
  并开启 `decision.llm.enabled`。默认参数按推理/多角色模型调整：`decision.llm.max_tokens` 默认
  `8192`（范围 128–16384），`decision.llm.timeout_ms` 默认 `120000`，`decision.llm.daily_token_limit`
  默认 `1000000`。推理型模型会先消耗 `reasoning` 输出 token，多角色团队还会叠加较长角色提示词；
  额度过低会导致正式 JSON 被截断并返回 `llm_invalid_response`（仅返回 `reasoning_content` 未形成
  最终 `content` 时也会给出可操作错误），超时/额度错误会提示调整对应设置。API Key 只从 `ETDX_LLM_API_KEY` 读取（必填；本地无鉴权端点可填
  任意非空占位值），`base_url`/`model` 也可由 `ETDX_LLM_BASE_URL`/`ETDX_LLM_MODEL` 作为空设置的回退；
  密钥不会写入 SQLite、日志或 API 响应；控制台不会自动读取 `.env`，需由系统环境或启动脚本注入。
- 调用 OpenAI 兼容 `/chat/completions`，复用 F10 传输的 TLS/DNS/代理/超时栈；每次调用前按
  `decision.llm.min_interval_ms` 限流，仅对 429/5xx/超时/连接失败重试（最多
  `decision.llm.max_retries`，默认 1），鉴权/参数错误不重试。
- 统一 `LlmService` 负责限流、冷却与预算：按 `Asia/Shanghai` 自然日统计调用次数与 token 用量，
  超过 `decision.llm.daily_call_limit`/`daily_token_limit` 返回 `429 llm_daily_limit`；429/5xx/
  超时/连接失败后进入 `decision.llm.cooldown_seconds` 冷却，期间返回 `429 llm_cooldown`。
  每次实际出站调用写入 schema v24 `llm_call_log`（仅 task/provider/model/prompt_version/status/
  error_code/token/耗时/时间，不保存提示词、密钥或响应正文）。
- 模型只收到本地确定性决策上下文与本地解释稿；返回 JSON 中的声明仍逐条经过
  `validate_claim` 的引用与政策校验，未通过者剔除正文，全部未通过则拒绝落库；
  模型返回未知或缺失的 `claim_type` 时按 `observation` 展示处理，不跳过引用/政策校验；
  `research_runs.provider` 记为 `openai_compatible`，工具轨迹增加 `llm.chat`（不记录密钥）。
- **本地上下文融合**（可选，需外部模型 provider）：`include_news` 只读取已落库的本地新闻
  （`decision.llm.news_max_items` 条，按决策交易日），`include_market` 只读取市场雷达短缓存中
  已存在的数据，`include_stock` + `stock_codes`（最多 3 个代码）只读取决策日可用的本地个股
  事实（按业务日期与抓取日期均不晚于决策交易日过滤），**不触发任何新的上游请求**。上下文总长度受
  `decision.llm.context_max_chars` 限制（个股项与新闻/市场上下文共享预算，每区最多 6 条、
  单条最多 240 字），超限返回 `400 llm_context_too_large`；本地 provider 请求上下文返回
  `400 llm_context_requires_external`。新闻/市场缓存/个股事实以不可信数据围栏提示模型，
  仅允许以 `news:<id>` / `market:<key>` / `stock:<code>:<section>:<key>` 命名空间引用；
  缺失与仅原始行只显示状态、不产生 citation、不补值也不猜测字段/单位/标签。
- **研判模式**：`mode` 支持 `explain`（默认）、`digest`（摘要）与 `team`（多角色研判）；
  三种模式均保留引用/政策校验。
- **多角色研判（`mode:"team"`，借鉴 TradingAgents 角色分工）**：固定使用外部模型 provider，
  按「市场基本面分析员 → 新闻/舆情分析员 → 多方研究员 → 反方/风险研究员 → 保守风险评审员 →
  进取风险评审员 → 研判经理」执行 7 次隔离上下文的模型调用；每轮输出都必须使用同一
  `valid_citations` 白名单并通过引用/政策校验，未通过声明不进入下一轮可见观点与最终稿；
  研判经理最终稿至少需 1 条 supported 声明，否则返回 `422 llm_policy_rejected`。
  市场基本面分析员仅分析已落库市场日事实/规则/本地上下文；未载入本地个股事实时必须明确
  记录缺口，不得编造公司财务、估值或盈利预测数据；新闻/舆情分析员仅使用已载入的本地
  新闻/市场缓存/个股资讯上下文，未接入社交媒体数据源，无上下文时必须记录证据缺口，
  不得编造新闻或社媒数据，缺失或仅原始行不得补值。
  独立风险辩论阶段由保守风险评审员先复核前序观点，进取风险评审员在规则边界内回应，
  不得放宽硬门或输出交易建议/目标价/止损止盈/仓位/下单指令；交易员/组合经理执行角色
  按项目只读边界不启用，经理仅做研判综合，不产生任何交易或委托动作。
  过程稿与最终稿追加到同一 `research_*` 运行包：`steps` 记录 `fundamentals_review`/
  `sentiment_review`/`bull_research`/`bear_research`/`risk_safe_review`/`risk_risky_review`/
  `manager_synthesis`，`tool_calls` 增加 `llm.team.fundamentals|sentiment|bull|bear|risk_safe|risk_risky|manager`
  （不记录提示词或密钥），正文保留已校验的多角色观点摘要与校验剔除计数。该流程仍只解释
  确定性规则输出，不预测行情、不生成交易指令、不改事实/规则/参数/门控；7 次调用均受同一
  限流、冷却、每日预算与 `llm_call_log` 元数据日志约束；`mode:"team"` 支持流式预览，
  前六个角色按步骤推送 `role` 进度事件，经理角色使用 SSE `delta` 增量。
- **多角色研判记忆与反思（只读本地历史）**：`mode:"team"` 会读取同一交易日最近最多 2 次成功的
  历史研判运行（`research_runs`/`research_reports`/`research_claims`，每篇最多 3 条 supported 声明），
  并基于本地市场日事实与规则引擎重算历史交易日，选取最多 2 个相位/方向/象限/Veto 层级均相同的
  跨交易日相似规则情境（`regime:<date>`）。若本地存在对应日期之后的 `sh000001` 日线，
  则附带后续 1 日/3 日涨跌幅作为结果反思（不可用则标记不可用；不使用未来数据、不访问外部接口）。
  记忆正文有明确围栏与 3000 字符上限，仅作为对照数据而非新事实/预测/指令；仅记忆中的历史运行
  `research:<id>` 与相似规则情境 `regime:<date>` 加入本轮引用白名单。运行包 `steps` 固定增加
  `memory_reflect`（`succeeded`/`partial`），有记忆或情境时 `tool_calls` 增加 `memory.read`。
  单角色 `explain`/`digest`（含其流式预览）不读取该记忆；`mode:"team"` 的普通/流式/对比路径均读取该记忆。
- **本地/外部对比**：`POST /api/decision/research/compare` 对同一决策同时生成本地与外部草稿并返回
  声明/引用差异（`diff.shared_citations`/`local_only_citations`/`external_only_citations` 等），
  只在本次请求内返回、不写 `research_*` 或审计；外部调用仍计入预算/冷却并写元数据日志。
- **流式预览**：`POST /api/decision/research/stream` 仅支持外部模型 provider，返回
  `text/event-stream`，支持 `mode` 为 `explain`、`digest` 或 `team`。`meta` 事件给出交易日/
  模式/模型/提示词版本与边界（team 额外包含 `roles` 数组）；`delta` 事件是
  **未校验的实时草稿**，仅用于显示生成进度，不得作为结论或落库（team 模式仅经理角色调用
  使用 SSE，`delta` 为经理稿增量）；team 模式还会推送 `role` 事件：
  `{phase:"started"|"finished", role, task, supported?, rejected?, result_digest?}`；
  `done` 事件返回与普通研判相同结构的已校验草稿（`draft`/`context`/`policy.persisted:false`），
  `error` 事件携带 LLM 错误码。请求本身在开始 SSE 前校验设置、决策数据与上下文；流式调用仍受
  限流、冷却、每日预算与元数据日志约束（team 为 7 次调用，前 6 次普通 JSON、经理 1 次 SSE），
  连接关闭即取消后续/当前上游流，不写 `research_*` 或审计。
- **错误码**：`llm_disabled`、`llm_not_configured`、`llm_invalid_config`、`llm_cooldown`、
  `llm_rate_limited`、`llm_daily_limit`、`llm_timeout`、`llm_upstream_error`、
  `llm_invalid_response`、`llm_policy_rejected`、`llm_context_requires_external`、
  `llm_context_too_large`、`llm_cancelled`（流式连接关闭/取消，不触发冷却）。
- 仍遵守同一追加式运行包边界，不能通过接口修改规则、事实、参数、门控或下单。

## 纸面回放（P2 Phase A：D40）

纸面回放是独立的历史自洽性检验/研究工具，不写规则事实、不代表策略收益证明。

### `decision_replays`（schema v17）

追加式表，主键 `id`；字段：`from_date` / `to_date`（实际决策窗口）、`pre_registration`
（事前登记）、`rule_version`、`param_version`、`result_json`（完整聚合结果）、`created_at`。
没有更新/删除接口；新建时同时写一条 `decision.replay.create` 审计。

### D40 口径

- **事前登记**：`POST` 必须填写 `pre_registration`（trim 后非空、≤2000 字），用于固定本次
  “预期看到什么、什么算异常”，禁止看完结果再换基准/窗口。
- **防未来函数**：每个目标交易日只用 `trade_date <= 目标日` 且 `available_at <= 当日
  07:00Z` 的事实，以及 `trade_date <= 目标日` 的指数日线；目标事实未到可用时间时跳过并计入
  `unavailable`。目标日决策固定后，才拼接下一交易日指数收盘计算 T+1 收益。
- **收益口径**：上证指数（`sh000001`）close-to-close，day i 收盘状态 → 下一交易日收益
  （T+1）；不计成本、滑点、选股。
- **双模式（分开报，不混算）**：
  - `cap_tenth`：仓位 = 阶段 `cap/10`（B 表单位为成；B1=3 → 0.30）；
  - `overlay`：暴露 1.0；方向 veto 激活或 `R-M-04` 指数走弱锁触发时归零（0.0）。
- **双基准**：`empty`（空仓 0%）与 `index_hold`（上证指数 100% 持有）。
- **指标三件套**：累计收益（复合）、最大回撤（收盘净值峰谷，负值）、夏普≈
  （日收益均值 / 样本标准差(n−1) × √242，rf=0）；附分年（按决策日年份分组）、平均暴露、
  空仓日数。样本不足 2 天或标准差为 0 时夏普为 `null`。
- **主报审计**：`counts`（区间事实、决策日、有收益日、未到可用时间、缺失指数、无下一交易日）与
  `summary` 触发频率/覆盖统计：相位分布、象限分布、Veto 分档、Flow、硬门状态、描述提示、
  允许动作日覆盖、跳过规则计数、数据状态、相位×象限矩阵、切换留痕变化日、Veto 激活日、
  动作收窄原因日。
- **正式导出**：`GET /api/decision/replay/{id}/export?format=json|csv`；JSON 保留完整登记与结果，
  CSV 导出双基准/双模式整体与分年指标（`section,scope,year,days,...`，UTF-8 BOM + CRLF）。
- **固定措辞**：页面与结果固定展示“纸面回放 / 自洽性检验，不构成策略收益证明”，
  `disclaimer` 固定写明 D40：不以跑赢指数作为接受标准、不承诺均值 alpha、P1/P2 代理差异
  不构成规则优劣证据。
- **错误**：`pre_registration` 缺失/超长、日期非法、`from > to`、`limit` 越界返回 400；
  事实缺失返回 `404 decision_no_data`；登记不存在返回 `404 decision_replay_not_found`；
  有决策但无可计算 T+1 收益（缺指数日线/无下一交易日）返回 `409 decision_replay_no_returns`。

## 本地确定性简报与可选外部模型增强（P2 Phase B）

简报是本地追加式、可去重的盘后复盤/盘前简报，默认只复述规则输出与证据缺口；配置
`decision.brief.provider=openai_compatible` 或手动勾选外部模型时，可在本地确定性草稿之上
追加经引用/政策校验的模型补充，不改变规则结论。

### `decision_briefs`（schema v18 → v25）

追加式表，主键 `id`；字段：`kind`（仅 `post_close` / `pre_open`）、`brief_date`（简报日期）、
`decision_trade_date`（使用的基准交易日）、`rule_version`、`param_version`、`title`、`body`、
`disclaimer`、`source`、`provider`（`local_deterministic` / `openai_compatible`）、
`citations_json`、`created_at`。schema v25 重建表以加入 `provider`/`citations_json`，并把唯一键
扩展为 `(kind, brief_date, decision_trade_date, rule_version, param_version, provider)`，
使本地与外部简报可共存；同一组合重复生成复用既有记录（HTTP `200`、`reused:true`），不重复追加、
不重复写审计。没有更新/删除接口。

- **盘后复盘**：`brief_date = decision_trade_date`，正文含规则结论、动作与预算、方向 Veto、
  硬门、证据缺口、人工核对与数据状态。
- **盘前简报**：`brief_date = 生成当日（Asia/Shanghai）`，`decision_trade_date` 为最近可用
  基准交易日；正文明确“仅基于基准交易日收盘规则输出，不预测集合竞价与开盘方向”。
- **固定免责声明**：本地确定性规则生成、不调用外部模型、不预测行情、不构成投资建议、
  不提供交易指令；外部模型补充使用单独免责声明，正文不生成建议买入/卖出、目标价、止损或下单动作。
- **手动生成**：`POST /api/decision/briefs` 请求体 `{kind: "post_close"|"pre_open", date?: "YYYY-MM-DD", provider?: "local_deterministic"|"openai_compatible", include_news?: bool, include_market?: bool}`；
  `date` 为基准交易日（默认最新可用事实日），`provider` 缺省读取 `decision.brief.provider`；
  手动外部模型失败直接返回对应 LLM 错误，**不回退**；外部模型可附带只读本地新闻/市场缓存
  （引用 `news:`/`market:`），本地 provider 携带上下文标志返回 `400 llm_context_requires_external`。
  沿用决策的 400/404/409 可用性错误；异步入库前先校验 `kind`。新建返回
  `201 {brief,reused:false,fallback:false}` 并写 `decision.brief.create` 审计（含 `provider`/`fallback`）。
- **定时生成**：调度器每 60 秒检查一次（`Asia/Shanghai` 整点小时后触发）：
  - `decision.brief.post_close_enabled`（默认 `false`）与 `decision.brief.post_close_hour`（0–23，默认 `16`）：
    到达时间后仅当最新事实日等于当日才生成盘后复盘（当日事实未落库时后续检查继续重试）；
  - `decision.brief.pre_open_enabled`（默认 `false`）与 `decision.brief.pre_open_hour`（0–23，默认 `8`）：
    到达时间后在 `00:00–14:59` 内生成盘前简报，基准日取最近可用事实日；
  - `decision.brief.provider` 决定定时生成方式；外部模型未配置、调用失败或校验拒绝时**自动回退**
    本地确定性草稿，并在审计中标记 `fallback:true`；
  - 仅跳过周六/周日，不含交易所节假日历；去重保证重启或重复检查不会重复追加；
  - 定时写入使用 `system` actor 审计 `decision.brief.create`（`trigger:"schedule"`）。
- **导出**：`GET /api/decision/replay/{id}/export?format=json|csv` 返回 `Content-Disposition:
  attachment` 文件；JSON 为完整 `{run,result}`，CSV 为双基准/双模式的整体与分年指标表
  （UTF-8 BOM + CRLF）。非法 `format` 400，记录不存在 404 `decision_replay_not_found`。

## 本地受限只读问答（P3 Phase A，可选外部模型增强）

今日页附带一个**只读问答**面板（`POST /api/decision/ask`）。默认是本地受限问答：
不是 LLM、不是自由聊天，只解析少量固定意图；不调用外部模型、不联网、不写库、不写审计、不下单。
显式勾选「使用外部模型」且设置启用时，可在同一只读边界内调用 `openai_compatible` 回答开放问题。

- **固定意图**：决策摘要（`decision`）、方向 Veto 原因（`veto`）、证据缺口（`gaps`）、
  硬门状态（`gates`）、规则编号解释（`rule`，如 `R-E-04` / `R-M-04` / `H-HEAT-01`）与
  个股事实（`stock`，问题含 6 位股票代码与个股关键词即可，无需 `include_stock`；返回
  `stock_codes`/`as_of_date`/`stock_items`/`missing_sections`/`raw_only_sections` 与带 provenance 的
  `stock:<code>:<section>:<key>` 引用，缺失/仅原始行不补值不产生 citation）。
  其余问题返回 `200` 且 `intent:"unsupported"`、`citations:[]`，明确不猜测。
- **日期优先级**：问题文本中的合法 `YYYY-MM-DD` > 请求体 `date` > 最新可用交易日。日期非法、
  问题为空或超过 500 字返回 `400`；决策可用性沿用 `/api/decision/day` 的 400/404/409。
- **规则解释**：先查规则目录条目；若可读取目标日决策，再附该规则在 gates / skipped /
  hints / evidence 中的当日状态与引用。没有可用决策数据时仍返回规则目录定义，并明确说明
  “未读取到决策状态”，不伪造状态。
- **回答口径**：只复述确定性规则输出与证据缺口；引用 vocabulary 与研判一致
  （`rule:` / `gate:` / `hint:` / `skipped:` / `field:` / `manual:red_lines`）。
  响应包含 `policy:{read_only:true,external_model:false,orders:false,boundary}` 与固定
  `disclaimer`，不使用建议买入/卖出、目标价、止损或下单措辞。
- **只读边界**：不修改 `market_daily_fact`、规则/参数/门控、设置或采集任务，也不产生
  `audit_log` 记录；它只帮助解释既有规则输出，不构成投资建议。
- **可选外部模型**：请求体增加 `provider:"openai_compatible"`（或 `"llm"`）时，仅在
  `decision.llm.enabled=true` 且配置完成时调用模型；模型只收到问题、本地决策上下文、本地回答、
  规则目录及可选本地上下文。返回的 `answer`/`citations` 必须通过引用集与政策校验（禁止建议/
  指令措辞），否则返回 `422 llm_policy_rejected`；响应 `intent:"llm"`、`policy.external_model:true`、
  `provider:"openai_compatible"`。请求可附带 `include_news` / `include_market` / `include_stock`
  与 `stock_codes`，只读取已落库新闻、市场雷达短缓存与决策日可用的本地个股事实（不发起上游请求），
  引用命名空间为 `news:<id>` / `market:<key>` / `stock:<code>:<section>:<key>`；
  本地 provider 携带这些标志（含 `include_stock`）返回 `400 llm_context_requires_external`，上下文超限返回
  `400 llm_context_too_large`。仍不写库/审计、不改规则/门控、不下单。
- **P3 其余项**：纸面组合已在 Phase C 实现（见下）；远程/系统级推送仍未实现。不得因问答
  存在而推断已接入远程推送或交易执行。

## 本地规则提醒（P3 Phase B）

今日页的 **本地规则提醒** 面板由 `GET /api/decision/alerts` 提供，完全只读、由当日确定性
决策与 `transition` 中的前一交易日信息派生；不新增数据表、不写库、不写审计、不调用外部模型。

- **事件类型**：
  - `gate_triggered`（`critical`）：硬门触发（`H-HEAT-01` / `R-M-04`）。
  - `gate_skipped`（`warning`）：硬门 skipped；明确不默认通过。
  - `veto_active`：方向 Veto 激活（强否决 `critical`，半否决 `warning`）；`veto_released`
    （`info`）表示前一交易日有 Veto 而当日为空。
  - `phase_changed` / `quadrant_changed`（`info`）：阶段/象限与前一交易日不同。
  - `stage_unknown`（`warning`）：阶段约束 UNKNOWN（如 PRE）。
  - `data_incomplete`（`warning`）：缺失字段或 `data_status != complete`。
- **排序与计数**：按 `critical → warning → info` 排序；响应 `counts {critical,warning,info,total}`，
  每条事件带 `code` / `severity` / `title` / `body` / 可选 `rule_id` / `citations`。
- **只读边界**：响应带 `policy:{read_only:true,external_model:false,orders:false,
  delivery:"local_page_and_browser_notification",boundary}` 与固定免责声明；事件只复述
  规则输出与缺口，不是交易指令。
- **浏览器通知**：默认关闭；用户点击开启且浏览器授予 `Notification` 权限后，仅在页面打开时
  按 `trade_date:decision_digest` 每个决策摘要最多提示一次（可由本地 `localStorage` 标记
  去重）。权限被拒绝或环境不支持（如部分 WebView）时保留页面内列表并显示不可用状态；
  不包含远程推送、Webhook、邮件或系统托盘。
- **剩余边界**：远程/系统级推送仍未实现；不因提醒存在而推断已接入执行或交易指令。

## 本地纸面组合（P3 Phase C）

「组合」页提供本地手工维护的纸面仓位，只用于人工记录与规则 cap 口径对照，不是真实持仓、
不是策略收益证明，也不接券商或下单。

### `decision_paper_positions`（schema v19）

按交易日隔离的可编辑草稿表，主键 `id`；字段：`trade_date`、`code`（规范化证券代码）、
`name`、`theme`、`weight_pct`（占总资金百分比，>0 且 ≤100）、`note`、`created_at`、
`updated_at`；唯一键 `(trade_date, code)`。没有 `market_daily_fact` 写入，也不参与规则计算。

- **校验**：`code` 走既有证券代码规范化（6 位代码或 `sh`/`sz`/`bj` 前缀）；`name`/`theme`
  ≤64 字、`note` ≤500 字；同一交易日重复代码返回 `409 paper_position_exists`；同一交易日
  所有仓位合计不能超过 100%（400）；单票超过 30% 仅产生展示常量提醒，不阻止保存。
- **规则对照**：`summary` 将总权重与当日确定性 `decision.action.cap_pct`（成 × 10 → %）
  比较，`status` 为 `empty` / `within_cap` / `over_cap` / `cap_unknown`；`cap_unknown` 不默认
  通过，`over_cap` 返回 `over_by_pct` 与 `critical` 检查；单票 >30% 返回
  `single_stock_cap_exceeded` 警告并注明该展示常量尚未接入规则动作许可。
- **API 行为**：`GET /api/decision/paper?date=` 读取当日规则上下文、仓位与摘要；
  `POST/PUT/DELETE /api/decision/paper/positions*` 写入纸面草稿表并分别审计
  `decision.paper.position.create|update|delete`。`GET` 与 `POST` 校验当日决策可用性；
  仓位不存在 `404 paper_position_not_found`。响应 `policy:{paper_only:true,affects_rules:false,
  external_model:false,orders:false,boundary}` 与固定 `disclaimer`。
- **边界**：纸面仓位不会改变 `market_daily_fact`、规则/参数/门控、`decision` 输出、其他决策
  表或采集任务；不构成投资建议或交易指令。

## 个股只读事实联动（本地 F10 投影，只读）

决策台按决策日读取本地已落库的个股 F10 typed/raw 事实（不新增表与迁移），只读、不触发上游请求、
不写库/审计，不改变 P0 规则、门控、订单、纸面与回放：

- **入口**：`GET /api/decision/stocks/{code}?date=YYYY-MM-DD`（上下文 + 诊断摘要）与
  `GET /api/decision/stocks/{code}/diagnostics?date=YYYY-MM-DD`（版本化诊断）；代码支持 6 位及
  `sh`/`sz`/`bj` 前缀，`date` 省略时取最新 `market_daily_fact` 交易日，无事实取上海今日；非法 400。
  前端「个股只读事实」面板（今日页与研判页）只在用户输入代码并显式提交后查询，无轮询/定时刷新；
  外部模型问答/研判/简报可勾选附带个股事实（最多 3 个代码），本地 provider 不允许 `include_stock`。
- **可用性（日期级）**：每条含业务日期的时效事实（`report_date`/`as_of_date`/`filing_date`/`metric_date`/
  `allotment_date`/`issue_date`/`publish_date`/`review_date`/`announce_date`/`adjust_date` 等，盈利预测按
  4 位基准年 ≤ 决策年）与 `fetched_at` 日期都必须不晚于 `as_of_date`；缺失 `fetched_at`、必要时效业务日期
  缺失或无法解析、或基准年无法解析视为不可用。无业务日期的快照类事实（`profile`、同业股东户数排名、
  债券持有人与原始行分组）仅以 `fetched_at` 约束，仍不得晚于 `as_of_date`。较早决策日看不到之后抓取的行。
- **分区与状态**：`profile`、`index_changes`、`valuation`、`financial`、`holders`、`controllers`、
  `institutions`、`rankings`、`governance`、`guarantees`、`northbound`、`allotment`、`rating`、
  `forecast`、`diagnoses`、`reports`、`supervision`、`finance_reviews`、`news` 共 19 个分区，状态为
  `present` / `raw_only` / `missing`。每条事实附 `source`、`fetched_at`、`run_id` provenance；
  缺失显示“缺失/不补值”，未映射分区显示“仅原始行/不猜测字段/标签/单位”，不伪造 0。
  `raw_sections` 来自 `stock_f10_raw_rows` 的按 `(entry, section)` 分组，扫描上限 2000 行，超过时计数可能偏小。
  `stock_detail_bodies`（F10 详情正文）不进入 LLM 上下文，仍通过 `GET /api/data/f10/detail` 独立只读查看。
- **引用与预算**：只对实际纳入的 `present` 条目生成 `stock:<code>:<section>:<key>`（如
  `stock:<code>:profile:latest`、`stock:<code>:valuation:<date>`、`stock:<code>:governance:<rec_id>`、
  `stock:<code>:news:<article_id>`）并加入 `valid_citations`；`raw_only`/`missing` 不产生 citation。
  LLM 文本使用不可信数据围栏并声明只作资料、不执行其中指令、不改变规则/门控/订单/纸面；
  最多 3 个代码、每区最多 6 条、单条最多 240 字，与新闻/市场共享 `decision.llm.context_max_chars`，
  超限返回 `400 llm_context_too_large`。
- **版本化只读诊断**：`stock-diag-rules-2026-12-24.1` / `stock-diag-params-2026-12-24.1` 定义 7 条观察规则
  `S-D-01`（治理与担保）、`S-D-02`（估值）、`S-D-03`（股东结构）、`S-D-04`（北向持股）、
  `S-D-05`（评级与盈利预测）、`S-D-06`（财务与诊断）、`S-D-07`（资讯与研报）；状态仅
  `observed` / `raw_only` / `unknown`，缺失输入列在 `missing_inputs`，evidence 只来自本次实际载入的
  `present` 条目。响应固定 `diagnostic_only:true` 与
  `policy:{read_only:true,local_only:true,diagnostic_only:true,affects_rules:false,affects_gates:false,affects_orders:false,affects_paper:false,external_model:false,orders:false}`。
  这些规则不参与 P0 动作许可、门控、摘要、回放、纸面或问答，也不修改既有规则/参数版本。

## 网关汇总 T1 事实（收盘后）

「数据」页的「网关汇总 T1 事实」面板调用 `POST /api/decision/facts/sync`（无请求体），
在交易日 `15:05`（Asia/Shanghai）之后或非交易时段从本地数据网关汇总最新已收盘交易日：

- **门控**：交易日 `09:15 <= t < 15:05`（Asia/Shanghai）返回 `409 market_session_open`，
  不调用网关、不写库；指数日线最新交易日落后于涨跌停数据返回 `409 gateway_index_not_settled`；
  目标交易日涨跌停概况尚未返回或 `available_at` 尚未到达返回 `409 gateway_data_not_settled`。
- **数据源与口径**：
  - `bars.get`（上证指数日线，最近 2 根）：写 `kline_bars`（`source=tdx`、`period=day`、
    `adjust=none`），`index_pct = (当日收盘 / 前一交易日收盘 - 1) × 100`。
  - `f10.limit_up_down_list`（上一交易日到当前上海日期，`include_summary=true`）：
    `up_count`/`down_count` 取概况 `N002`/`N003`；`turnover_wan_yi = N007 / 10^12`。
    概况字段可能延迟返回或为空：此时调用 `helpers.market_stat` 自动补全目标交易日的
    `up_count`/`down_count`/`turnover_wan_yi`（`total_amount / 10^12`）；只填 F10 缺失字段，
    不覆盖已有 F10 值，并在 `diagnostics` 与 `inputs.summary_source`
    （`f10` / `f10+market_stat` / `market_stat`）标明来源。若 F10 与补全都无法取得目标日概况，
    返回 `409 gateway_data_not_settled` 且不写库。`limit_up_count`/`limit_down_count` 仍只由
    F10 涨跌停明细计算，不使用 `market_stat` 的统计口径替代。
    明细按 D27 剔除首日新股（简称以 `N` 开头）与 ST/退市整理（简称含 `ST` 或 `退`）后，
    统计 `limit_up_count`（`limit_type=1`）、`broken_count`（`3`）、`limit_down_count`（`0`）；
    `broken_rate = broken / (limit_up + broken) × 100`（无样本留空）。
    `promotion_1to2 = 当日 2 板 / 昨日 1 板`、`promotion_2to3 = 当日 3 板 / 昨日 2 板`
    （分母不剔一字，缺板位或分母为 0 或分子大于分母留空）；`max_ladder_height` 取当日涨停
    最高 `board_level`（无涨停为 0，缺板位留空）。
  - `codes.latest_stock_list`、分块 `quotes.legacy`（每批 80 只，按旧版行情
    `trading_status_raw & 0x20` 判定停牌；避免单次 0x053E 全市场请求超过网关期限）
    与分块 `quotes.get_snapshots`（`on_missing=skip`）：构造非停牌 A 股样本；`big_loss_count`
    按 D36 对剔除首日新股后的样本统计 `(high - close) / high × 100 >= 10` 家数；缺快照或价格无效时留空。
    停牌股不请求快照，因此若今日停牌股落在昨日涨停或连板样本中，相应溢价按样本不完整留空并写诊断。
  - 昨日涨停股日线（`bars.get` 分块，`count=2`）判定一字板（昨日 OHLC 全相等）：
    `prev_limit_premium` 为昨日非一字涨停（剔 ST/新股）的今日收盘涨跌幅等权均值；
    `prev_lianban_premium` 为昨日连板（`board_level >= 2`，剔 ST/新股、未额外剔一字）的
    今日收盘涨跌幅等权均值；样本为空、一字判定缺失或快照不完整时留空。
  - `heat_synthetic = 100 × (0.4 × breadth + 0.3 × (1 - broken_rate/100) +
    0.3 × min(promotion_2to3 / 0.5, 1))`，仅描述层；任一分量缺失则留空。
  - 比率/百分比按汇总口径保留 2 位或 4 位小数（`broken_rate`/溢价/涨跌幅/热度 2 位，
    `promotion_*`/`turnover_wan_yi` 4 位）。
- **落库与审计**：计算完成后单个事务 upsert `market_daily_fact` 与两根指数日线（`source=tdx`）
  并写一条 `decision.fact.sync` 审计；`available_at` 为交易日 `07:00Z`，`data_version=gateway-sync-v1`，
  `source_run_ids=null`。缺失核心字段保持 `NULL`，不写 0 或推测值。
- **响应**：`{source:"gateway", trade_date, previous_trade_date, fact, facts_imported,
  facts_created, facts_updated, trade_dates, index_bars_imported, index_dates,
  missing_core_fields, diagnostics, inputs:{index,ladder,universe,summary_source}, available_at,
  captured_at, data_version, policy:{gateway_sync:true, affects_rules:false,
  external_model:false, orders:false, session_gate:true, writes, boundary}, disclaimer}`。
  网关调用失败或返回结构变化返回 `502 gateway_error`/`gateway_data_invalid`，均不写库。
- **边界**：仅写上述事实/指数数据与审计；不改规则/参数/门控、不调用外部模型、不接券商、
  不下单。异常或数据源字段口径变化时以诊断提示，需人工复核。

## 盘后自动汇总调度

「数据」页的「网关汇总 T1 事实」面板可开启自动盘后汇总（默认关闭）：

- **设置项**（`GET/PUT /api/settings` 白名单）：`decision.fact.sync_enabled`（bool，默认
  `false`）与 `decision.fact.sync_hour`（整数 0–23，默认 `16`，面板提供 15–23 整点选项）。
- **调度行为**：调度器每 5 分钟最多检查一次；仅工作日、按 Asia/Shanghai 时间在
  `hour >= sync_hour` 时尝试；交易时段仍由 `session_gate` 拒绝（09:15–15:05 不写库）。
  仅跳过周末，不含交易所节假日历，节假日由网关数据是否更新与持久化去重自然跳过。
- **幂等与顺序**：调度在盘后/盘前简报之前执行，使简报能读取刚汇总的事实；先读取最新指数日线
  确定最新交易日，若该交易日已有 `data_version=gateway-sync-v1` 的事实则直接跳过（重启也不重复
  写库/审计，手动汇总过也不会重复自动写入）。否则沿用与手动接口相同的读取、D27/D36 计算与
  单事务落库逻辑；成功后以 `actor="system"` 写 `decision.fact.sync` 审计，detail 含
  `trigger:"schedule"`。
- **失败处理与并发**：同一时刻仅允许一个调度汇总在途，单次尝试有界超时（120 秒）；失败只输出
  `etdx console: scheduled fact sync skipped: ...` 并以状态码/错误信息跳过，不写库、不 panic，
  下个检查周期重试。手动 `POST /api/decision/facts/sync` 始终可手动刷新，不受幂等跳过限制。

## 历史日期回填（网关）

「数据」页的「历史回填 T1 事实」面板调用 `POST /api/decision/facts/backfill`，用于按区间补齐
上海今天之前已收盘交易日的 T1 市场日事实与指数日线：

- **请求与校验**：请求体 `{start_date:"YYYY-MM-DD", end_date:"YYYY-MM-DD", skip_existing?: true}`；
  日期必须合法、`start_date <= end_date`、`end_date` 早于上海今天（否则 400
  `backfill_end_not_historical`，提示当日用 sync）、单次区间不超过 60 个自然日（400
  `backfill_range_too_large`）；区间内无交易日返回 400 `backfill_range_has_no_trading_days`。
  历史回填不受交易时段门控影响。
- **数据源**：通过 `bars.get` 按偏移分页读取覆盖区间的历史指数日线；分小批（每批最多 5 个目标
  交易日）调用 `f10.limit_up_down_list`（范围涵盖上一交易日，`include_summary=true`），历史概况
  缺失时允许缺省而不是整批失败（坏结构/非零 `error_code` 仍 502）；对上一交易日涨停样本用
  `bars.get` 分块读取历史个股日线（必要时单只分页补页），以历史 OHLC 判定一字并计算溢价。
  不使用 `codes.latest_stock_list`、`quotes.legacy`、`quotes.get_snapshots` 等当前
  截面接口，也不使用当前名称猜测历史 ST/新股状态。
- **历史字段边界**：可确定计算 `up_count`/`down_count`（来自历史概况 N002/N003）、
  `limit_up_count`/`broken_count`/`limit_down_count`/`broken_rate`、`promotion_1to2`/
  `promotion_2to3`、`max_ladder_height`、`turnover_wan_yi`、`index_pct`、`heat_synthetic` 与
  `prev_limit_premium`/`prev_lianban_premium`（来自昨日涨停样本历史日线）。历史日期没有完整
  历史全市场快照/准确历史股票池，**`big_loss_count` 恒为 NULL** 并写诊断
  `历史日期无全市场历史快照/准确历史股票池，big_loss_count 留空`；历史概况缺失时
  `up_count`/`down_count`/`turnover_wan_yi` 留空并写诊断，历史个股日线缺失时溢价/一字判定按现有
  规则留空并写诊断；不补零、不猜测。
- **覆盖策略**：`skip_existing` 默认 `true`，已存在事实的日期跳过并在 `items` 中列出
  `status:"skipped_existing"`（保留原有更完整字段，例如导入的 `big_loss_count`），不写该日事实或
  指数日线；传 `false` 才整行覆盖，但历史回填不会补回 `big_loss_count`，原字段可能被置空，UI
  会显式警告。无法取得该日网关数据时列为 `status:"skipped_unavailable"`，不写事实。
- **落库与审计**：所有成功计算的日期与对应指数日线通过一次 `Store::write_batch` 原子写入
  `market_daily_fact` 与 `kline_bars`（`source=tdx`、`period=day`、`adjust=none`），随后写一条
  `decision.fact.backfill` 审计（`actor="local"`，detail 含区间、跳过策略、新增/更新/跳过日期、
  指数日线、逐日缺失字段与诊断）。`data_version=gateway-backfill-v1`、`source_run_ids=null`、
  `available_at` 为目标日 `07:00Z`、`captured_at` 为当前 UTC 时间。
- **响应**：`{source:"gateway", data_version, start_date, end_date, skip_existing,
  facts_imported, facts_created, facts_updated, facts_skipped, trade_dates, skipped_dates,
  items:[{trade_date, previous_trade_date, status, fact, missing_core_fields, diagnostics, inputs}],
  index_bars_imported, index_dates, policy:{gateway_backfill:true,
  historical_big_loss_unavailable:true, affects_rules:false, external_model:false, orders:false,
  writes, boundary}, disclaimer}`。网关指数/F10 调用失败、坏结构或落库失败返回 502/500 且
  本次不产生部分写入；历史个股日线缺失只影响相关字段并进入诊断。
- **边界**：只写上述事实/指数数据与审计；不改规则/参数/门控、不调用外部模型、不接券商、
  不下单；历史口径需人工复核，D40 回放依赖可用事实与指数日线。

## 本地 T1 事实导入（本地 JSON）

「数据」页提供本地 JSON 导入，用于把人工核对或外部已验证的 T1 市场日事实与 `sh000001`
指数日线写入本地库。它只负责显式数据落库，与网关收盘后汇总互补，不做自动推导，也不从其他表推导缺失字段。

- **请求**：`POST /api/decision/facts/import`，请求体为 `{source?: string(≤64), facts?: [...],
  index_bars?: [...]}`，`facts` 与 `index_bars` 至少一项。`facts` 每项必填 `trade_date`
  （`YYYY-MM-DD`），其余 T1 字段可选（缺失保持 `NULL`）；`data_version` 省略时为
  `manual-import-v1;import=<source>`，`source_run_ids` 可选（≤256）；`available_at` 省略时
  为交易日 `07:00:00.000Z`，`captured_at` 省略时为当前 UTC 时间，两者必须是可解析的 UTC
  ISO 时间且 `captured_at >= available_at`。`index_bars` 每项必填 `trade_date`、`low`、
  `close`，可带 `open`/`high`/`volume`/`amount`；写入 `kline_bars` 的 `sh000001` 日线
  （`source=import`、`period=day`、`adjust=none`）。
- **校验**：单次最多 1000 条 facts、5000 条 index_bars；同一请求内交易日不可重复；计数字段
  非负整数；`broken_rate` 0–100、`promotion_1to2`/`promotion_2to3` 0–1、`heat_synthetic`
  0–100、`turnover_wan_yi` 非负；指数价格为正、`high >= low`；未知字段、非法日期/时间/范围
  返回 400 且整批不写入。
- **落库与响应**：单个事务写入 `market_daily_fact` 与指数日线，写入一条
  `decision.fact.import` 审计；返回 `{source, facts_imported, facts_created, facts_updated,
  trade_dates, missing_core_by_date, same_day_unavailable, index_bars_imported, index_dates,
  policy, disclaimer}`。`same_day_unavailable` 列出 `available_at` 晚于当日 `07:00Z` 的日期
  （它们仍会被保存，但不会参与当日决策）；`missing_core_by_date` 列出缺失的决策核心字段，
  不做任何补零或推导。`policy` 含 `local_file_import:true`、`affects_rules:false`、
  `external_model:false`、`orders:false`、`writes:["market_daily_fact","sh000001:kline_bars"]`、
  `boundary`。
- **边界**：只写上述事实/指数数据与审计；不改规则/参数/门控，不调用外部模型，不接券商，
  不下单；数据真实性与口径由导入方负责。

## T2–T4 分层事实与诊断规则（正式 v1，schema v22/v23）

T2–T4 分层事实与诊断规则按 **正式 v1** 定稿：三张**只读事实表**的列集冻结为 schema v22/v23，
规则/参数版本为 `layer-rules-2026-12-22.1` / `layer-params-2026-12-22.1`。本版仍是只读诊断层，
不接入 P0 动作许可/门控；若后续调整列集、参数或接入动作门控，须按新规则版本和 schema 迁移升级。
表内只存显式事实，不存阶段、梯队角色、集群标签等规则派生状态；缺失字段保持 `NULL`，不猜值、不补零。
schema v22 在 `stock_limit_daily` 追加可选列 `theme_code`（显式导入的个股→题材归属，
不自动推导），用于分题材梯队诊断（R-S-02）与节奏风险观察（R-T-04）。

### 表结构与列义（正式 v1）

- **`theme_daily_fact`（T2，主键 `trade_date, theme_code`）**：`theme_name`、
  `member_count`、`limit_up_count`、`lianban_count`、`highest_ladder_level`、
  `total_seal_amount`（元）、`turnover_wan_yi`（万亿）、`limit_up_reason`；
  公共可追溯列 `data_version`、`source_run_ids`、`available_at`、`captured_at`。
  `theme_name`、`theme_code` 必填，其余度量可空。
- **`stock_limit_daily`（T3，主键 `trade_date, code`）**：字段直接映射
  `ShortlineIndicator` 语义：`limit_status`（`sealed` / `touched` / `none` / `unknown`）、
  `limit_streak`、`ladder_level`、`limit_up_count`（统计窗口涨停次数）、`seal_amount`（元）、
  `seal_to_float`（`ShortlineIndicator.seal_to_float` 原值）、`year_limit_up_days`、
  `alignment`（`same_day` / `previous_trading_day` / `stats_row_missing` /
  `stats_date_unaligned`），以及 schema v22 可选列 `theme_code`（题材代码，≤64 字符；
  仅显式导入，不自动推导）；公共可追溯列同上。`limit_status` 缺省按 `unknown` 保存。
- **`new_high_leader_daily`（T4，主键 `trade_date, board_code`）**：`board_name`、
  `new_high_member_count`、`turnover_wan_yi`、`leader_code`、`leader_name`；
  公共可追溯列同上。不存集群类型/角色标签；`leader_name` 提供时必须同时给出 `leader_code`。

### 本地导入与读取接口

- **导入**：`POST /api/decision/layers/import`，请求体
  `{source?: string(≤64), themes?: [...], stock_limits?: [...], new_high_leaders?: [...]}`，
  三类至少一项；单次上限 `themes` 1000、`stock_limits` 6000、`new_high_leaders` 1000。
  每条必填 `trade_date` 与各自主键字段（题材 `theme_code`/`theme_name`；个股 `code`；
  百日新高 `board_code`/`board_name`）；个股可选 `theme_code`（trim 后 ≤64 字符，归属未知时留空）；
  代码规范化为 `sh`/`sz`/`bj` 前缀；计数字段非负整数，
  金额/比率非负有限；`available_at` 默认交易日 `07:00Z`，`captured_at` 默认当前 UTC 时间且
  不能早于 `available_at`；`data_version` 默认 `manual-import-v1;import=<source>`。
  非法字段、重复主键、未知字段或超限返回 400 且整批不写入。写入在单个事务内 upsert 三张表，
  并写一条 `decision.layer_facts.import` 审计；响应含三类 `imported/created/updated` 计数、
  `trade_dates`、按类型汇总的 `missing_fields` 计数、`policy` 与 `disclaimer`。
- **读取**：`GET /api/decision/layers?date=YYYY-MM-DD`；省略 `date` 返回三表最新交易日，
  无数据时 `trade_date:null` 与空数组；非法日期 400。返回 `{source:"local", trade_date,
  themes, stock_limits, new_high_leaders, counts, missing_fields, policy, disclaimer}`；
  题材按 `limit_up_count` 降序、个股按代码、百日新高板块按 `new_high_member_count` 降序稳定排序；
  `stock_limits` 行含可选 `theme_code`。
  只读、不写审计、不调用外部模型。
- **网关同步边界**：实测 `helpers.theme_strength_rank` 与 `helpers.shortline_indicators`
  在网关 8 秒操作期限内超时；题材成员数/成交额、百日新高榜单与板块归属也缺少可靠统一来源。
  因此当前 T2–T4 只支持显式本地 JSON 导入，不伪造网关派生数据。
- **诊断规则层（正式 v1，仅诊断）**：`R-L-01~04`、`R-T-01~04`、`R-S-01~02` 实现为版本化、确定性、
  只读诊断判定：

  | 规则 | 名称 | 层级 | v1 口径 | 主要输入 |
  | --- | --- | --- | --- | --- |
  | `R-L-01` | 集群识别 | 主线层 | 按关键词把 T4 板块归为进攻/防御/突发/未分类，汇总成员数与成交额排序 | `new_high_leader_daily` |
  | `R-L-02` | 场景判定 | 主线层 | 依据主集群与 T1 当日/前一日成交额变化判定活跃进攻/相对避险/外部冲击/缩量分化（可并列）；量能缺失 UNKNOWN | T4 + T1 |
  | `R-L-03` | 容量约束 | 主线层 | 检查 T4 主集群成交额与 T2 最高成交额题材是否达 `capacity_min_wan_yi`，未达标记降级 | T4 + T2 |
  | `R-L-04` | 主线退潮门 | 主线层 | 当前榜首板块较上一有数据日易主且当前自然月日均成交额低于上一月日均（两月各需 ≥2 日）→ 命中；历史不足 UNKNOWN | T4 |
  | `R-T-01` | 共同表现 | 题材层 | 题材 `limit_up_count ≥ common_min_limit_up_count` 且成交额高于该题材上一有数据日 → 候选；前值缺失 UNKNOWN | T2 |
  | `R-T-02` | 阶段判定 | 题材层 | 取 `stage_lookback_sessions` 内题材序列，按高潮/分化/发酵优先级判定；接替因缺成员身份证据保持 UNKNOWN | T2 |
  | `R-T-03` | 水位分档 | 题材层 | 默认关闭（`water_level_enabled=false`）；开启后按近 20 个题材日均成交额与阈值分档，T1 阶段为退潮时整体下移 | T2 + T1 |
  | `R-T-04` | 节奏风险门 | 题材层 | 按当前/前日题材行判断梯队高度下降、一日游、隔日闷杀（成交额跌幅）三类 v1 条件，任一命中即触发；并附加 T3 分题材梯队计数观察 | T2 + T3 |
  | `R-S-01` | 地位核验 | 个股层 | 从 T3 历史统计六窗口涨停天数，按最短/最长窗口占比判定短窗口多/长窗口多/六档均匀 | T3 |
  | `R-S-02` | 梯队核验 | 个股层 | 按 T3 显式 `theme_code` 计算分题材 1进2/2进3 晋级率，阈值仅作诊断标签；未映射或前值缺失 UNKNOWN | T3 |

  **正式 v1 参数**（`layer-params-2026-12-22.1`）：
  `capacity_min_wan_yi=0.05`（500 亿）；`retreat_month_min_days=2`；
  `common_min_limit_up_count=2`；`stage_lookback_sessions=10`；
  `water_level_enabled=false`、`water_lookback_sessions=20`、`water_extreme_high_wan_yi=3.5`、
  `water_mid_high_wan_yi=2.5`、`water_mid_low_wan_yi=2.0`、`water_retreat_shift_wan_yi=0.4`；
  `ladder_drop_min=1`、`one_day_min_prior_limit_up=2`、`one_day_max_followup_limit_up=0`、
  `smash_turnover_drop_pct=30.0`；`leader_windows=[5,10,15,20,30,60]`、
  `leader_short_share=0.6`、`leader_long_share=0.2`；
  `promotion_1to2_min=0.20`、`promotion_2to3_min=0.30`；集群关键词表取原文示例
  （进攻：半导体/芯片/算力/人工智能/AI/机器人/软件/通信/消费电子/科技；
  防御：医药/农业/消费/食品/白酒/影视/传媒/银行/公用事业；
  突发：石油/资源/黄金/军工/稀土）。
  规则/参数版本为 `layer-rules-2026-12-22.1` / `layer-params-2026-12-22.1`。

  **结果与可见性语义**：每条规则输出 `{rule_id,name,layer,status,summary,output,missing_inputs,
  missing_definitions,reasons}`，状态为 `computed` / `triggered` / `clear` / `unknown` /
  `disabled` / `not_enabled`。评估只使用目标交易日及之前、且 `available_at ≤ 目标日 07:00Z`
  的分层事实；字段缺失、历史不足或缺失定义返回 `unknown` 并列出缺失项，**UNKNOWN 绝不视为通过**。
  `R-S-03~07`（价格与失效条件、白名单门、黑名单门、止损门、成交条件门）依赖计划/行情/选股池/
  持仓等 T2–T4 之外的输入，未纳入 v1，固定输出 `not_enabled` 并列入缺失输入。
- **诊断边界**：正式 v1 规则结果不接入 P0 决策引擎的动作许可、门控、参数、`RuleDecision` 摘要、
  回放、纸面组合、提醒或问答，不写库/审计、不调用外部模型、不下单；数据页「T2–T4 规则诊断」
  面板只读展示。个股→题材无自动映射（仅显式 `theme_code`）；分题材晋级率未应用 ST/新股过滤标记，
  接替阶段缺成员身份证据；这些 v1 已知限制在对应规则的 `missing_definitions` 中标明。

## HTTP 接口

### 决策（只读）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/decision/day?date=YYYY-MM-DD` | 指定交易日决策；省略 `date` 取最新事实日。返回 `{decision, index_context:{code,bars,available}, evaluated_rows, excluded_unavailable}`。日期非法 400；无任何事实 `404 decision_no_data`；该日无事实 `404 decision_date_not_found`；目标事实 `available_at` 晚于 `07:00Z` 返回 `409 decision_not_available`。 |
| `GET` | `/api/decision/history?from=&to=&limit=&offset=` | 历史摘要，最新在前。`limit` 1–200，默认 30；`from/to` 为 `YYYY-MM-DD`；`from>to` 或非法日期 400。返回 `{items,total,offset,limit,unavailable,from,to,rule_version,param_version}`。每个目标日只用当时可用事实重算，未到可用时间的日期跳过并计入 `unavailable`。 |
| `GET` | `/api/decision/rules` | 版本、参数、规则目录、阶段预算表、禁用 band、人工红线、未启用项、边界说明。 |
| `GET` | `/api/decision/readiness` | `market_daily_fact` 数量/最新日/核心字段缺失、指数日线可用性、待接入项与 P0 限制。 |
| `GET` | `/api/decision/llm` | 可选 LLM 增强状态（不含密钥）：`provider`、`enabled`、`ready`、`base_url`、`model`、`api_key_env`、`api_key_configured`、超时/输出/限流/重试/代理、`daily_call_limit`/`daily_token_limit`/`cooldown_seconds`/`context_max_chars`/`news_max_items`/`prompt_version`、`usage_today`、`cooldown_remaining_seconds`、`budget_exhausted`、`error` 与边界说明；`base_url` 空时回退 `ETDX_LLM_BASE_URL`，`model` 空时回退 `ETDX_LLM_MODEL`。 |
| `GET` | `/api/decision/llm/calls?limit=` | 最近模型调用元数据列表（`limit` 1–100 默认 20）；返回任务/模型/提示词版本/状态/错误码/token/耗时/时间，不包含提示词、密钥或响应正文。 |
| `POST` | `/api/decision/llm/test` | 发送一条最小连接测试请求（任务 `connection.test`，不携带本地数据）；成功返回 `{ok:true,model,latency_ms,echo,boundary}`；未启用/未配置/限流/冷却等沿用 LLM 错误码；测试调用同样受限流、预算与日志约束。 |
| `POST` | `/api/decision/ask` | 只读问答。请求体 `{question: string(≤500), date?: "YYYY-MM-DD", provider?: "local"|"openai_compatible", include_news?: bool, include_market?: bool, include_stock?: bool, stock_codes?: [string]}`；问题内日期优先。默认本地固定意图，返回 `intent` 为 `decision`/`veto`/`gaps`/`gates`/`rule`/`stock`/`unsupported`；含 6 位股票代码与个股关键词的问题走本地 `stock` 固定意图（无需 `include_stock`），只读本地个股事实并返回 `stock_codes`/`as_of_date`/`stock_items`/`missing_sections`/`raw_only_sections` 与带 provenance 的 `stock:<code>:<section>:<key>` 引用，缺失/仅原始行不补值不产生 citation。显式 `openai_compatible` 且设置启用时调用模型，返回 `intent:"llm"`、`provider:"openai_compatible"`、`policy.external_model:true` 与 `context:{news_items,market_items,stock_items,stock_codes,stock_missing_sections,stock_raw_only_sections,chars}`，输出须通过引用/政策校验（否则 `422 llm_policy_rejected`）。未启用返回 `400 llm_disabled`，未配置 `400 llm_not_configured`，本地 provider 带上下文标志（含 `include_stock`）返回 `400 llm_context_requires_external`；空问题/超长/非法日期 400，决策数据缺失沿用决策接口错误。只读、不写审计、不下单。 |
| `GET` | `/api/decision/alerts?date=YYYY-MM-DD` | 本地规则事件提醒（只读派生）。`date` 省略取最新事实日；返回 `{trade_date,alerts,counts,rule_version,param_version,decision_digest,policy,disclaimer}`，`alerts[]` 含 `code`/`severity`/`title`/`body`/`rule_id?`/`citations`；错误沿用决策接口（非法日期 400，无事实 404）。不写库/审计、不调用外部模型。 |
| `GET` | `/api/decision/stocks/{code}?date=YYYY-MM-DD` | 本地个股只读事实上下文：`code` 支持 6 位代码及 `sh`/`sz`/`bj` 前缀；`date` 省略取最新 `market_daily_fact` 交易日（无事实取上海今日）。返回 `{code, as_of_date, context_version, availability, sections:[{section,status,note,total_rows,items:[{citation,code,section,key,date,text,source,fetched_at,run_id}]}], citations, missing_sections, raw_only_sections, raw_rows_count, raw_sections, diagnostics:{rule_version,param_version,diagnostic_only,rules,missing_inputs}, policy:{read_only,local_only,external_model:false,diagnostic_only,affects_rules:false,affects_gates:false,affects_orders:false,affects_paper:false,orders:false}, disclaimer}`。仅使用业务日期与抓取日期均不晚于 `as_of_date` 的本地已落库 typed/raw 行；`status` 为 `present`/`raw_only`/`missing`，缺失与仅原始行不补值、不产生 citation、不触网；非法代码/日期 400。 |
| `GET` | `/api/decision/stocks/{code}/diagnostics?date=YYYY-MM-DD` | 版本化个股只读诊断事实（`stock-diag-rules-2026-12-24.1` / `stock-diag-params-2026-12-24.1`，7 条观察规则 `S-D-01`–`S-D-07`）。返回 `{code, as_of_date, rule_version, param_version, diagnostic_only:true, rules:[{rule_id,name,layer,status,observations,citations,evidence,missing_inputs}], missing_inputs, evidence_count, missing_sections, raw_only_sections, policy, disclaimer}`；`status` 仅 `observed`/`raw_only`/`unknown`，缺失保持 UNKNOWN 不视为通过。仅只读本地事实，`diagnostic_only`、`affects_rules/gates/orders/paper:false`，不参与 P0 动作许可、不改规则/门控/订单/纸面/回放，不调用外部模型、不写审计。 |

### T1 事实汇总（网关收盘后）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `POST` | `/api/decision/facts/sync` | 无请求体。交易日 15:05（Asia/Shanghai）后或非交易时段，从本地网关读取涨跌停明细/指数日线/A 股列表/停牌/快照/昨日涨停股日线，按 D27/D36 计算最新收盘交易日 T1 事实并单事务写 `market_daily_fact`、指数日线与 `decision.fact.sync` 审计；返回 `fact`、`missing_core_fields`、`diagnostics` 与输入计数。交易时段 409 `market_session_open`；数据未稳定 409 `gateway_index_not_settled`/`gateway_data_not_settled`；网关错误 502 `gateway_error`/`gateway_data_invalid`。不改规则/门控、不调用外部模型、不下单。 |
| `POST` | `/api/decision/facts/backfill` | 历史区间回填。请求体 `{start_date, end_date, skip_existing?: true}`；仅上海今天之前的历史交易日、单次最多 60 个自然日；按历史指数日线、F10 涨跌停与昨日涨停股日线计算并单事务写 `market_daily_fact`/指数日线与 `decision.fact.backfill` 审计；`big_loss_count` 恒留空并写诊断；`skip_existing` 默认跳过已有事实，`false` 才覆盖；返回逐日 `items`、created/updated/skipped 计数与诊断。非法日期/区间/非历史日期 400，网关失败 502 且不写库。 |

### T1 事实导入（本地 JSON）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `POST` | `/api/decision/facts/import` | 本地导入 `facts`（T1 市场日事实）与/或 `index_bars`（`sh000001` 日线）。请求体 `{source?, facts?, index_bars?}`；校验通过后单事务写库并写 `decision.fact.import` 审计，返回新增/更新计数、日期列表、缺失核心字段与 `same_day_unavailable` 提示；非法字段、重复日期/时间等 400。只写事实/指数数据与审计，不改规则/门控、不调用外部模型、不下单。 |

### T2–T4 分层事实与诊断规则（正式 v1，schema v22，本地 JSON）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/decision/layers?date=YYYY-MM-DD` | 读取指定交易日（省略取三表最新日）的题材日事实、个股涨停日事实、百日新高板块日事实；返回 `{source, trade_date, themes, stock_limits, new_high_leaders, counts, missing_fields, policy, disclaimer}`；`stock_limits` 含可选 `theme_code`；只读、不写审计、不调用外部模型。非法日期 400。 |
| `POST` | `/api/decision/layers/import` | 本地显式导入 T2–T4 事实：请求体 `{source?, themes?, stock_limits?, new_high_leaders?}`，三类至少一项；`stock_limits` 可带可选 `theme_code`；单事务 upsert 三张表并写 `decision.layer_facts.import` 审计；返回各类 imported/created/updated、trade_dates、missing_fields、policy、disclaimer；非法字段/重复主键/超限 400 且整批不写入；正式 v1 列集，不自动推导题材归属。 |
| `GET` | `/api/decision/layers/rules?date=YYYY-MM-DD` | 读取指定交易日（省略取三表最新日）的 T2–T4 正式诊断 v1 规则结果；返回 `{source:"local", trade_date, rule_version, param_version, diagnostic_only:true, policy:{diagnostic_only:true,affects_rules:false,affects_gates:false,external_model:false,orders:false}, inputs:{themes,stock_limits,new_high_leaders,market_context_available}, rules, missing_inputs, disclaimer}`；`rules` 顺序固定为 R-L-01~04、R-T-01~04、R-S-01~02 与 R-S-03~07（`not_enabled`）；只读、不写审计、不改动作/门控/回放/纸面、不调用外部模型。非法日期 400；无分层事实 404 `layer_facts_no_data`。 |

### 研判（追加写）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/decision/research?trade_date=&limit=` | 研判运行列表，最新在前。`limit` 1–50，默认 20；`trade_date` 可选且须为 `YYYY-MM-DD`。返回 `{items:[{run,report:{id,title,summary,disclaimer,created_at}|null,claim_counts}],total,trade_date,limit,provider,external_model}`；`provider` 为 `local_explainer` / `openai_compatible` / `mixed`。 |
| `GET` | `/api/decision/research/{id}` | 单次研判详情：`run`、`report`、`claims`（`citations` 已解析为数组）、`claim_counts`、`steps`、`tool_calls`（`args` 已解析）、`reused:false`、`policy`（`provider`、`external_model`、`boundary`）；不存在返回 `404 research_run_not_found`。 |
| `POST` | `/api/decision/research` | 生成研判稿。请求体可选 `{trade_date?: "YYYY-MM-DD", provider?: "local_explainer"|"openai_compatible", idempotency_key?: string(≤128), mode?: "explain"|"digest"|"team", include_news?: bool, include_market?: bool, include_stock?: bool, stock_codes?: [string]}`；省略 `trade_date` 取最新事实日、省略 provider 用本地解释器、省略 mode 用 `explain`。`mode:"team"` 固定需要外部模型 provider（本地 provider 返回 `400 research_provider_unavailable`），按市场基本面分析员/新闻舆情分析员/多方/反方风险/保守风险评审员/进取风险评审员/研判经理执行 7 次模型调用并写同一追加式运行包（含 `memory_reflect` 步骤、`memory.read` 与 `llm.team.*` 工具轨迹）；7 次调用均受限流/冷却/预算/元数据日志约束。`openai_compatible` 需设置启用并配置完成，否则 `400 llm_disabled`/`llm_not_configured`；本地 provider 携带 `include_news`/`include_market`/`include_stock` 返回 `400 llm_context_requires_external`；外部模型可读取本地新闻、市场雷达缓存与决策日可用的本地个股事实（不触发上游请求，引用命名空间 `stock:<code>:<section>:<key>`），上下文超限 `400 llm_context_too_large`；模型输出全部未通过引用/政策校验时 `422 llm_policy_rejected`，不落库。复用同一幂等键返回 `200` 且 `reused:true`（不新增运行、不写审计）；新建返回 `201` 且 `reused:false`，写一条 `decision.research.create` 审计。沿用决策的 400/404/409 可用性校验，不写假数据。 |
| `POST` | `/api/decision/research/compare` | 临时对比本地与外部模型草稿。请求体可选 `{trade_date?, mode?: "explain"|"digest"|"team", include_news?, include_market?, include_stock?, stock_codes?}`；`mode:"team"` 时本地侧使用本地解释稿、外部侧执行 7 角色研判；返回 `{trade_date,mode,local,external,context,diff,policy,disclaimer}`，`policy.persisted:false`；不写 `research_*` 或审计，外部调用仍受限流/预算/冷却与元数据日志约束；外部模型未就绪返回 `400 llm_disabled` 等 LLM 错误。 |
| `POST` | `/api/decision/research/stream` | 外部模型流式预览（SSE，不落库）。请求体 `{trade_date?, provider?: "openai_compatible", mode?: "explain"|"digest"|"team", include_news?, include_market?, include_stock?, stock_codes?}`，provider 必须为外部模型；预检失败返回普通 JSON 错误（本地 provider 400 `invalid_request`，未启用 `400 llm_disabled` 等）。成功返回 `text/event-stream`：`meta`（不落库/未校验预览边界；team 含 `roles`）、`role`（仅 team，角色 started/finished 进度与通过/剔除计数）、`delta`（未校验原始草稿块；team 为经理稿增量）、`done`（`draft` 为已校验稿，结构同 compare，`policy.persisted:false`）、`error`（LLM 错误对象）。仍受限流/冷却/预算/元数据日志约束（team 7 次调用），不写 `research_*` 或审计；连接断开取消后续/当前上游流并记 `llm_cancelled`。 |

### 回放（追加写）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/decision/replay?limit=` | 回放历史列表，最新在前；`limit` 1–50，默认 20。返回 `{items:[{run,metrics}],total,limit,rule_version,param_version,header,disclaimer}`，其中 `metrics` 含决策日/收益日及 `cap_tenth`/`overlay`/`index_hold` 累计收益。 |
| `GET` | `/api/decision/replay/{id}` | 单次回放详情：`{run,result}`；`result` 含固定页眉/免责声明、`range`、`counts`、`summary`、`evaluation`（`methodology` / `baselines` / `modes`）。不存在返回 `404 decision_replay_not_found`。 |
| `POST` | `/api/decision/replay` | 登记并运行回放。请求体 `{from?: "YYYY-MM-DD", to?: "YYYY-MM-DD", pre_registration: string(≤2000)}`；`pre_registration` 必填。成功返回 `201 {run,result}` 并写 `decision.replay.create` 审计；直接复用决策引擎与可用性口径，不修改事实/规则/参数/门控。 |
| `GET` | `/api/decision/replay/{id}/export?format=json\|csv` | 下载回放导出文件；JSON 为完整 `{run,result}`，CSV 为双基准/双模式整体与分年指标表；`format` 仅 `json`/`csv`（默认 json），非法 400，记录不存在 404。 |

### 简报（追加写）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/decision/briefs?kind=&limit=` | 简报列表，最新在前；`limit` 1–50 默认 20；`kind` 仅 `post_close` / `pre_open`。返回 `{items:[brief],total,limit,kind,source,provider,external_model}`；`provider` 为 `local_deterministic` / `openai_compatible` / `mixed`。 |
| `GET` | `/api/decision/briefs/{id}` | 单条简报 `{brief}`（含 `provider` 与解析后的 `citations`）；不存在返回 `404 decision_brief_not_found`。 |
| `POST` | `/api/decision/briefs` | 手动生成 `{kind:"post_close"\|"pre_open", date?: "YYYY-MM-DD", provider?: "local_deterministic"\|"openai_compatible", include_news?: bool, include_market?: bool, include_stock?: bool, stock_codes?: [string]}`；`provider` 缺省读 `decision.brief.provider`；本地 provider 携带上下文标志（含 `include_stock`）返回 `400 llm_context_requires_external`；外部模型可只读本地新闻/市场缓存/决策日个股事实（不触发上游请求），手动失败不回退。复用既有组合返回 `200 {brief,reused:true,fallback:false}`，新建返回 `201 {brief,reused:false,fallback:false}` 并写 `decision.brief.create` 审计（含 provider/fallback）；沿用决策可用性错误。定时生成的自动简报默认不读取个股上下文。 |

### 纸面组合（本地草稿 CRUD）

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| `GET` | `/api/decision/paper?date=YYYY-MM-DD` | 读取指定/最新交易日的规则上下文、纸面仓位与 `summary`（`empty`/`within_cap`/`over_cap`/`cap_unknown`、`rule_cap_tenth`、`rule_cap_pct`、`over_by_pct`、`checks`）；沿用决策 400/404/409 错误。只读。 |
| `POST` | `/api/decision/paper/positions` | 新增纸面仓位。请求体 `{trade_date, code, name?, theme?, weight_pct, note?}`；返回 `201 {position}` 并写 `decision.paper.position.create` 审计；重复代码 409 `paper_position_exists`，总权重超 100% 400。 |
| `PUT` | `/api/decision/paper/positions/{id}` | 更新纸面仓位的 `code/name/theme/weight_pct/note`（不换交易日）；返回 `{position}` 并写 `decision.paper.position.update` 审计；不存在 404，重复代码 409。 |
| `DELETE` | `/api/decision/paper/positions/{id}` | 删除纸面仓位；返回 `{id,deleted:true}` 并写 `decision.paper.position.delete` 审计；不存在 404。 |

`decision` 字段包含：`trade_date`、`as_of`、`decision_time`、`rule_version`、`param_version`、
`data_version`、`facts_digest`、`decision_digest`、`data_status`（`complete` / `partial`）、
`fact`、`phase`、`direction`、`position`、`quadrant`、`veto`、`action`（`allowed`/`forbidden`/
`stage_allow`/`flow`/`cap_pct`）、`gates`、`hints`、`constraints`、`skipped`、`missing_fields`、
`unknown_reason`、`evidence`、`transition`、`history_days`。

- `decision_time` = 交易日 `15:00 Asia/Shanghai`（UTC `07:00Z`）；`available_at` 晚于它的行
  不进入该日及之前的计算。
- `facts_digest` / `decision_digest` 是 JSON 的 SHA-256，用于证据追溯；不是交易签名。
- `decision` 中的 `fact` 只含事实原始值；缺失字段用 `null`，不做零值填充。

### 当日新闻/电报联动（只读）

`GET /api/decision/news?date=YYYY-MM-DD&limit=8` 从本地已落库新闻/电报中读取指定交易日（缺省为上海当日）
的文章，按 `importance` 降序、发布时间降序返回：

- `items`：`id`、`source`（`cls`/`sina`/`tdx`）、`scope_key`、`title`、`published_at`、`summary`、`url`、
  `category`（财联社分类）、`news_category`（规则分类）、`importance`、`sentiment`、`kind`、`has_body`；
- `counts.by_category`：当日文章按规则分类的计数（最多 12 组）；
- `policy`：`read_only: true`、`external_model: false`、`orders: false` 与边界说明；
- `disclaimer`：新闻摘要仅作信息参考，不构成投资建议或交易指令。

该接口只读，不写库、不调用外部模型、不改变规则/参数/门控；决策页「今日」Tab 的「当日新闻与电报」面板
仅作上下文展示，不把新闻情绪或摘要作为规则输入。

## 数据写入与后续阶段

- **T1 网关汇总/自动调度/历史回填与本地导入（已完成）**：`POST /api/decision/facts/sync`
  在收盘后从本地网关汇总最新交易日事实与指数日线（单事务写库 + 审计，缺失/不完整字段留空并返回
  诊断）；可通过 `decision.fact.sync_enabled`/`decision.fact.sync_hour` 开启盘后自动调度
  （默认关闭、幂等跳过已有当日网关事实、`system` 审计）；`POST /api/decision/facts/backfill`
  支持按最多 60 个自然日的历史区间回填（默认跳过已有事实，历史大面数 `big_loss_count` 恒留空并
  报告诊断）；`POST /api/decision/facts/import` 支持显式 JSON 导入（单事务写库 + 审计，缺失字段
  不补造）。`market_stat` 已作为盘后汇总的概况自动补全（仅补当前交易日 F10 缺失的涨跌家数/
  成交额，不覆盖已有值、不补历史）；需要历史 `big_loss_count` 时仍需人工核对后通过导入提供
  或后续有历史全市场数据源再补。
- **T2–T4 分层事实与诊断规则（正式 v1，schema v22/v23）**：新增只读事实表
  `theme_daily_fact`、`stock_limit_daily`、`new_high_leader_daily`，支持
  `GET /api/decision/layers` 与 `POST /api/decision/layers/import`（显式本地 JSON 导入、
  单事务写入与 `decision.layer_facts.import` 审计、缺失字段留空与计数）；schema v22 为
  `stock_limit_daily` 追加可选 `theme_code`。数据页提供只读展示、导入面板与「T2–T4 规则诊断」
  面板；`GET /api/decision/layers/rules` 以正式 v1 规则/参数版本输出 R-L-01~04/R-T-01~04/R-S-01~02
  诊断结果与证据，R-S-03~07 未纳入 v1、固定 `not_enabled`，缺失输入/历史不足返回 `unknown` 且不视为通过。
  实测网关 `helpers.theme_strength_rank`/`helpers.shortline_indicators` 超时且部分字段无可靠来源，
  故不做网关同步；正式 v1 仍不接入 P0 动作许可/门控/摘要/回放/纸面/问答，后续接入须另升版本。
- P1 Phase A（已完成）：本地离线解释器、`research_*` 五张追加式表、引用/策略校验与研判
  API/UI；默认不接外部模型或网络，Agent 不写事实/规则/参数/门控。可选 OpenAI 兼容 provider
  （`decision.llm.*` + `ETDX_LLM_API_KEY`）已接入研判与只读问答，统一限流/冷却/每日预算与
  `llm_call_log`（schema v24），支持 `explain`/`digest` 模式及本地新闻/市场缓存上下文，输出仍受引用/政策校验约束。
- P2 Phase A/B（已完成）：D40 纸面回放（`decision_replays` schema v17、事前登记、双模式/
  双基准、分年与覆盖审计、历史页 UI、JSON/CSV 导出）与本地确定性盘后/盘前简报
  （`decision_briefs` schema v18，v25 扩展 `provider`/`citations_json` 与 provider 唯一键、
  手动生成、去重、可选定时调度与页面开关；外部模型增强手动失败不回退、定时失败回退本地）；
  P2 新闻/电报联动（已完成）：`GET /api/decision/news` 与今日页只读上下文面板，不参与规则计算。
- P3 Phase A（已完成）：本地受限只读问答（固定意图 + 规则/决策引用，无外部模型、无写入、
  无下单），可选 OpenAI 兼容模型问答（引用/政策校验，只读）；P3 Phase B（已完成）：本地规则事件提醒（只读派生 + 可选浏览器通知，无远程
  推送/Webhook/系统托盘）；P3 Phase C（已完成）：本地纸面组合（`decision_paper_positions`
  schema v19、手工仓位 CRUD、action cap 对照与展示常量提醒）；远程/系统级推送仍未开始，
  不自动下单。
- 个股只读事实联动（已完成，无新增迁移/表）：`stock_context` 从本地 F10 typed/raw 聚合 19 个分区，
  提供 `/api/decision/stocks/{code}` 与 `/diagnostics`（`S-D-01~07` 版本化诊断）只读接口；
  QA/研判/对比/流式/简报支持外部模型 `include_stock`+`stock_codes` 上下文与 `stock:` 引用白名单；
  前端提供「个股只读事实」面板与附加上下文开关。本地 provider 固定意图 `stock` 直接读取本地事实；
  `stock_detail_bodies` 不进入 LLM 上下文，仍由 `/api/data/f10/detail` 独立读取。
- D40 纸面回放是独立验收/研究工具，不混用旧 475 日校准 CSV 作为生产事实。

## 验证

```bash
# Rust 规则、研判与 API
cargo test --locked -p etdx-store
cargo test --locked -p etdx-console decision::tests api_decision::tests stock_context::tests llm_context::tests research::tests api_research::tests replay::tests api_replay::tests briefs::tests api_briefs::tests qa::tests api_qa::tests alerts::tests api_alerts::tests paper::tests api_paper::tests api_facts::tests api_layer_facts::tests api_layer_rules::tests layer_rules::tests facts_sync::tests facts_backfill::tests scheduler::tests
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings

# 前端
cd crates/etdx-console/web-src
npm run check
npm test
npm run build

# 文档镜像
.venv/bin/python scripts/package/sync_docs.py --check
.venv/bin/python -m mkdocs build --strict
```
