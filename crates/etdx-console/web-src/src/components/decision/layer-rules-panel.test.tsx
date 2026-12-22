import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { LayerRulesPanel } from "./layer-rules-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const rulesResponse = {
  source: "local",
  trade_date: "2026-04-02",
  rule_version: "layer-rules-draft-2026-12-22.1",
  param_version: "layer-params-draft-2026-12-22.1",
  diagnostic_only: true,
  policy: {
    diagnostic_only: true,
    affects_rules: false,
    affects_gates: false,
    external_model: false,
    orders: false,
  },
  inputs: {
    themes: 1,
    stock_limits: 1,
    new_high_leaders: 1,
    market_context_available: false,
  },
  rules: [
    {
      rule_id: "R-L-01",
      name: "集群识别",
      layer: "主线层",
      status: "computed",
      summary: "主集群：进攻；次集群：无（草案关键词归属）",
      output: { primary: { cluster: "进攻" } },
      missing_inputs: [],
      missing_definitions: ["集群关键词表与归属规则为草案默认值，待校准"],
      reasons: [],
    },
    {
      rule_id: "R-L-02",
      name: "场景判定",
      layer: "主线层",
      status: "unknown",
      summary: "缺少当日或前一交易日 T1 成交额，无法判断量能变化",
      output: {},
      missing_inputs: ["market_daily_fact.turnover_wan_yi"],
      missing_definitions: [],
      reasons: [],
    },
    {
      rule_id: "R-S-03",
      name: "价格与失效条件",
      layer: "个股层",
      status: "not_enabled",
      summary: "计划/价格与失效条件输入未接入 T2–T4 事实层，规则暂未启用",
      output: {},
      missing_inputs: ["plan/quote/pool inputs outside T2–T4 facts"],
      missing_definitions: [],
      reasons: [],
    },
  ],
  missing_inputs: ["market_daily_fact.turnover_wan_yi", "plan/quote/pool inputs outside T2–T4 facts"],
  disclaimer: "T2–T4 规则为诊断草案，不参与动作许可。",
};

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <LayerRulesPanel />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("LayerRulesPanel", () => {
  it("renders diagnostic rule statuses, evidence and missing inputs", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        calls.push(String(input));
        return jsonResponse(rulesResponse);
      }),
    );
    renderPanel();

    expect(await screen.findByText(/交易日 2026-04-02 · 3 条规则/)).toBeTruthy();
    expect(screen.getAllByText("诊断草案 · 未接入动作许可").length).toBeGreaterThan(0);
    expect(screen.getByText("主集群：进攻；次集群：无（草案关键词归属）")).toBeTruthy();
    expect(screen.getAllByText("UNKNOWN").length).toBeGreaterThan(0);
    expect(screen.getByText("未启用")).toBeTruthy();
    expect(screen.getAllByText(/缺失输入：/).length).toBeGreaterThan(0);
    expect(screen.getByText(/全局缺失输入：/)).toBeTruthy();
    expect(screen.getAllByText("查看证据").length).toBeGreaterThan(0);
    expect(calls).toContain("/api/decision/layers/rules");
  });

  it("queries an explicit date", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        calls.push(String(input));
        return jsonResponse(rulesResponse);
      }),
    );
    renderPanel();
    await screen.findByText(/交易日 2026-04-02/);
    fireEvent.change(screen.getByLabelText("规则诊断日期"), {
      target: { value: "2026-04-01" },
    });
    await waitFor(() =>
      expect(calls).toContain("/api/decision/layers/rules?date=2026-04-01"),
    );
  });
});
