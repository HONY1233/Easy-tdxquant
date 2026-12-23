import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { MarketView } from "./market";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

const STATUS = {
  min_interval_ms: 1200,
  jitter_percent: 15,
  max_retries: 2,
  retry_base_delay_ms: 2000,
  cooldown_ms: 900000,
  completed_requests: 2,
  retries: 0,
  consecutive_failures: 0,
  cooldown_remaining_ms: 0,
  last_success_at: 1_700_000_000,
  last_error_at: null,
  last_error: null,
  cache_entries: 3,
  cache_hits: 0,
  cache_misses: 3,
  cache_coalesced: 0,
};

function mockMarketFetch() {
  const counts = new Map<string, number>();
  const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    const path = url.replace(/^.*\/api\/market\//, "");
    counts.set(path, (counts.get(path) ?? 0) + 1);
    if (url.endsWith("/api/market/status")) return jsonResponse(STATUS);
    if (url.endsWith("/api/market/emotion")) {
      return jsonResponse({
        source: "cls",
        market_degree: "59",
        shsz_balance: 123450000000,
        shsz_balance_change_px: 1200000000,
        preview_balance: null,
        preview_balance_change_px: null,
        up_ratio: "76.00%",
        up_ratio_num: 3520,
        up_open_num: 2100,
        performance: null,
        up_open_ratio: "45.20%",
        profit_ratio: "62.10%",
        up_down_dis: { rise_num: 3520, fall_num: 1832 },
        limit_up_board: [{ name: "一板", count: 50, continuous_rate: "20%" }],
      });
    }
    if (url.endsWith("/api/market/zt-reasons")) {
      return jsonResponse({ source: "cls", items: [] });
    }
    if (url.includes("/api/market/cls/stock-kline")) {
      return jsonResponse({
        source: "cls",
        stock_code: "600000",
        kline_type: "daily",
        limit: 50,
        offset: 0,
        items: [
          {
            date: "2026-05-14",
            open: 10.0,
            close: 10.5,
            high: 10.8,
            low: 9.9,
            volume: 1000,
            amount: 2000,
            change: 0.5,
            change_rate: 5.0,
          },
        ],
      });
    }
    if (url.includes("/api/market/cls/stock-timeline")) {
      return jsonResponse({
        source: "cls",
        stock_code: "600000",
        items: [],
      });
    }
    if (url.includes("/api/market/wencai")) {
      return jsonResponse({
        source: "wencai",
        query: "市盈率小于20",
        page: 1,
        perpage: 50,
        title: ["股票代码", "股票简称"],
        items: [["600000", "浦发银行"]],
      });
    }
    return jsonResponse({});
  });
  vi.stubGlobal("fetch", fetchMock);
  return counts;
}

function renderMarket() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <MarketView />
    </QueryClientProvider>,
  );
}

function setVisibility(state: "visible" | "hidden") {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: state,
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: "visible",
  });
});

describe("MarketView auto refresh", () => {
  it("defaults to manual refresh and pauses while the page is hidden", async () => {
    const counts = mockMarketFetch();
    renderMarket();
    expect(await screen.findByText("76.00%")).toBeTruthy();
    expect(await screen.findByText(/缓存 3 条/)).toBeTruthy();
    const select = screen.getByLabelText("自动刷新间隔") as HTMLSelectElement;
    expect(select.value).toBe("0");
    const initialEmotion = counts.get("emotion") ?? 0;
    const initialStatus = counts.get("status") ?? 0;

    vi.useFakeTimers();
    fireEvent.change(select, { target: { value: "60000" } });
    act(() => setVisibility("hidden"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(120_000);
    });
    expect(counts.get("emotion") ?? 0).toBe(initialEmotion);
    expect(counts.get("status") ?? 0).toBe(initialStatus);

    act(() => setVisibility("visible"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    vi.useRealTimers();
    await waitFor(() => expect(counts.get("emotion") ?? 0).toBe(initialEmotion + 1));
    expect(counts.get("status") ?? 0).toBe(initialStatus + 1);
    expect(counts.get("sector-heat") ?? 0).toBe(0);
    expect(counts.get("wencai") ?? 0).toBe(0);
  });

  it("refreshes only the active tab and never auto-submits wencai", async () => {
    const counts = mockMarketFetch();
    renderMarket();
    expect(await screen.findByText("76.00%")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "个股工具" }));
    fireEvent.change(screen.getByLabelText("个股代码"), {
      target: { value: "600000" },
    });
    fireEvent.click(screen.getByRole("button", { name: "查询个股" }));
    expect(await screen.findByText("2026-05-14")).toBeTruthy();
    expect(counts.get("cls/stock-kline?stock_code=600000&kline_type=daily&limit=50&offset=0")).toBe(1);
    expect(counts.get("cls/stock-timeline?stock_code=600000")).toBe(1);

    fireEvent.change(screen.getByLabelText("问财查询"), {
      target: { value: "市盈率小于20" },
    });
    fireEvent.click(screen.getByRole("button", { name: "查询问财" }));
    expect(await screen.findByText("浦发银行")).toBeTruthy();
    const wencaiBefore = counts.get("wencai?query=%E5%B8%82%E7%9B%88%E7%8E%87%E5%B0%8F%E4%BA%8E20&page=1&perpage=50") ?? 0;
    expect(wencaiBefore).toBe(1);
    const emotionBefore = counts.get("emotion") ?? 0;
    const statusBefore = counts.get("status") ?? 0;

    vi.useFakeTimers();
    fireEvent.change(screen.getByLabelText("自动刷新间隔"), {
      target: { value: "60000" },
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    vi.useRealTimers();
    await waitFor(() =>
      expect(counts.get("cls/stock-kline?stock_code=600000&kline_type=daily&limit=50&offset=0")).toBe(2),
    );
    expect(counts.get("cls/stock-timeline?stock_code=600000")).toBe(2);
    expect(counts.get("status") ?? 0).toBe(statusBefore + 1);
    expect(counts.get("wencai?query=%E5%B8%82%E7%9B%88%E7%8E%87%E5%B0%8F%E4%BA%8E20&page=1&perpage=50")).toBe(wencaiBefore);
    expect(counts.get("emotion") ?? 0).toBe(emotionBefore);
  });
});
