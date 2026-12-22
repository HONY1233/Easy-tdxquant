import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ReplayPanel } from "./replay-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const reportMetrics = (overrides: Record<string, unknown> = {}) => ({
  days: 3,
  cumulative_return_pct: -1.25,
  max_drawdown_pct: -5.0,
  sharpe: -0.42,
  avg_exposure_pct: 30.0,
  flat_days: 1,
  years: {
    "2025": {
      days: 1,
      cumulative_return_pct: 3.0,
      max_drawdown_pct: 0.0,
      sharpe: null,
      avg_exposure_pct: 30.0,
      flat_days: 0,
    },
    "2026": {
      days: 2,
      cumulative_return_pct: -4.13,
      max_drawdown_pct: -5.0,
      sharpe: -1.1,
      avg_exposure_pct: 30.0,
      flat_days: 1,
    },
  },
  ...overrides,
});

const detail = {
  run: {
    id: 3,
    from_date: "2025-12-31",
    to_date: "2026-01-06",
    pre_registration: "预期看到修复阶段占优；异常=未来函数或口径混算",
    rule_version: "rules-2026-12-20.1",
    param_version: "params-2026-12-20.1",
    created_at: "2026-01-07T01:00:00.000Z",
  },
  result: {
    header: "纸面回放 / 自洽性检验，不构成策略收益证明",
    disclaimer: "D40：不以跑赢指数作为规则接受标准，不承诺均值 alpha",
    rule_version: "rules-2026-12-20.1",
    param_version: "params-2026-12-20.1",
    range: {
      requested_from: "2025-12-31",
      requested_to: "2026-01-06",
      first_decision: "2025-12-31",
      last_decision: "2026-01-06",
    },
    counts: {
      facts_in_range: 4,
      decisions: 4,
      return_days: 3,
      unavailable: 0,
      missing_index_bar: 0,
      no_next_return: 1,
    },
    summary: {
      phase_counts: { REPAIR: 4 },
      quadrant_counts: { LOW_PROFIT: 4 },
      veto_tier_counts: { none: 4 },
      flow_counts: { hold: 4 },
      gate_counts: { "H-HEAT-01": { passed: 4 }, "R-M-04": { skipped: 4 } },
      hint_counts: {},
      allowed_action_days: { 新增: 0, 加仓: 0, 补仓: 0, 接力: 0, 持有: 4, 卖出: 4 },
      unknown_action_days: 1,
      skipped_rule_counts: { "R-M-04": 4 },
      data_status_counts: { complete: 4 },
      phase_quadrant_matrix: { REPAIR: { LOW_PROFIT: 4 } },
      transition_changed_days: 0,
      veto_active_days: 0,
    },
    evaluation: {
      methodology: {
        return_basis: "上证指数（sh000001）close-to-close，day i 收盘状态 → 下一交易日收益（T+1）；不计成本、滑点、选股",
        modes: {
          cap_tenth: "仓位 = 阶段 cap / 10（B 表单位=成；B1 试错 3 成 → 0.30）",
          overlay: "暴露 1.0；方向 veto 激活或 R-M-04 指数走弱锁触发时归零（0.0）",
        },
        metrics: "累计收益（复合）、最大回撤（收盘净值峰谷，负值）、夏普≈（日收益均值/样本标准差 × √242，rf=0）",
        annualization: 242,
        risk_free_rate: 0,
        year_grouping: "按决策日年份分年",
        separate_reporting: "cap_tenth 与 overlay 分开报、不混算；空仓与指数持有作为双基准",
      },
      baselines: {
        empty: reportMetrics({
          cumulative_return_pct: 0,
          max_drawdown_pct: 0,
          sharpe: null,
          avg_exposure_pct: 0,
          flat_days: 3,
        }),
        index_hold: reportMetrics({
          cumulative_return_pct: -1.0,
          max_drawdown_pct: -10.0,
          sharpe: -0.3,
          avg_exposure_pct: 100,
          flat_days: 0,
        }),
      },
      modes: {
        cap_tenth: reportMetrics(),
        overlay: reportMetrics({
          cumulative_return_pct: 2.5,
          max_drawdown_pct: -1.5,
          sharpe: 0.6,
          avg_exposure_pct: 50,
          flat_days: 1,
        }),
      },
    },
  },
};

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <ReplayPanel />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("ReplayPanel", () => {
  it("requires pre-registration, creates a replay and renders D40 sections", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    let created = false;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (method === "POST" && url === "/api/decision/replay") {
          created = true;
          return jsonResponse(detail, 201);
        }
        if (url === "/api/decision/replay/3") return jsonResponse(detail);
        if (url.startsWith("/api/decision/replay?")) {
          return jsonResponse({
            items: created
              ? [
                  {
                    run: detail.run,
                    metrics: {
                      decisions: 4,
                      return_days: 3,
                      cap_tenth_cumulative_return_pct: -1.25,
                      overlay_cumulative_return_pct: 2.5,
                      index_hold_cumulative_return_pct: -1.0,
                    },
                  },
                ]
              : [],
            total: created ? 1 : 0,
            limit: 20,
            rule_version: "rules-2026-12-20.1",
            param_version: "params-2026-12-20.1",
            header: detail.result.header,
            disclaimer: detail.result.disclaimer,
          });
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );

    renderPanel();
    expect(await screen.findByText("尚无回放登记")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "登记并运行回放" }));
    expect(screen.getByText(/请先填写事前登记/)).toBeTruthy();
    expect(calls.some((call) => call.method === "POST")).toBe(false);

    fireEvent.change(screen.getByLabelText("开始日期（可选）"), {
      target: { value: "2025-12-31" },
    });
    fireEvent.change(screen.getByLabelText("结束日期（可选）"), {
      target: { value: "2026-01-06" },
    });
    fireEvent.change(screen.getByLabelText(/事前登记（必填/), {
      target: { value: "  预期看到修复阶段占优；异常=未来函数或口径混算  " },
    });
    fireEvent.click(screen.getByRole("button", { name: "登记并运行回放" }));

    expect(
      await screen.findByText("预期看到修复阶段占优；异常=未来函数或口径混算"),
    ).toBeTruthy();
    const post = calls.find((call) => call.method === "POST");
    expect(post?.body).toEqual({
      from: "2025-12-31",
      to: "2026-01-06",
      pre_registration: "预期看到修复阶段占优；异常=未来函数或口径混算",
    });
    expect(screen.getByText("阶段 cap/10")).toBeTruthy();
    expect(screen.getByText("暴露 1.0 + veto/锁归零")).toBeTruthy();
    expect(screen.getByText("上证指数 100% 持有")).toBeTruthy();
    expect(screen.getAllByText(/-1\.25%/).length).toBeGreaterThan(0);
    expect(screen.getByText("+2.50%")).toBeTruthy();
    expect(screen.getByText("规则触发与覆盖审计")).toBeTruthy();
    expect(screen.getByText(/区间事实 4/)).toBeTruthy();
    expect(screen.getByText(/H-HEAT-01/)).toBeTruthy();
    expect(
      screen.getAllByText(/纸面回放 \/ 自洽性检验，不构成策略收益证明/).length,
    ).toBeGreaterThan(0);
    expect(screen.getAllByText(/#3 · 2025-12-31 → 2026-01-06/).length).toBeGreaterThan(0);
    expect(screen.getByRole("link", { name: "导出 JSON" }).getAttribute("href")).toBe(
      "/api/decision/replay/3/export?format=json",
    );
    expect(screen.getByRole("link", { name: "导出 CSV" }).getAttribute("href")).toBe(
      "/api/decision/replay/3/export?format=csv",
    );

    fireEvent.click(screen.getByText("分年指标（按决策日年份）"));
    expect(screen.getAllByText("2025").length).toBeGreaterThan(0);
    expect(screen.getAllByText("2026").length).toBeGreaterThan(0);
  });

  it("shows explicit backend errors without a fake replay result", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (init?.method === "POST") {
          return jsonResponse(
            {
              error: {
                code: "decision_replay_no_returns",
                message: "没有可计算的 T+1 指数收益",
                hint: "补齐 sh000001 日线后再试",
              },
            },
            409,
          );
        }
        if (url.startsWith("/api/decision/replay?")) {
          return jsonResponse({
            items: [],
            total: 0,
            limit: 20,
            rule_version: "rules-2026-12-20.1",
            param_version: "params-2026-12-20.1",
            header: detail.result.header,
            disclaimer: detail.result.disclaimer,
          });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );
    renderPanel();
    await screen.findByText("尚无回放登记");
    fireEvent.change(screen.getByLabelText(/事前登记（必填/), {
      target: { value: "预期看到修复阶段" },
    });
    fireEvent.click(screen.getByRole("button", { name: "登记并运行回放" }));
    expect(await screen.findByText("纸面回放失败")).toBeTruthy();
    expect(screen.getByText("没有可计算的 T+1 指数收益")).toBeTruthy();
    expect(screen.getByText("补齐 sh000001 日线后再试")).toBeTruthy();
    expect(screen.queryByText("双模式（分开报、不混算）")).toBeNull();
  });
});
