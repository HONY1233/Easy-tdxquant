// 接出页：所有“给谁用”的卡片必须由后端快照驱动，开关必须真的发 PUT。
// 这里最怕的两件事是：界面看起来关了但没发请求，以及发了请求却没有重新读状态。
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { EgressView } from "./egress";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

function snapshot(csvEnabled: boolean) {
  return {
    rest: { enabled: true, base_url: "http://127.0.0.1:8787" },
    csv: { enabled: csvEnabled, base_url: "http://127.0.0.1:8787" },
    stream: { enabled: true, url: "ws://127.0.0.1:8787/api/data/stream" },
    quotes: {
      enabled: true,
      url: "ws://127.0.0.1:8787/api/stream",
      capacity: 200,
      reserved_connections: 2,
    },
    mcp: { enabled: true },
  };
}

function renderEgress() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <EgressView />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("EgressView", () => {
  it("renders all channel cards and turns one channel off with a real request", async () => {
    let csvEnabled = true;
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/egress") && method === "GET") {
          return jsonResponse(snapshot(csvEnabled));
        }
        if (url.endsWith("/api/egress/csv") && method === "PUT") {
          csvEnabled = Boolean((body as { enabled?: boolean } | undefined)?.enabled);
          return jsonResponse({ channel: "csv", enabled: csvEnabled });
        }
        return jsonResponse({});
      }),
    );

    renderEgress();

    await screen.findByText("Excel / WPS 表格");
    expect(screen.getByText("Python / 自己的程序")).toBeTruthy();
    expect(screen.getByText("AI 助手（Claude / Cursor）")).toBeTruthy();
    expect(screen.getByText("本地变更推送")).toBeTruthy();
    expect(screen.getByText("实时行情大屏")).toBeTruthy();
    expect(screen.getByText("5/5 已开启")).toBeTruthy();

    fireEvent.click(screen.getByLabelText("启用 Excel / WPS 表格"));

    await waitFor(() => expect(screen.getByText("4/5 已开启")).toBeTruthy());
    const put = calls.find((call) => call.method === "PUT" && call.url.endsWith("/api/egress/csv"));
    expect(put?.body).toEqual({ enabled: false });
  });
});
