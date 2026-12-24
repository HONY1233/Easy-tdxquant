import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";

import { WatchlistView } from "./watchlist";
import {
  RESEARCH_WATCHLIST_KEY,
  addResearchGroup,
  addResearchItem,
  defaultResearchGroups,
  loadResearchGroups,
  removeResearchItem,
} from "@/api/research-watchlist";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

function overview(code: string, name: string, industry: string, pe: number) {
  return {
    code,
    name,
    profile: {
      code,
      name,
      market: "sh",
      industry_code: null,
      industry_name: industry,
      province_code: null,
      ipo_date: null,
      total_shares: null,
      float_shares: null,
      shareholders: null,
      stock_type: "A股",
      themes: [],
      themes_json: null,
      source: "f10.stock_info",
      fetched_at: "2026-04-02T00:00:00.000Z",
      run_id: null,
    },
    valuation: { latest: { pe_ttm: pe, pb_mrq: 1.5 }, count: 1 },
    data_status: { code, status: "partial" },
  };
}

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  vi.unstubAllGlobals();
});

describe("research watchlist storage", () => {
  it("persists groups, deduplicates codes and restores a default group", () => {
    const initial = defaultResearchGroups();
    const withGroup = addResearchGroup(initial, "白酒");
    expect(withGroup).toHaveLength(2);
    const added = addResearchItem(withGroup, "core", { code: "sh600519", name: "贵州茅台" });
    const deduped = addResearchItem(added, "core", { code: "sh600519", name: "贵州茅台" });
    expect(deduped[0].items).toHaveLength(1);
    const removed = removeResearchItem(deduped, "core", "sh600519");
    expect(removed[0].items).toHaveLength(0);
    window.localStorage.setItem(RESEARCH_WATCHLIST_KEY, JSON.stringify(withGroup));
    expect(loadResearchGroups().map((group) => group.name)).toEqual(["核心观察", "白酒"]);
    window.localStorage.setItem(RESEARCH_WATCHLIST_KEY, "not-json");
    expect(loadResearchGroups()).toHaveLength(1);
  });
});

describe("WatchlistView", () => {
  it("shows local groups, filters rows by keyword and opens the stock workbench", async () => {
    window.localStorage.setItem(
      RESEARCH_WATCHLIST_KEY,
      JSON.stringify([
        {
          id: "core",
          name: "核心观察",
          createdAt: "2026-04-02T00:00:00.000Z",
          items: [
            { code: "sh600519", name: "贵州茅台" },
            { code: "sz000001", name: "平安银行" },
          ],
        },
      ]),
    );
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/api/stocks/search")) return jsonResponse({ items: [], source: "index" });
        if (url.includes("/api/stocks/sh600519/overview")) {
          return jsonResponse(overview("sh600519", "贵州茅台", "白酒", 22));
        }
        if (url.includes("/api/stocks/sz000001/overview")) {
          return jsonResponse(overview("sz000001", "平安银行", "银行", 5));
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    const client = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/watchlist?group=core"]}>
          <WatchlistView />
        </MemoryRouter>
      </QueryClientProvider>,
    );

    expect(screen.getByRole("heading", { name: "自选与选股" })).toBeTruthy();
    expect(await screen.findByText("贵州茅台")).toBeTruthy();
    expect(await screen.findByText("平安银行")).toBeTruthy();
    expect(screen.getByText("银行")).toBeTruthy();
    expect((await screen.findAllByText("缺财务")).length).toBeGreaterThan(0);
    expect(screen.getByRole("link", { name: "贵州茅台" }).getAttribute("href")).toBe(
      "#/stock?code=sh600519",
    );

    const filter = screen.getByRole("textbox", { name: "筛选代码、名称、行业或题材" });
    fireEvent.change(filter, { target: { value: "白酒" } });
    await waitFor(() => expect(screen.queryByText("平安银行")).toBeNull());
    expect(screen.getByText("贵州茅台")).toBeTruthy();
  });
});
