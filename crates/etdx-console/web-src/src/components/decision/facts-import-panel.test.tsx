import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { FactsImportPanel } from "./facts-import-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const successResponse = {
  source: "manual-json",
  facts_imported: 2,
  facts_created: 1,
  facts_updated: 1,
  trade_dates: ["2026-04-01", "2026-04-02"],
  missing_core_by_date: [
    { trade_date: "2026-04-02", missing_core_fields: ["turnover_wan_yi", "broken_rate"] },
  ],
  same_day_unavailable: ["2026-04-02"],
  index_bars_imported: 1,
  index_dates: ["2026-04-02"],
  policy: {
    local_file_import: true,
    affects_rules: false,
    external_model: false,
    orders: false,
    writes: ["market_daily_fact", "sh000001:kline_bars"],
    boundary: "T1 事实本地导入边界",
  },
  disclaimer: "本地导入数据仅用于确定性规则计算。",
};

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <FactsImportPanel />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("FactsImportPanel", () => {
  it("reports JSON parse errors without calling the API", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    renderPanel();

    fireEvent.change(screen.getByLabelText("事实 JSON"), { target: { value: "{not-json" } });
    fireEvent.click(screen.getByRole("button", { name: "导入事实" }));

    expect(await screen.findByText(/JSON 解析失败/)).toBeTruthy();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("posts parsed JSON and renders import warnings", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        calls.push({
          url: String(input),
          method: init?.method ?? "GET",
          body: init?.body ? JSON.parse(String(init.body)) : undefined,
        });
        return jsonResponse(successResponse);
      }),
    );
    renderPanel();

    const input = {
      source: "manual-json",
      facts: [{ trade_date: "2026-04-02", up_count: 1052 }],
    };
    fireEvent.change(screen.getByLabelText("事实 JSON"), {
      target: { value: JSON.stringify(input) },
    });
    fireEvent.click(screen.getByRole("button", { name: "导入事实" }));

    expect(await screen.findByText(/已导入 2 条市场事实（新增 1，更新 1）/)).toBeTruthy();
    await waitFor(() => expect(calls.length).toBe(1));
    expect(calls[0]).toEqual({
      url: "/api/decision/facts/import",
      method: "POST",
      body: input,
    });
    expect(screen.getByText(/指数日线 1 条/)).toBeTruthy();
    expect(screen.getByText(/available_at 晚于当日 07:00Z/)).toBeTruthy();
    expect(screen.getByText(/2026-04-02 缺失核心字段：turnover_wan_yi、broken_rate/)).toBeTruthy();
    expect(screen.getByText("本地导入数据仅用于确定性规则计算。")).toBeTruthy();
  });

  it("shows API validation message and hint", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse(
          {
            error: {
              code: "invalid_request",
              message: "broken_rate 必须在 0..=100 之间",
              hint: "请检查 JSON 字段范围",
            },
          },
          400,
        ),
      ),
    );
    renderPanel();

    fireEvent.change(screen.getByLabelText("事实 JSON"), {
      target: { value: JSON.stringify({ facts: [{ trade_date: "2026-04-02" }] }) },
    });
    fireEvent.click(screen.getByRole("button", { name: "导入事实" }));

    expect(await screen.findByText("broken_rate 必须在 0..=100 之间")).toBeTruthy();
    expect(screen.getByText("请检查 JSON 字段范围")).toBeTruthy();
  });
});
