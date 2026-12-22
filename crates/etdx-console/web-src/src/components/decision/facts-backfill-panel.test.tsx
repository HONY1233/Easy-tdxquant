import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { FactsBackfillPanel } from "./facts-backfill-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const fact = {
  trade_date: "2026-04-01",
  up_count: 3000,
  down_count: 2000,
  limit_up_count: 32,
  limit_down_count: 16,
  broken_count: 21,
  broken_rate: 39.62,
  promotion_1to2: 0.4,
  promotion_2to3: 0.5,
  prev_limit_premium: 3.0,
  prev_lianban_premium: 1.0,
  max_ladder_height: 5,
  big_loss_count: null,
  heat_synthetic: 78.0,
  turnover_wan_yi: 1.8,
  index_pct: 0.6,
  data_version: "gateway-backfill-v1",
  source_run_ids: null,
  available_at: "2026-04-01T07:00:00.000Z",
  captured_at: "2026-04-03T08:00:00.000Z",
};

const successResponse = {
  source: "gateway",
  data_version: "gateway-backfill-v1",
  start_date: "2026-04-01",
  end_date: "2026-04-02",
  skip_existing: true,
  facts_imported: 1,
  facts_created: 1,
  facts_updated: 0,
  facts_skipped: 1,
  trade_dates: ["2026-04-01"],
  skipped_dates: ["2026-04-02"],
  items: [
    {
      trade_date: "2026-04-01",
      previous_trade_date: "2026-03-31",
      status: "created",
      fact,
      missing_core_fields: ["big_loss_count"],
      diagnostics: ["历史日期无全市场历史快照/准确历史股票池，big_loss_count 留空"],
      inputs: {
        index: {
          code: "000001",
          previous_trade_date: "2026-03-31",
          trade_date: "2026-04-01",
          previous_close: 3000.0,
          close: 3018.0,
          pct: 0.6,
        },
        ladder: {
          target_rows: 70,
          target_rows_after_exclusion: 53,
          previous_rows: 60,
          previous_rows_after_exclusion: 48,
          previous_data_available: true,
          limit_up: 32,
          broken: 21,
          limit_down: 16,
          previous_limit_up: 30,
          yesterday_limit_up_candidates: 28,
          yesterday_yizi_detected: 6,
          yesterday_yizi_unknown: 0,
          yesterday_non_yizi_sample: 22,
          yesterday_lianban_sample: 8,
        },
        universe: { historical: true, snapshots: 2, universe_available: false },
      },
    },
    {
      trade_date: "2026-04-02",
      previous_trade_date: "2026-04-01",
      status: "skipped_existing",
      fact: { ...fact, trade_date: "2026-04-02" },
      missing_core_fields: [],
      diagnostics: ["已存在该交易日事实，按 skip_existing 跳过；本次未覆盖"],
      inputs: null,
    },
  ],
  index_bars_imported: 2,
  index_dates: ["2026-03-31", "2026-04-01"],
  policy: {
    gateway_backfill: true,
    historical_big_loss_unavailable: true,
    affects_rules: false,
    external_model: false,
    orders: false,
    writes: ["market_daily_fact", "sh000001:kline_bars"],
    boundary: "T1 事实历史回填边界",
  },
  disclaimer: "历史回填数据仅用于确定性规则计算与回放研究。",
};

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <FactsBackfillPanel />
    </QueryClientProvider>,
  );
}

function fillDates() {
  fireEvent.change(screen.getByLabelText("开始日期"), { target: { value: "2026-04-01" } });
  fireEvent.change(screen.getByLabelText("结束日期"), { target: { value: "2026-04-02" } });
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("FactsBackfillPanel", () => {
  it("posts the selected range and renders per-day results and diagnostics", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url === "/api/decision/facts/backfill" && method === "POST") {
          return jsonResponse(successResponse);
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );
    renderPanel();
    fillDates();
    fireEvent.click(screen.getByRole("button", { name: "回填历史" }));

    expect(
      await screen.findByText(/已回填 2026-04-01 至 2026-04-02 · 新增 1 \/ 更新 0 \/ 跳过 1/),
    ).toBeTruthy();
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]).toEqual({
      url: "/api/decision/facts/backfill",
      method: "POST",
      body: {
        start_date: "2026-04-01",
        end_date: "2026-04-02",
        skip_existing: true,
      },
    });
    expect(screen.getByText(/指数日线 2 条/)).toBeTruthy();
    expect(screen.getByText("跳过（已存在）")).toBeTruthy();
    expect(screen.getByText(/缺失核心字段：大面家数/)).toBeTruthy();
    expect(
      screen.getByText(/诊断：历史日期无全市场历史快照\/准确历史股票池/),
    ).toBeTruthy();
    expect(screen.getByText("历史回填数据仅用于确定性规则计算与回放研究。")).toBeTruthy();
  });

  it("warns and sends skip_existing false when overwrite is unchecked", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url === "/api/decision/facts/backfill" && method === "POST") {
          return jsonResponse(successResponse);
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );
    renderPanel();
    fireEvent.click(screen.getByLabelText("跳过已有事实"));
    expect(await screen.findByText(/已关闭“跳过已有事实”/)).toBeTruthy();
    fillDates();
    fireEvent.click(screen.getByRole("button", { name: "回填历史" }));
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0].body).toEqual({
      start_date: "2026-04-01",
      end_date: "2026-04-02",
      skip_existing: false,
    });
  });

  it("shows validation errors with the server hint", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse(
          {
            error: {
              code: "backfill_range_too_large",
              message: "单次历史回填区间不能超过 60 个自然日",
              hint: "拆分日期区间后分批回填；本次未写入任何数据",
            },
          },
          400,
        ),
      ),
    );
    renderPanel();
    fillDates();
    fireEvent.click(screen.getByRole("button", { name: "回填历史" }));
    expect(await screen.findByText("单次历史回填区间不能超过 60 个自然日")).toBeTruthy();
    expect(screen.getByText(/拆分日期区间后分批回填/)).toBeTruthy();
  });
});
