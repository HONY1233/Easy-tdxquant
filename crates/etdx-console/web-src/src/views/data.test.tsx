// 我的数据页：日期范围必须同时作用于单类导出与整包 ZIP，空日期不带参数。
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { DataView } from "./data";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

function renderData() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <DataView />
    </QueryClientProvider>,
  );
}

const summary = {
  code: "sh600519",
  name: "贵州茅台",
  datasets: [
    {
      key: "klines",
      label: "日K线",
      rows: 4,
      from: "2026-11-30",
      to: "2026-12-03",
    },
  ],
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("DataView export date range", () => {
  it("adds from/to to every export link, and omits them when cleared", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/api/stocks/search")) {
          return jsonResponse({
            items: [{ code: "sh600519", name: "贵州茅台" }],
            source: "index",
          });
        }
        if (url.endsWith("/api/stocks/sh600519")) return jsonResponse(summary);
        if (url.includes("/api/coverage")) return jsonResponse({ items: [] });
        if (url.includes("/api/tasks")) return jsonResponse({ items: [], tasks: [] });
        if (url.includes("/api/data/news")) {
          return jsonResponse({
            items: [
              {
                id: 1,
                title: "贵州茅台相关电报",
                published_at: "2026-12-22 10:00:00",
                source: "cls",
                category: "news.company",
                url: "https://www.cls.cn/detail/1",
                summary: "相关摘要",
              },
            ],
            total: 1,
            limit: 5,
            offset: 0,
          });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderData();
    const input = screen.getByPlaceholderText("输入代码或名称，例如 sh600519、600519、贵州茅台");
    fireEvent.change(input, { target: { value: "600519" } });
    fireEvent.click(await screen.findByRole("button", { name: /贵州茅台/ }));
    expect(await screen.findByText("日K线")).toBeTruthy();
    expect(await screen.findByText("贵州茅台相关电报")).toBeTruthy();

    const from = screen.getByLabelText("导出开始日期") as HTMLInputElement;
    const to = screen.getByLabelText("导出结束日期") as HTMLInputElement;
    fireEvent.change(from, { target: { value: "2026-12-01" } });
    fireEvent.change(to, { target: { value: "2026-12-02" } });

    const all = screen.getByRole("link", { name: "导出全部" });
    const one = screen.getByRole("link", { name: "导出" });
    for (const link of [all, one]) {
      const href = link.getAttribute("href") ?? "";
      expect(href).toContain("from=2026-12-01");
      expect(href).toContain("to=2026-12-02");
      expect(href).toContain("code=sh600519");
    }
    expect(all.getAttribute("href")).toContain("format=zip");

    fireEvent.change(from, { target: { value: "2026-12-03" } });
    expect(screen.getByText("开始日期不能晚于结束日期。")).toBeTruthy();
    for (const link of [all, one]) {
      expect(link.getAttribute("aria-disabled")).toBe("true");
      expect(link.hasAttribute("href")).toBe(false);
    }

    fireEvent.change(from, { target: { value: "" } });
    fireEvent.change(to, { target: { value: "" } });
    for (const link of [all, one]) {
      const href = link.getAttribute("href") ?? "";
      expect(href).not.toContain("from=");
      expect(href).not.toContain("to=");
    }
  });
});
