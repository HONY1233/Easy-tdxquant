import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { LayerFactsPanel } from "./layer-facts-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const layers = {
  source: "local",
  trade_date: "2026-04-02",
  themes: [
    {
      trade_date: "2026-04-02",
      theme_code: "2817",
      theme_name: "跨境支付CIPS",
      member_count: 18,
      limit_up_count: 4,
      lianban_count: 2,
      highest_ladder_level: 3,
      total_seal_amount: 58000000,
      turnover_wan_yi: 0.42,
      limit_up_reason: "政策催化",
      data_version: "manual-import-v1;import=manual-json",
      source_run_ids: null,
      available_at: "2026-04-02T07:00:00.000Z",
      captured_at: "2026-04-02T08:00:00.000Z",
    },
  ],
  stock_limits: [
    {
      trade_date: "2026-04-02",
      code: "sh600001",
      theme_code: "2817",
      limit_status: "sealed",
      limit_streak: 3,
      ladder_level: 3,
      limit_up_count: 4,
      seal_amount: 12000000,
      seal_to_float: 2.4,
      year_limit_up_days: 9,
      alignment: "same_day",
      data_version: "manual-import-v1;import=manual-json",
      source_run_ids: null,
      available_at: "2026-04-02T07:00:00.000Z",
      captured_at: "2026-04-02T08:00:00.000Z",
    },
  ],
  new_high_leaders: [
    {
      trade_date: "2026-04-02",
      board_code: "880001",
      board_name: "示例板块",
      new_high_member_count: 7,
      turnover_wan_yi: 1.25,
      leader_code: "sh600001",
      leader_name: "示例股",
      data_version: "manual-import-v1;import=manual-json",
      source_run_ids: null,
      available_at: "2026-04-02T07:00:00.000Z",
      captured_at: "2026-04-02T08:00:00.000Z",
    },
  ],
  counts: { themes: 1, stock_limits: 1, new_high_leaders: 1 },
  missing_fields: {
    themes: { turnover_wan_yi: 1 },
    stock_limits: {},
    new_high_leaders: {},
  },
  policy: {
    local_facts: true,
    affects_rules: false,
    external_model: false,
    orders: false,
    writes: [],
    boundary: "T2–T4 边界",
  },
  disclaimer: "分层事实仅用于确定性规则计算与研究。",
};

const imported = {
  source: "manual-json",
  themes_imported: 1,
  themes_created: 1,
  themes_updated: 0,
  stock_limits_imported: 1,
  stock_limits_created: 0,
  stock_limits_updated: 1,
  new_high_leaders_imported: 1,
  new_high_leaders_created: 1,
  new_high_leaders_updated: 0,
  trade_dates: ["2026-04-02"],
  missing_fields: { themes: {}, stock_limits: {}, new_high_leaders: {} },
  policy: {
    local_file_import: true,
    affects_rules: false,
    external_model: false,
    orders: false,
    writes: ["theme_daily_fact", "stock_limit_daily", "new_high_leader_daily"],
    boundary: "T2–T4 边界",
  },
  disclaimer: "分层事实仅用于确定性规则计算与研究。",
};

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <LayerFactsPanel />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("LayerFactsPanel", () => {
  it("lists stored T2–T4 layers and reports missing-field counts", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        calls.push(String(input));
        return jsonResponse(layers);
      }),
    );
    renderPanel();
    expect(await screen.findByText(/交易日 2026-04-02 · 题材 1 \/ 个股涨停 1 \/ 百日新高板块 1/)).toBeTruthy();
    expect(screen.getByText("题材缺失字段计数：turnover_wan_yi×1")).toBeTruthy();
    expect(screen.getByText("跨境支付CIPS")).toBeTruthy();
    expect(screen.getByText("sh600001")).toBeTruthy();
    expect(screen.getByText("示例板块")).toBeTruthy();
    expect(screen.getByText("规则诊断 v1 已就绪（未接动作许可）")).toBeTruthy();
    expect(calls).toContain("/api/decision/layers");
  });

  it("queries an explicit date and imports pasted JSON", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        calls.push({
          url,
          method,
          body: init?.body ? JSON.parse(String(init.body)) : undefined,
        });
        if (url.startsWith("/api/decision/layers/import")) return jsonResponse(imported);
        return jsonResponse(layers);
      }),
    );
    renderPanel();
    await screen.findByText(/交易日 2026-04-02/);
    fireEvent.change(screen.getByLabelText("分层事实日期"), { target: { value: "2026-04-01" } });
    await screen.findByText(/交易日 2026-04-02/);
    await waitFor(() =>
      expect(calls.some((call) => call.url === "/api/decision/layers?date=2026-04-01")).toBe(true),
    );

    const body = {
      themes: [
        {
          trade_date: "2026-04-02",
          theme_code: "2817",
          theme_name: "跨境支付CIPS",
        },
      ],
    };
    fireEvent.change(screen.getByLabelText("分层事实 JSON"), {
      target: { value: JSON.stringify(body) },
    });
    fireEvent.click(screen.getByRole("button", { name: "导入 T2–T4 事实" }));
    expect(
      await screen.findByText(/已导入分层事实：题材 1（新增 1，更新 0）、个股涨停 1（新增 0，更新 1）/),
    ).toBeTruthy();
    await waitFor(() =>
      expect(calls.filter((call) => call.method === "POST").length).toBe(1),
    );
    const post = calls.find((call) => call.method === "POST");
    expect(post).toEqual({
      url: "/api/decision/layers/import",
      method: "POST",
      body,
    });
  });

  it("reports JSON parse errors without posting", async () => {
    const fetchMock = vi.fn(async () => jsonResponse(layers));
    vi.stubGlobal("fetch", fetchMock);
    renderPanel();
    await screen.findByText(/交易日 2026-04-02/);
    const before = fetchMock.mock.calls.length;
    fireEvent.change(screen.getByLabelText("分层事实 JSON"), { target: { value: "{bad" } });
    fireEvent.click(screen.getByRole("button", { name: "导入 T2–T4 事实" }));
    expect(await screen.findByText(/JSON 解析失败/)).toBeTruthy();
    expect(fetchMock.mock.calls.length).toBe(before);
  });
});
