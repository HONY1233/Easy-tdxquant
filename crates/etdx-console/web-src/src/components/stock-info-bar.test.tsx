import { cleanup, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { StockInfoBar } from "./stock-info-bar";
import type { StockProfile } from "@/api/stocks";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

const profile: StockProfile = {
  code: "sh600519",
  name: "贵州茅台",
  market: "sh",
  industry_code: null,
  industry_name: "白酒",
  province_code: null,
  ipo_date: null,
  total_shares: null,
  float_shares: null,
  shareholders: null,
  stock_type: "A股",
  themes: [{ topic_id: "1", topic_name: "中特估" }],
  themes_json: null,
  source: "f10.stock_info",
  fetched_at: "2026-01-01T00:00:00.000Z",
  run_id: null,
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("StockInfoBar", () => {
  it("shows price, A-share change color, stale F10 badge and watch state", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/api/data/quotes")) {
          return jsonResponse({
            items: [
              {
                code: "sh600519",
                ts: "2026-04-02T06:59:00.000Z",
                price: 12.48,
                pre_close: 12.3,
                open: 12.31,
                high: 12.5,
                low: 12.2,
                volume: 100,
                amount: 1200,
              },
            ],
          });
        }
        if (url.endsWith("/api/watchlist")) {
          return jsonResponse({ codes: [{ code: "sh600519", note: null }], capacity: 100, mounted: true });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    const client = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    render(
      <QueryClientProvider client={client}>
        <StockInfoBar code="sh600519" profile={profile} />
      </QueryClientProvider>,
    );

    expect(screen.getByRole("heading", { name: "贵州茅台" })).toBeTruthy();
    expect(await screen.findByText("12.48")).toBeTruthy();
    expect(await screen.findByText("+1.46%")).toBeTruthy();
    expect(screen.getByText("F10 较旧 >7天")).toBeTruthy();
    expect(screen.getByText("中特估")).toBeTruthy();
    expect(await screen.findByText("已在行情自选")).toBeTruthy();
    expect(screen.getByRole("button", { name: /移出行情自选/ })).toBeTruthy();
  });
});
