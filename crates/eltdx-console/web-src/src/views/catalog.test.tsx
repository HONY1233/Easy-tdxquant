// 目录页的行为测试：计数来自后端，筛选只在客户端进行。这里要证伪的是
// "把未实现项混进可用计数"和"筛选条件写反"两类错误。
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CatalogView } from "./catalog";

const PAYLOAD = {
  counts: {
    total: 3,
    rpc: 1,
    mcp: 1,
    rest: 1,
    ws: 0,
    available: 2,
    partial: 1,
    missing: 0,
    ports: { "7709": 1, "7615": 1, local: 1 },
  },
  entries: [
    {
      id: "bars.get",
      surface: "rpc",
      port: "7709",
      family: "bars",
      status: "available",
      channels: ["rpc"],
    },
    {
      id: "index_close",
      surface: "mcp",
      port: "7615",
      family: "valuation",
      status: "partial",
      channels: ["mcp"],
      note: "参数未核对",
    },
    {
      id: "data_query",
      surface: "mcp",
      port: "local",
      family: "data",
      status: "available",
      channels: ["mcp"],
    },
  ],
};

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("CatalogView", () => {
  it("renders registry counts and filters by keyword", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(JSON.stringify(PAYLOAD), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        }),
      ),
    );
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });

    render(
      <QueryClientProvider client={client}>
        <CatalogView />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("RPC 1 · MCP 1 · REST 1 · WS 0 · 缺口 0")).toBeTruthy();
    expect(await screen.findByText("bars.get")).toBeTruthy();
    expect(screen.getByText("index_close")).toBeTruthy();

    fireEvent.change(screen.getByPlaceholderText("搜索方法、工具、家族或说明"), {
      target: { value: "index" },
    });

    expect(screen.queryByText("bars.get")).toBeNull();
    expect(screen.getByText("index_close")).toBeTruthy();
    expect(screen.getAllByText("部分").length).toBeGreaterThan(0);
  });
});
