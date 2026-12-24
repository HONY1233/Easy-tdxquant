import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StockSectorPanel } from "./stock-sector-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const LOCAL = {
  code: "600030",
  items: [
    {
      sector_id: "tdx:880472",
      sector_code: "880472",
      sector_name: "证券",
      category: "industry",
      namespace: "tdx",
      as_of: "2026-12-23",
    },
    {
      sector_id: "em:BK0475",
      sector_code: "BK0475",
      sector_name: "银行",
      category: "industry",
      namespace: "em",
      as_of: "2026-12-23",
    },
  ],
  source: "local",
  degraded: false,
  warnings: [],
};

function renderPanel(code = "600030") {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <StockSectorPanel code={code} name="中信证券" />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("StockSectorPanel", () => {
  it("renders local sectors linking back to sector center with encoded ids", async () => {
    const fetchMock = vi.fn(async (_input: RequestInfo | URL) => jsonResponse(LOCAL));
    vi.stubGlobal("fetch", fetchMock);
    renderPanel();

    expect(await screen.findByText("证券")).toBeTruthy();
    const link = screen.getByRole("link", { name: /证券/ });
    expect(link.getAttribute("href")).toBe(
      `#/sectors?sector=${encodeURIComponent("tdx:880472")}`,
    );
    expect(screen.getByRole("link", { name: /银行/ }).getAttribute("href")).toBe(
      `#/sectors?sector=${encodeURIComponent("em:BK0475")}`,
    );
    // 页面加载不自动访问上游 refresh。
    expect(fetchMock.mock.calls.some(([url]) => String(url).includes("refresh=true"))).toBe(false);
  });

  it("shows empty state and queries live only when the button is clicked", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("refresh=true")) {
        return jsonResponse({
          code: "600030",
          items: [
            {
              sector_id: null,
              sector_code: null,
              sector_name: "券商概念",
              category: null,
              namespace: "em",
              as_of: null,
              matched: false,
            },
          ],
          source: "live",
          degraded: false,
          warnings: ["东财仅返回单个板块名，未能匹配本地目录；已保留候选名称，未写入成员关系"],
        });
      }
      return jsonResponse({ code: "600030", items: [], source: "empty", degraded: false, warnings: [] });
    });
    vi.stubGlobal("fetch", fetchMock);
    renderPanel();

    expect(await screen.findByText("本地尚无所属板块")).toBeTruthy();
    const button = screen.getByRole("button", { name: "查询东财板块" });
    fireEvent.click(button);
    expect(await screen.findByText("券商概念")).toBeTruthy();
    expect(screen.getByText("未匹配本地目录")).toBeTruthy();
    expect(screen.getByText(/保留候选名称/)).toBeTruthy();
    await waitFor(() =>
      expect(fetchMock.mock.calls.some(([url]) => String(url).includes("refresh=true"))).toBe(true),
    );
    expect(fetchMock.mock.calls.filter(([url]) => String(url).includes("refresh=true")).length).toBe(1);
  });

  it("shows cooldown error while keeping local data", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("refresh=true")) {
        return jsonResponse(
          {
            error: {
              code: "sector_cooldown",
              message: "上游限流或冷却",
              hint: "稍后再试；不要连续点击刷新",
            },
          },
          429,
        );
      }
      return jsonResponse(LOCAL);
    });
    vi.stubGlobal("fetch", fetchMock);
    renderPanel();

    expect(await screen.findByText("证券")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "查询东财板块" }));
    expect(await screen.findByText("上游限流或冷却")).toBeTruthy();
    expect(screen.getByText("证券")).toBeTruthy();
  });
});
