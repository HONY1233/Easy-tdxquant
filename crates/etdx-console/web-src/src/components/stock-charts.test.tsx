import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { StockCharts } from "./stock-charts";
import { latestMinuteSession, staleDays } from "@/api/stock-workbench";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

function renderWithClient(node: React.ReactNode) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(<QueryClientProvider client={client}>{node}</QueryClientProvider>);
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("local stock quote helpers", () => {
  it("keeps only the latest minute session and sorts by minute", () => {
    const result = latestMinuteSession([
      { trade_date: "2026-04-01", minute: "09:32", code: "sh600519", price: 1, volume: null, amount: null, avg_price: null },
      { trade_date: "2026-04-02", minute: "09:32", code: "sh600519", price: 2, volume: null, amount: null, avg_price: null },
      { trade_date: "2026-04-02", minute: "09:30", code: "sh600519", price: 3, volume: null, amount: null, avg_price: null },
    ]);
    expect(result.trade_date).toBe("2026-04-02");
    expect(result.rows.map((row) => row.minute)).toEqual(["09:30", "09:32"]);
  });

  it("computes stale days only for valid timestamps", () => {
    expect(staleDays(null)).toBeNull();
    expect(staleDays("not-a-date")).toBeNull();
    expect(staleDays(new Date().toISOString())).toBe(0);
  });
});

describe("StockCharts", () => {
  it("renders local K-line and minute SVG charts from stored rows", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/api/data/klines")) {
          return jsonResponse({
            items: [
              {
                code: "sh600519",
                source: "7709",
                period: "day",
                adjust: "none",
                trade_date: "2026-04-02",
                open: 10,
                high: 11,
                low: 9.5,
                close: 10.8,
                volume: 100,
                amount: 1000,
              },
            ],
          });
        }
        if (url.includes("/api/data/minutes")) {
          return jsonResponse({
            items: [
              {
                code: "sh600519",
                trade_date: "2026-04-02",
                minute: "09:30",
                price: 10.2,
                avg_price: 10.1,
                volume: 10,
                amount: 100,
              },
              {
                code: "sh600519",
                trade_date: "2026-04-02",
                minute: "09:31",
                price: 10.7,
                avg_price: 10.3,
                volume: 20,
                amount: 200,
              },
            ],
          });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderWithClient(<StockCharts code="sh600519" name="贵州茅台" />);
    expect(await screen.findByRole("img", { name: "日 K 线图" })).toBeTruthy();
    expect(await screen.findByRole("img", { name: "分时价格图" })).toBeTruthy();
    expect(screen.getByText(/来源 7709/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "周" }));
    expect(await screen.findByRole("img", { name: "周 K 线图" })).toBeTruthy();
  });

  it("shows truthful empty states instead of synthetic lines", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => jsonResponse({ items: [] })),
    );
    renderWithClient(<StockCharts code="sh600519" name="贵州茅台" />);
    expect(await screen.findByText("本地尚无日 K 线")).toBeTruthy();
    expect(await screen.findByText("本地尚无分时数据")).toBeTruthy();
  });
});
