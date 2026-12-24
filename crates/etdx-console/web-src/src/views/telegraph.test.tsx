import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { TelegraphView } from "./telegraph";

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
  completed_requests: 1,
  retries: 0,
  consecutive_failures: 0,
  cooldown_remaining_ms: 0,
  last_success_at: 1797900000,
  last_error_at: null,
  last_error: null,
};

function item(id: string, title: string, extra: Record<string, unknown> = {}) {
  return {
    id,
    title,
    brief: `${title}摘要`,
    content: `${title}正文`,
    published_at: "2026-12-22 10:00:00",
    timestamp: 1797900000,
    level: "C",
    category: "",
    type: -1,
    share_url: "",
    url: `https://www.cls.cn/detail/${id}`,
    is_top: false,
    is_ad: false,
    is_important: false,
    reading_num: 1,
    share_num: 1,
    stocks: [],
    subjects: [],
    images: [],
    ...extra,
  };
}

function renderView() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <TelegraphView />
    </QueryClientProvider>,
  );
}

function common(url: string): Response | null {
  if (url.endsWith("/api/news/telegraph/status")) return jsonResponse(STATUS);
  if (url.endsWith("/api/tasks")) return jsonResponse({ tasks: [] });
  if (url.endsWith("/api/news/categories")) {
    return jsonResponse({
      items: [
        { code: "news.macro", parent: null, name: "宏观", level: 1, applies_to: "news" },
      ],
    });
  }
  return null;
}

afterEach(() => {
  cleanup();
  window.location.hash = "";
  vi.unstubAllGlobals();
});

describe("TelegraphView", () => {
  it("loads the latest page and requests older items with the cursor", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        calls.push(url);
        const shared = common(url);
        if (shared) return shared;
        if (url.includes("last_time=1700000000")) {
          return jsonResponse({
            category: "",
            rn: 20,
            next_last_time: 1699999000,
            items: [item("2", "第二条电报", { stocks: [{ code: "sh600000", name: "浦发银行", change_percent: 1.23 }] })],
          });
        }
        return jsonResponse({
          category: "",
          rn: 20,
          next_last_time: 1700000000,
          items: [item("1", "第一条电报", { is_important: true, category: "red" })],
        });
      }),
    );
    renderView();

    const heading = await screen.findByText("第一条电报");
    expect(screen.getByText("第一条电报摘要")).toBeTruthy();
    const article = heading.closest("article");
    expect(article).toBeTruthy();
    expect(within(article as HTMLElement).getByText("加红")).toBeTruthy();
    expect(await screen.findByText(/间隔 1200 ms/)).toBeTruthy();

    fireEvent.click(screen.getByText("加载更早电报"));
    expect(await screen.findByText("第二条电报")).toBeTruthy();
    expect(screen.getByText("浦发银行")).toBeTruthy();
    const stockLink = screen.getByText("浦发银行").closest("a");
    expect(stockLink?.getAttribute("href")).toMatch(/^#\/data\?code=/);
    await waitFor(() =>
      expect(calls.some((url) => url.includes("last_time=1700000000"))).toBe(true),
    );
  });

  it("reloads with the selected category and filters important items", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        calls.push(url);
        const shared = common(url);
        if (shared) return shared;
        if (url.includes("category=red")) {
          return jsonResponse({
            category: "red",
            rn: 20,
            next_last_time: null,
            items: [item("3", "红色电报", { category: "red" })],
          });
        }
        return jsonResponse({
          category: "",
          rn: 20,
          next_last_time: null,
          items: [item("1", "全部电报"), item("2", "重要电报", { is_important: true })],
        });
      }),
    );
    renderView();

    expect(await screen.findByText("全部电报")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "仅看加红" }));
    expect(screen.queryByText("全部电报")).toBeNull();
    expect(screen.getByText("重要电报")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "仅看加红" }));
    fireEvent.click(screen.getByRole("button", { name: "加红" }));
    expect(await screen.findByText("红色电报")).toBeTruthy();
    await waitFor(() =>
      expect(calls.some((url) => url.includes("category=red"))).toBe(true),
    );
  });

  it("marks newly arrived telegraphs after a refresh", async () => {
    let liveCalls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        const shared = common(url);
        if (shared) return shared;
        if (url.includes("/api/news/telegraph")) {
          liveCalls += 1;
          if (liveCalls === 1) {
            return jsonResponse({
              category: "",
              rn: 20,
              next_last_time: null,
              items: [item("1", "旧电报", { timestamp: 1797900000 })],
            });
          }
          return jsonResponse({
            category: "",
            rn: 20,
            next_last_time: null,
            items: [
              item("2", "新电报", { timestamp: 1797900060 }),
              item("1", "旧电报", { timestamp: 1797900000 }),
            ],
          });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );
    renderView();

    await screen.findByText("旧电报");
    fireEvent.click(screen.getByRole("button", { name: "刷新" }));
    const fresh = await screen.findByText("新电报");
    const article = fresh.closest("article");
    expect(article).toBeTruthy();
    await waitFor(() => expect(within(article as HTMLElement).getByText("新")).toBeTruthy());
    await waitFor(() => expect(screen.getByText(/新 1 条/)).toBeTruthy());
  });

  it("loads telegraph images through the local cache endpoint with direct fallback", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        const shared = common(url);
        if (shared) return shared;
        return jsonResponse({
          category: "",
          rn: 20,
          next_last_time: null,
          items: [
            item("1", "图片电报", {
              images: ["https://img.cls.cn/a.png", "/b.png"],
            }),
          ],
        });
      }),
    );
    const view = renderView();

    await screen.findByText("图片电报");
    const images = Array.from(view.container.querySelectorAll("img"));
    expect(images).toHaveLength(2);
    expect(images[0].getAttribute("src")).toBe(
      `/api/news/media?url=${encodeURIComponent("https://img.cls.cn/a.png")}`,
    );
    expect(images[1].getAttribute("src")).toBe(
      `/api/news/media?url=${encodeURIComponent("https://www.cls.cn/b.png")}`,
    );

    fireEvent.error(images[0]);
    expect(images[0].getAttribute("src")).toBe("https://img.cls.cn/a.png");
  });

  it("searches stored telegraphs and opens the full body detail", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        calls.push(url);
        const shared = common(url);
        if (shared) return shared;
        if (url.includes("/api/news/telegraph/history")) {
          return jsonResponse({
            items: [
              {
                id: 42,
                rec_id: "2568465",
                category: "red",
                title: "已存电报标题",
                published_at: "2026-12-22 09:30:00",
                summary: "已存摘要",
                url: "https://www.cls.cn/detail/2568465",
                first_seen_at: "2026-12-22T01:30:00.000Z",
                last_seen_at: "2026-12-22T01:30:00.000Z",
                has_body: true,
                stocks: [{ code: "sh600000", name: "浦发银行", change_percent: 1.23 }],
              },
            ],
            total: 1,
            limit: 50,
            offset: 0,
          });
        }
        if (url.endsWith("/api/news/telegraph/42")) {
          return jsonResponse({
            id: 42,
            rec_id: "2568465",
            category: "red",
            title: "已存电报标题",
            published_at: "2026-12-22 09:30:00",
            summary: "已存摘要",
            content: "完整已存正文",
            url: "https://www.cls.cn/detail/2568465",
            first_seen_at: "2026-12-22T01:30:00.000Z",
            last_seen_at: "2026-12-22T01:30:00.000Z",
            body_fetched_at: "2026-12-22T01:30:01.000Z",
            stocks: [{ code: "sz000001", name: "平安银行", change_percent: -0.5 }],
          });
        }
        return jsonResponse({
          category: "",
          rn: 20,
          next_last_time: null,
          items: [item("1", "实时电报")],
        });
      }),
    );
    renderView();

    fireEvent.click(screen.getByRole("tab", { name: "已采集" }));
    const title = await screen.findByText("已存电报标题");
    const historyStock = screen.getByRole("link", { name: /浦发银行/ });
    expect(historyStock.getAttribute("href")).toBe("#/data?code=600000&from=telegraph");
    expect(within(historyStock).getByText("600000")).toBeTruthy();
    fireEvent.click(title);
    expect(await screen.findByText("完整已存正文")).toBeTruthy();
    const detailStock = await screen.findByRole("link", { name: /平安银行/ });
    expect(detailStock.getAttribute("href")).toBe("#/data?code=000001&from=telegraph");
    expect(calls.some((url) => url.includes("/api/news/telegraph/history"))).toBe(true);
    expect(calls.some((url) => url.endsWith("/api/news/telegraph/42"))).toBe(true);

    fireEvent.change(screen.getByLabelText("历史分类"), { target: { value: "red" } });
    fireEvent.change(screen.getByLabelText("历史资讯分类"), {
      target: { value: "news.macro" },
    });
    fireEvent.click(screen.getByRole("button", { name: "查询" }));
    await waitFor(() => {
      const href = screen.getByRole("link", { name: "导出 CSV" }).getAttribute("href") ?? "";
      expect(href).toContain("/api/export/news?");
      expect(href).toContain("cls_category=red");
      expect(href).toContain("category=news.macro");
      expect(href).toContain("limit=1000");
    });
    await waitFor(() =>
      expect(calls.some((url) => url.includes("news_category=news.macro"))).toBe(true),
    );
  });

  it("switches to Sina 7x24 and paginates by page number", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        calls.push(url);
        const shared = common(url);
        if (shared) return shared;
        if (url.endsWith("/api/news/sina/status")) return jsonResponse(STATUS);
        if (url.includes("/api/news/sina?")) {
          const page = url.includes("page=2") ? 2 : 1;
          return jsonResponse({
            page,
            rn: 20,
            next_page: page === 1 ? 2 : null,
            items: [
              {
                id: page === 1 ? "9001" : "9000",
                title: page === 1 ? "新浪最新快讯" : "新浪上一页快讯",
                brief: "新浪摘要",
                content: "新浪正文",
                published_at: "2026-12-22 11:57:50",
                url: "https://finance.sina.com.cn/7x24/doc-1.shtml",
                stocks: [],
                tags: ["公司"],
              },
            ],
          });
        }
        return jsonResponse({
          category: "",
          rn: 20,
          next_last_time: null,
          items: [item("1", "实时电报")],
        });
      }),
    );
    renderView();
    await screen.findByText("实时电报");

    fireEvent.click(screen.getByRole("button", { name: "新浪 7×24" }));
    expect(await screen.findByText("新浪最新快讯")).toBeTruthy();
    expect(screen.getByText("新浪摘要")).toBeTruthy();
    expect(await screen.findByText(/间隔 1200 ms/)).toBeTruthy();
    expect(screen.getByText(/退避基数 2000 ms/)).toBeTruthy();
    expect(screen.getByText(/新浪使用独立限流设置/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "加载下一页" }));
    expect(await screen.findByText("新浪上一页快讯")).toBeTruthy();
    await waitFor(() => expect(calls.some((url) => url.includes("/api/news/sina?page=2"))).toBe(true));
  });

  it("restores tab, category and filters from its hash query and keeps them in the URL", async () => {
    window.location.hash = "#/telegraph?category=red&keyword=红色&important=1";
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        calls.push(url);
        const shared = common(url);
        if (shared) return shared;
        return jsonResponse({
          category: "red",
          rn: 20,
          next_last_time: null,
          items: [
            item("1", "红色重要电报", { category: "red", is_important: true }),
            item("2", "蓝色普通电报", { category: "red" }),
            item("3", "其它重要电报", { is_important: true }),
          ],
        });
      }),
    );
    renderView();

    expect(await screen.findByText("红色重要电报")).toBeTruthy();
    expect(screen.queryByText("蓝色普通电报")).toBeNull();
    expect(screen.queryByText("其它重要电报")).toBeNull();
    expect(calls.some((url) => url.includes("category=red"))).toBe(true);

    fireEvent.click(screen.getByRole("tab", { name: "已采集" }));
    await waitFor(() => {
      expect(window.location.hash).toContain("tab=history");
      expect(window.location.hash).toContain("category=red");
      expect(window.location.hash).toContain("keyword=");
      expect(window.location.hash).toContain("important=1");
    });
  });
});
