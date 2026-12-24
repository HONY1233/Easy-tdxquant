import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";

import { DecisionView } from "./decision";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const fact = {
  trade_date: "2026-04-02",
  up_count: 3000,
  down_count: 2000,
  limit_up_count: 60,
  limit_down_count: 10,
  broken_count: 20,
  broken_rate: 20,
  promotion_1to2: 0.4,
  promotion_2to3: 0.35,
  prev_limit_premium: 1.9,
  prev_lianban_premium: 2.4,
  max_ladder_height: 3,
  big_loss_count: 30,
  heat_synthetic: 65,
  turnover_wan_yi: null,
  index_pct: 0.6,
  data_version: "v-1",
  source_run_ids: "1",
  available_at: "2026-04-02T07:00:00.000Z",
  captured_at: "2026-04-02T07:01:00.000Z",
};

const decision = {
  trade_date: "2026-04-02",
  as_of: "2026-04-02T07:00:00.000Z",
  decision_time: "2026-04-02T07:00:00.000Z",
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
  data_version: "v-1",
  facts_digest: `sha256:${"a".repeat(64)}`,
  decision_digest: `sha256:${"b".repeat(64)}`,
  data_status: "partial",
  fact,
  phase: {
    code: "REPAIR",
    label: "修复",
    status: "computed",
    band: "B1",
    band_label: "试错",
    cap_pct: 3,
    hi60: true,
    stage_window: 60,
    reason: "修复保持：未触发转冰点或发酵条件",
  },
  direction: {
    code: "PROFIT",
    label: "赚钱",
    status: "computed",
    signals: [
      { field: "prev_limit_premium", label: "昨日涨停溢价", value: 1.9, positive: true },
      { field: "prev_lianban_premium", label: "昨日连板溢价", value: 2.4, positive: true },
      { field: "big_loss_count_change", label: "大面家数收敛", value: 10, positive: true },
    ],
    positive_count: 3,
    strong_signal: false,
    strong_reason: "方向=赚钱：方向 veto 为空",
    reason: "3 项方向指标中 3 项为正（≥2 → 赚钱，否则亏钱）",
  },
  position: {
    code: "LOW",
    label: "低位",
    status: "computed",
    ratio: 0.5,
    current: 3,
    peak: 6,
    anchor_date: "2026-04-01",
    threshold: 0.8,
    reason: "当前最高板 / 冰点锚以来峰值 = 0.5；< 0.8",
  },
  quadrant: {
    code: "LOW_PROFIT",
    label: "低位赚钱",
    status: "computed",
    reason: "赚钱 × 低位",
  },
  veto: {
    tier: "none",
    label: "无 veto",
    actions: [],
    strong_signal: false,
    reason: "方向=赚钱：veto = ∅",
  },
  action: {
    allowed: ["持有", "卖出"],
    forbidden: ["新增", "加仓", "补仓", "接力"],
    stage_allow: ["新增", "持有", "卖出"],
    flow: "hold",
    flow_label: "可持有",
    cap_pct: 3,
    status: "partial",
    reason: "修复 阶段 allow=新增、持有、卖出 ∧ (¬veto) ∧ (¬硬门) → 允许 持有、卖出",
    unknown_reason: ["硬门存在 skipped：不新增风险，仅保留持有/卖出"],
  },
  gates: [
    {
      rule_id: "H-HEAT-01",
      name: "高风险硬门：炸板率",
      status: "passed",
      value: 20,
      threshold: 45,
      reason: "炸板率 20 ≤ 45，未触发",
      audit: {},
    },
    {
      rule_id: "R-M-04",
      name: "系统性风险门：指数走弱锁",
      status: "skipped",
      value: null,
      threshold: null,
      reason: "缺少上证指数日线（sh000001）或最低/收盘价；硬门不可判定（不得默认通过）",
      audit: {},
    },
  ],
  hints: [
    {
      rule_id: "H-HEAT-02",
      name: "描述提示：2进3晋级率",
      status: "clear",
      value: 0.35,
      threshold: 0,
      note: "仅描述层提示，不是硬门、不改变动作许可（D35）",
    },
    {
      rule_id: "H-HEAT-03",
      name: "描述提示：涨跌家数广度",
      status: "clear",
      value: 0.6,
      threshold: 0.2,
      note: "仅描述层提示，不是硬门、不改变动作许可（D35）",
    },
  ],
  constraints: {
    total_cap_pct: 3,
    single_stock_cap_pct: 30,
    single_stock_board_cap_pct: 20,
    holdings_min: 3,
    holdings_max: 5,
    same_theme_no_stack: true,
  },
  skipped: [
    {
      rule_id: "R-M-04",
      code: "missing_index_context",
      detail: "缺少上证指数日线（sh000001）或最低/收盘价",
    },
  ],
  missing_fields: ["turnover_wan_yi"],
  unknown_reason: ["硬门存在 skipped：不新增风险，仅保留持有/卖出"],
  evidence: [
    {
      rule_id: "R-E-01",
      title: "方向判定",
      fields: ["prev_limit_premium", "prev_lianban_premium", "big_loss_count"],
      summary: "3 项方向指标中 3 项为正（≥2 → 赚钱，否则亏钱）",
    },
  ],
  transition: {
    previous_phase: "ICE",
    previous_quadrant: "LOW_PROFIT",
    previous_veto_tier: "none",
    axis_flip_evidence: ["phase:ICE→REPAIR"],
    changed: true,
  },
  history_days: 10,
};

const stockPayload = {
  code: "000034",
  as_of_date: "2026-04-02",
  context_version: "stock-context-v1",
  availability: {
    decision_date: "2026-04-02",
    rule: "本地已落库个股事实仅在业务日期与抓取日期均不晚于 as_of_date 时才可用；缺失与仅原始行显式标记，不补值、不触网",
  },
  sections: [
    {
      section: "profile",
      status: "present",
      total_rows: 1,
      note: null,
      items: [
        {
          citation: "stock:000034:profile:latest",
          code: "000034",
          section: "profile",
          key: "latest",
          date: "2026-04-01",
          text: "公司概况 名称=测试公司",
          source: "f10.company_profile",
          fetched_at: "2026-04-02T01:00:00.000Z",
          run_id: 7,
        },
      ],
    },
    {
      section: "northbound",
      status: "missing",
      total_rows: 0,
      note: "本地无已落库 typed 事实，不补值",
      items: [],
    },
  ],
  citations: ["stock:000034:profile:latest"],
  missing_sections: ["northbound"],
  raw_only_sections: [],
  raw_rows_count: 0,
  raw_sections: [],
  diagnostics: {
    rule_version: "stock-diag-rules-2026-12-24.1",
    param_version: "stock-diag-params-2026-12-24.1",
    diagnostic_only: true,
    rules: [
      {
        rule_id: "S-D-01",
        name: "治理与担保观察",
        status: "observed",
        missing_inputs: ["governance", "guarantees"],
      },
    ],
    missing_inputs: ["governance", "guarantees", "northbound"],
  },
  policy: {
    read_only: true,
    local_only: true,
    external_model: false,
    diagnostic_only: true,
    affects_rules: false,
    affects_gates: false,
    affects_orders: false,
    affects_paper: false,
    orders: false,
  },
  disclaimer:
    "本地个股事实上下文仅用于只读展示与引用，不构成投资建议、不提供交易指令；不修改规则、参数、门控、订单、纸面或回放状态；缺失与仅原始行不做猜测或补值。",
};

const dayPayload = {
  decision,
  index_context: { code: "sh000001", bars: 0, available: false },
  evaluated_rows: 10,
  excluded_unavailable: 0,
};

const historyPayload = {
  items: [
    {
      trade_date: "2026-04-02",
      as_of: "2026-04-02T07:00:00.000Z",
      decision_time: "2026-04-02T07:00:00.000Z",
      data_status: "partial",
      phase: { code: "REPAIR", label: "修复", band: "B1", cap_pct: 3 },
      direction: { code: "PROFIT", label: "赚钱" },
      position: { code: "LOW", label: "低位" },
      quadrant: { code: "LOW_PROFIT", label: "低位赚钱" },
      veto: { tier: "none", label: "无 veto" },
      action: { allowed: ["持有", "卖出"], flow: "hold", flow_label: "可持有", status: "partial", cap_pct: 3 },
      gates: [
        { rule_id: "H-HEAT-01", status: "passed", reason: "ok" },
        { rule_id: "R-M-04", status: "skipped", reason: "missing index" },
      ],
      skipped_count: 1,
      facts_digest: decision.facts_digest,
      decision_digest: decision.decision_digest,
    },
  ],
  total: 1,
  offset: 0,
  limit: 30,
  unavailable: 0,
  from: null,
  to: null,
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
};

const rulesPayload = {
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
  params: {
    stage_window: 60,
    pos_h60_threshold: 0.8,
    position_threshold: 0.8,
    high_broken_rate_pct: 45,
    breadth_min: 0.2,
    ice_zt_max: 30,
    cluster_gap_days: 3,
    break_confirm_days: 2,
    kp_confirm_lag: 4,
  },
  actions_order: ["新增", "加仓", "补仓", "接力", "持有", "卖出"],
  rules: [
    {
      rule_id: "R-E-01",
      name: "方向判定",
      layer: "效应层",
      status: "active",
      summary: "方向按三项指标的 ≥2 项判定。",
      missing_behavior: "UNKNOWN，flow 只减不增",
    },
    {
      rule_id: "R-M-05",
      name: "M4 四相位状态机",
      layer: "市场层",
      status: "active",
      summary: "PRE / 冰点 / 修复 / 发酵 / 退潮。",
      missing_behavior: "PRE 约束 UNKNOWN",
    },
    {
      rule_id: "R-E-06",
      name: "阶段重判",
      layer: "效应层",
      status: "suspended",
      summary: "D39 后无分歧阶段，当前挂起。",
      missing_behavior: "不参与动作许可",
    },
    {
      rule_id: "H-HEAT-02",
      name: "2进3晋级率提示",
      layer: "描述层",
      status: "descriptive",
      summary: "仅描述提示。",
      missing_behavior: "缺失 → unknown",
    },
    {
      rule_id: "R-M-01",
      name: "环境状态与三区",
      layer: "市场层",
      status: "not_enabled",
      summary: "仅描述。",
      missing_behavior: "未启用",
    },
  ],
  phase_bands: [
    { phase: "PRE", label: "PRE", status: "unknown", band: null, band_label: null, cap_pct: null, note: "约束 UNKNOWN" },
    { phase: "ICE", label: "冰点", status: "active", band: "B0", band_label: "冻结", cap_pct: 0, note: "冻结" },
    { phase: "REPAIR", label: "修复", status: "active", band: "B1", band_label: "试错", cap_pct: 3, note: "试错仓" },
    { phase: "FERMENT", label: "发酵", status: "active", band: "B2", band_label: "确认", cap_pct: 5, note: "确认仓" },
    { phase: "EBB", label: "退潮", status: "active", band: "B6", band_label: "切换", cap_pct: 1, note: "切换仓" },
  ],
  stage_allow: {
    PRE: [],
    ICE: ["卖出"],
    REPAIR: ["新增", "持有", "卖出"],
    FERMENT: ["新增", "加仓", "补仓", "接力", "持有", "卖出"],
    EBB: ["新增", "持有", "卖出"],
  },
  gate_policy: { skipped: "仅保留持有/卖出；不默认通过，不新增风险" },
  disabled_bands: ["B3", "B4", "B5"],
  description_labels: [{ id: "hi3", note: "高潮/分歧仅描述标签，不是阶段。" }],
  manual_red_lines: [
    { id: "退潮期", note: "未编码为判定式，需人工核对" },
    { id: "连板断层", note: "未编码为判定式，需人工核对" },
    { id: "题材一日游", note: "未编码为判定式，需人工核对" },
  ],
  not_enabled: [{ group: "T2–T4 事件/题材规则", note: "尚未编码" }],
  constraints: { note: "单票/持仓约束为展示常量" },
  notes: ["AI 解释层不得改参数或下单。"],
};

const readinessPayload = {
  state: "ready",
  ready: true,
  full_gate_ready: false,
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
  market_fact: {
    count: 10,
    latest_trade_date: "2026-04-02",
    latest_available_at: "2026-04-02T07:00:00.000Z",
    latest_core_complete: false,
    missing_core_fields: ["turnover_wan_yi"],
    note: "T1 事实只来自已落库数据。",
  },
  index_context: {
    code: "sh000001",
    bars: 0,
    latest_trade_date: null,
    available: false,
    note: "缺失时相关分支标记 skipped。",
  },
  pending: [
    { rule_id: "R-E-06", status: "suspended", note: "挂起" },
    { rule_id: "三红线", status: "manual", note: "需人工核对" },
  ],
  limitations: ["P0 只读市场层 T1 规则。"],
};

function renderDecision() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/decision"]}>
        <DecisionView />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

function stubApi(calls: { url: string }[], overrides: { day?: () => Response } = {}) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      calls.push({ url });
      if (url === "/api/settings") {
        return jsonResponse({
          items: [
            { key: "decision.brief.post_close_enabled", value: false, type: "bool", restart_required: false },
            { key: "decision.brief.post_close_hour", value: 16, type: "int", restart_required: false },
            { key: "decision.brief.pre_open_enabled", value: false, type: "bool", restart_required: false },
            { key: "decision.brief.pre_open_hour", value: 8, type: "int", restart_required: false },
          ],
          restart_pending: false,
        });
      }
      if (url.startsWith("/api/decision/briefs?")) {
        return jsonResponse({
          items: [],
          total: 0,
          limit: 20,
          kind: null,
          source: "local_deterministic",
          external_model: false,
        });
      }
      if (url.startsWith("/api/decision/replay?")) {
        return jsonResponse({
          items: [],
          total: 0,
          limit: 20,
          rule_version: "rules-2026-12-20.1",
          param_version: "params-2026-12-20.1",
          header: "纸面回放 / 自洽性检验，不构成策略收益证明",
          disclaimer: "D40：不以跑赢指数作为规则接受标准，不承诺均值 alpha",
        });
      }
      if (url.startsWith("/api/decision/research")) {
        return jsonResponse({
          items: [],
          total: 0,
          trade_date: null,
          limit: 20,
          provider: "local_explainer",
          external_model: false,
        });
      }
      if (url.startsWith("/api/decision/alerts")) {
        return jsonResponse({
          trade_date: "2026-04-02",
          alerts: [],
          counts: { critical: 0, warning: 0, info: 0, total: 0 },
          rule_version: "rules-2026-12-20.1",
          param_version: "params-2026-12-20.1",
          decision_digest: decision.decision_digest,
          policy: {
            read_only: true,
            external_model: false,
            orders: false,
            delivery: "local_page_and_browser_notification",
            boundary: "本地规则事件提醒只读派生，不调用外部模型。",
          },
          disclaimer: "本提醒由本地确定性规则只读派生，不构成投资建议、不提供交易指令。",
        });
      }
      if (url.startsWith("/api/decision/news")) {
        return jsonResponse({
          trade_date: "2026-04-02",
          items: [
            {
              id: 1,
              source: "cls",
              scope_key: "news:cls:red",
              title: "半导体产业链电报",
              published_at: "2026-04-02 09:30:00",
              summary: "相关摘要",
              url: "https://www.cls.cn/detail/1",
              category: "red",
              news_category: "news.macro.data",
              importance: 2,
              sentiment: null,
              kind: "telegraph",
              has_body: true,
            },
          ],
          total: 1,
          returned: 1,
          counts: { by_category: [{ category: "news.macro.data", count: 1 }] },
          policy: {
            read_only: true,
            external_model: false,
            orders: false,
            note: "新闻/电报仅作为本地只读上下文展示，不参与规则计算、不改参数、不下单。",
          },
          disclaimer: "新闻摘要来自本地已落库数据，仅作信息参考，不构成投资建议或交易指令。",
        });
      }
      if (url.startsWith("/api/decision/stocks/")) {
        return jsonResponse(stockPayload);
      }
      if (url.endsWith("/api/workbench/gates")) {
        return jsonResponse({
          source: "local",
          generated_at: "2026-04-02T07:00:00.000Z",
          trade_date: "2026-04-02",
          rule_version: "test",
          gates: [],
        });
      }
      if (url.startsWith("/api/decision/day")) {
        if (overrides.day) return overrides.day();
        return jsonResponse(dayPayload);
      }
      if (url.startsWith("/api/decision/history")) return jsonResponse(historyPayload);
      if (url.endsWith("/api/decision/rules")) return jsonResponse(rulesPayload);
      if (url.endsWith("/api/decision/readiness")) return jsonResponse(readinessPayload);
      if (url.startsWith("/api/decision/layers/rules")) {
        return jsonResponse({
          source: "local",
          trade_date: "2026-04-02",
          rule_version: "layer-rules-2026-12-22.1",
          param_version: "layer-params-2026-12-22.1",
          diagnostic_only: true,
          policy: {
            diagnostic_only: true,
            affects_rules: false,
            affects_gates: false,
            external_model: false,
            orders: false,
          },
          inputs: { themes: 0, stock_limits: 0, new_high_leaders: 0, market_context_available: false },
          rules: [],
          missing_inputs: [],
          disclaimer: "T2–T4 规则 v1 为正式诊断层。",
        });
      }
      if (url.startsWith("/api/decision/layers")) {
        return jsonResponse({
          source: "local",
          trade_date: null,
          themes: [],
          stock_limits: [],
          new_high_leaders: [],
          counts: { themes: 0, stock_limits: 0, new_high_leaders: 0 },
          missing_fields: { themes: {}, stock_limits: {}, new_high_leaders: {} },
          policy: {
            local_facts: true,
            affects_rules: false,
            external_model: false,
            orders: false,
            writes: [],
            boundary: "T2–T4 边界",
          },
          disclaimer: "分层事实仅用于确定性规则计算与研究。",
        });
      }
      throw new Error(`unexpected ${url}`);
    }),
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("DecisionView", () => {
  it("renders the server decision, gates, missing fields and evidence drawer", async () => {
    const calls: { url: string }[] = [];
    stubApi(calls);
    renderDecision();

    expect(screen.getByRole("heading", { name: "交易决策台" })).toBeTruthy();
    expect(await screen.findByText("修复保持：未触发转冰点或发酵条件")).toBeTruthy();
    expect(screen.getByText("允许与禁止动作")).toBeTruthy();
    expect(screen.getAllByText("可持有").length).toBeGreaterThan(0);
    expect(screen.getAllByText("总仓上限 3 成（30%）").length).toBeGreaterThan(0);
    expect(screen.getAllByText("跳过（不默认通过）").length).toBeGreaterThan(0);
    expect(screen.getByText(/缺失字段（不默认补零/)).toBeTruthy();
    expect(screen.getByText(/成交额/)).toBeTruthy();
    expect(screen.getAllByText(/方向 Veto/).length).toBeGreaterThan(0);
    expect(await screen.findByText("半导体产业链电报")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "查看证据与事实" }));
    const dialog = await screen.findByRole("dialog", { name: /2026-04-02 决策证据与事实/ });
    expect(within(dialog).getByText("输入事实快照")).toBeTruthy();
    expect(within(dialog).getByText("规则证据")).toBeTruthy();
    expect(within(dialog).getAllByText(/missing_index_context/).length).toBeGreaterThan(0);
    expect(within(dialog).getAllByText(/1 条/).length).toBeGreaterThanOrEqual(1);

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("switches tabs with keyboard, filters history and opens a day", async () => {
    const calls: { url: string }[] = [];
    stubApi(calls);
    renderDecision();

    const todayTab = await screen.findByRole("tab", { name: "今日" });
    await waitFor(() => expect(todayTab.getAttribute("aria-selected")).toBe("true"));
    todayTab.focus();
    fireEvent.keyDown(todayTab, { key: "ArrowRight" });
    const researchTab = screen.getByRole("tab", { name: "研判" });
    await waitFor(() => expect(researchTab.getAttribute("aria-selected")).toBe("true"));
    researchTab.focus();
    fireEvent.keyDown(researchTab, { key: "ArrowRight" });
    const historyTab = screen.getByRole("tab", { name: "历史" });
    await waitFor(() => expect(historyTab.getAttribute("aria-selected")).toBe("true"));
    expect(historyTab.tabIndex).toBe(0);

    const row = await screen.findByText("低位赚钱");
    expect(row).toBeTruthy();
    expect(calls.some((call) => call.url === "/api/decision/history?limit=30")).toBe(true);

    fireEvent.change(screen.getByLabelText("开始日期"), { target: { value: "2026-04-01" } });
    fireEvent.change(screen.getByLabelText("结束日期"), { target: { value: "2026-04-02" } });
    fireEvent.click(screen.getByRole("button", { name: "查询" }));
    await waitFor(() =>
      expect(
        calls.some(
          (call) => call.url === "/api/decision/history?from=2026-04-01&to=2026-04-02&limit=30",
        ),
      ).toBe(true),
    );

    fireEvent.click(await screen.findByRole("button", { name: "查看当日" }));
    const dateInput = (await screen.findByLabelText("交易日")) as HTMLInputElement;
    expect(dateInput.value).toBe("2026-04-02");
    await waitFor(() =>
      expect(calls.some((call) => call.url === "/api/decision/day?date=2026-04-02")).toBe(true),
    );
    expect(screen.getByRole("tab", { name: "今日" }).getAttribute("aria-selected")).toBe("true");
  });

  it("shows rule catalog, suspended and manual items", async () => {
    const calls: { url: string }[] = [];
    stubApi(calls);
    renderDecision();
    await screen.findByText("修复保持：未触发转冰点或发酵条件");

    fireEvent.click(screen.getByRole("tab", { name: "规则" }));
    expect(await screen.findByText("M4 四相位状态机")).toBeTruthy();
    expect(screen.getAllByText("挂起").length).toBeGreaterThan(0);
    expect(screen.getByText("阶段重判")).toBeTruthy();
    expect(screen.getAllByText("未启用").length).toBeGreaterThan(0);
    expect(screen.getByText("阶段原始 allow（合取前，P0 保守口径）")).toBeTruthy();
    expect(screen.getByText("B3")).toBeTruthy();
    expect(screen.getByText("B4")).toBeTruthy();
    expect(screen.getByText("B5")).toBeTruthy();
    expect(screen.getAllByText("人工核对").length).toBe(3);
    expect(screen.getAllByText(/不得改参数/).length).toBeGreaterThan(0);
  });

  it("shows readiness gaps, index-context absence and pending items", async () => {
    const calls: { url: string }[] = [];
    stubApi(calls);
    renderDecision();
    await screen.findByText("修复保持：未触发转冰点或发酵条件");

    fireEvent.click(screen.getByRole("tab", { name: "数据" }));
    expect(await screen.findByText("T1 市场日事实")).toBeTruthy();
    expect(screen.getByText("指数上下文")).toBeTruthy();
    expect(screen.getByText(/缺失核心字段/)).toBeTruthy();
    expect(screen.getByText("T1 事实就绪")).toBeTruthy();
    expect(screen.getByText("硬门输入不完整")).toBeTruthy();
    expect(screen.getByText(/kline_bars 中 sh000001 的日线/)).toBeTruthy();
  });

  it("shows a no-data error without inventing a decision", async () => {
    const calls: { url: string }[] = [];
    stubApi(calls, {
      day: () =>
        jsonResponse(
          {
            error: {
              code: "decision_no_data",
              message: "尚无市场日事实（market_daily_fact）",
              hint: "决策台只读取已落库的 T1 事实，不生成模拟数据",
            },
          },
          404,
        ),
    });
    renderDecision();

    expect(await screen.findByText("尚无市场日事实（market_daily_fact）")).toBeTruthy();
    expect(screen.getByText("决策台只读取已落库的 T1 事实，不生成模拟数据")).toBeTruthy();
    expect(screen.queryByText("允许与禁止动作")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "查看数据就绪" }));
    expect(await screen.findByText("T1 市场日事实")).toBeTruthy();
  });

  it("shows the read-only stock facts entry and loads facts for the selected decision date", async () => {
    const calls: { url: string }[] = [];
    stubApi(calls);
    renderDecision();
    expect(await screen.findByText("修复保持：未触发转冰点或发酵条件")).toBeTruthy();
    expect(screen.getByText("个股只读事实")).toBeTruthy();
    expect(screen.getByText("未选择个股")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("交易日"), { target: { value: "2026-04-02" } });
    fireEvent.change(screen.getByLabelText("个股代码"), { target: { value: "000034" } });
    fireEvent.click(screen.getByRole("button", { name: "查看个股事实" }));

    await waitFor(() =>
      expect(calls.some((call) => call.url === "/api/decision/stocks/000034?date=2026-04-02")).toBe(true),
    );
    expect(await screen.findByText("公司概况 名称=测试公司")).toBeTruthy();
    expect(screen.getByText(/source=f10\.company_profile/)).toBeTruthy();
    expect(screen.getByText(/缺失分区（不补值）：北向持股/)).toBeTruthy();
    expect(screen.getByText(/不影响规则、硬门、订单、纸面或回放/)).toBeTruthy();
  });
});
