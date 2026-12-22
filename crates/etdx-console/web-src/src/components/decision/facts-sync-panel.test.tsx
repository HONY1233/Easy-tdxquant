import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { FactsSyncPanel } from "./facts-sync-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const successResponse = {
  source: "gateway",
  trade_date: "2026-04-02",
  previous_trade_date: "2026-04-01",
  fact: {
    trade_date: "2026-04-02",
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
    big_loss_count: 28,
    heat_synthetic: 78.0,
    turnover_wan_yi: 1.8,
    index_pct: 0.6,
    data_version: "gateway-sync-v1",
    source_run_ids: null,
    available_at: "2026-04-02T07:00:00.000Z",
    captured_at: "2026-04-02T08:00:00.000Z",
  },
  facts_imported: 1,
  facts_created: 1,
  facts_updated: 0,
  trade_dates: ["2026-04-02"],
  index_bars_imported: 2,
  index_dates: ["2026-04-01", "2026-04-02"],
  missing_core_fields: ["turnover_wan_yi", "broken_rate"],
  diagnostics: ["昨日连板样本快照不完整，prev_lianban_premium 留空"],
  inputs: {
    index: {
      code: "sh000001",
      previous_trade_date: "2026-04-01",
      trade_date: "2026-04-02",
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
    universe: {
      a_shares: 5400,
      suspended: 12,
      active: 5388,
      big_loss_sample: 5375,
      snapshots: 5388,
      missing_snapshots: 0,
      unusable_snapshots: 0,
    },
  },
  available_at: "2026-04-02T07:00:00.000Z",
  captured_at: "2026-04-02T08:00:00.000Z",
  data_version: "gateway-sync-v1",
  policy: {
    gateway_sync: true,
    affects_rules: false,
    external_model: false,
    orders: false,
    session_gate: true,
    writes: ["market_daily_fact", "sh000001:kline_bars"],
    boundary: "T1 事实网关汇总边界",
  },
  disclaimer: "网关汇总数据仅用于确定性规则计算。",
};

function settingsItems(
  enabled = false,
  hour = 16,
): { key: string; value: unknown; type: string; restart_required: boolean }[] {
  return [
    {
      key: "decision.fact.sync_enabled",
      value: enabled,
      type: "bool",
      restart_required: false,
    },
    {
      key: "decision.fact.sync_hour",
      value: hour,
      type: "int",
      restart_required: false,
    },
  ];
}

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <FactsSyncPanel />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("FactsSyncPanel", () => {
  it("posts to the gateway sync endpoint and renders diagnostics", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url === "/api/settings" && method === "GET") {
          return jsonResponse({ items: settingsItems(), restart_pending: false });
        }
        if (url === "/api/decision/facts/sync" && method === "POST") {
          return jsonResponse(successResponse);
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );
    renderPanel();

    fireEvent.click(screen.getByRole("button", { name: "汇总最新交易日" }));

    expect(await screen.findByText(/已汇总 2026-04-02（上一交易日 2026-04-01）/)).toBeTruthy();
    await waitFor(() =>
      expect(calls.some((call) => call.url === "/api/decision/facts/sync")).toBe(true),
    );
    const syncCall = calls.find((call) => call.url === "/api/decision/facts/sync");
    expect(syncCall).toEqual({
      url: "/api/decision/facts/sync",
      method: "POST",
      body: undefined,
    });
    expect(screen.getByText(/新增事实 · 指数日线 2 条/)).toBeTruthy();
    expect(screen.getByText(/上证涨跌幅 \+0\.60%/)).toBeTruthy();
    expect(screen.getByText(/昨日涨停候选 28（一字 6，未判定 0）/)).toBeTruthy();
    expect(screen.getByText(/缺失核心字段：成交额、炸板率/)).toBeTruthy();
    expect(screen.getByText(/诊断：昨日连板样本快照不完整/)).toBeTruthy();
    expect(screen.getByText("网关汇总数据仅用于确定性规则计算。")).toBeTruthy();
  });

  it("shows API session-gate hint", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url === "/api/settings") {
          return jsonResponse({ items: settingsItems(), restart_pending: false });
        }
        if (url === "/api/decision/facts/sync" && init?.method === "POST") {
          return jsonResponse(
            {
              error: {
                code: "market_session_open",
                message: "交易时段内不自动汇总 T1 事实",
                hint: "请等待收盘数据稳定后（交易日 15:05 Asia/Shanghai 之后）再重试",
              },
            },
            409,
          );
        }
        throw new Error(`unexpected ${url}`);
      }),
    );
    renderPanel();

    fireEvent.click(screen.getByRole("button", { name: "汇总最新交易日" }));

    expect(await screen.findByText("交易时段内不自动汇总 T1 事实")).toBeTruthy();
    expect(screen.getByText(/请等待收盘数据稳定后/)).toBeTruthy();
  });

  it("toggles scheduled sync and changes its hour through settings", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    let items = settingsItems(false, 16);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url === "/api/settings" && method === "GET") {
          return jsonResponse({ items, restart_pending: false });
        }
        if (url === "/api/settings" && method === "PUT") {
          const patch = (body as { items: Record<string, unknown> }).items;
          items = items.map((item) =>
            item.key in patch ? { ...item, value: patch[item.key] } : item,
          );
          return jsonResponse({ applied: Object.keys(patch), restart_required: [] });
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );
    renderPanel();
    const toggle = await screen.findByRole("switch", { name: "启用自动盘后汇总" });
    await waitFor(() => expect(toggle.hasAttribute("disabled")).toBe(false));
    fireEvent.click(toggle);
    await waitFor(() => {
      const put = calls.find((call) => call.method === "PUT");
      expect(put?.body).toEqual({ items: { "decision.fact.sync_enabled": true } });
    });
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));

    const select = screen.getByLabelText("自动汇总时间") as HTMLSelectElement;
    await waitFor(() => expect(select.hasAttribute("disabled")).toBe(false));
    fireEvent.change(select, { target: { value: "17" } });
    await waitFor(() => {
      const puts = calls.filter((call) => call.method === "PUT");
      expect(puts.some((call) => (call.body as { items: Record<string, unknown> }).items["decision.fact.sync_hour"] === 17)).toBe(true);
    });
  });

  it("shows settings save errors", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        if (url === "/api/settings" && method === "GET") {
          return jsonResponse({ items: settingsItems(false, 16), restart_pending: false });
        }
        if (url === "/api/settings" && method === "PUT") {
          return jsonResponse(
            {
              error: {
                code: "invalid_setting",
                message: "设置值无效",
                hint: "请检查小时范围",
              },
            },
            400,
          );
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );
    renderPanel();
    const toggle = await screen.findByRole("switch", { name: "启用自动盘后汇总" });
    await waitFor(() => expect(toggle.hasAttribute("disabled")).toBe(false));
    fireEvent.click(toggle);
    expect(await screen.findByText("设置值无效")).toBeTruthy();
    expect(screen.getByText("请检查小时范围")).toBeTruthy();
  });
});
