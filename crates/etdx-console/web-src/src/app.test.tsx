// 控制台壳层：分组导航、高级工具展开、主题切换与命令面板。
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "./app";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

function renderApp() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <App />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  window.location.hash = "";
  window.localStorage.clear();
  document.documentElement.dataset.theme = "dark";
  vi.unstubAllGlobals();
});

describe("App shell", () => {
  it("renders grouped navigation, expands advanced tools and switches theme", async () => {
    window.location.hash = "#/overview";
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        if (url.endsWith("/api/health")) {
          return jsonResponse({
            service: "etdx-console",
            version: "3.3.8",
            schema_version: 23,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
            disk: { total_bytes: 4_000_000_000, free_bytes: 1_000_000_000 },
          });
        }
        if (url.endsWith("/api/settings")) {
          return jsonResponse(
            method === "PUT"
              ? { applied: ["ui.advanced_mode"], restart_required: [] }
              : { items: [], restart_pending: false },
          );
        }
        if (url.endsWith("/api/security")) {
          return jsonResponse({
            remote: false,
            active_remote: false,
            token_set: false,
            port: 8787,
            requires_restart: false,
          });
        }
        if (url.endsWith("/api/overview")) return jsonResponse({ runs: [] });
        if (url.endsWith("/api/workbench/gates")) {
          return jsonResponse({
            source: "local",
            generated_at: "2026-04-02T07:00:00.000Z",
            trade_date: null,
            rule_version: "test",
            gates: [],
          });
        }
        if (url.endsWith("/api/tasks")) return jsonResponse({ tasks: [] });
        if (url.endsWith("/api/presets")) return jsonResponse({ presets: [] });
        if (url.endsWith("/api/egress")) return jsonResponse({});
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderApp();

    expect(await screen.findByRole("heading", { name: "今天的数据底座" })).toBeTruthy();
    const nav = screen.getByRole("navigation", { name: "页面" });
    expect(within(nav).getByText("值守")).toBeTruthy();
    expect(within(nav).getByText("研究")).toBeTruthy();
    expect(within(nav).getByText("决策")).toBeTruthy();
    expect(within(nav).getByText("情报")).toBeTruthy();
    expect(within(nav).getByText("数据")).toBeTruthy();
    expect(within(nav).getByRole("link", { name: /市场雷达/ }).getAttribute("href")).toBe("#/market");
    expect(within(nav).getByRole("link", { name: /个股工作台/ }).getAttribute("href")).toBe("#/stock");
    expect(within(nav).getByRole("link", { name: /自选与选股/ }).getAttribute("href")).toBe("#/watchlist");
    expect(within(nav).queryByRole("link", { name: /运维与日志/ })).toBeNull();

    const advancedToggle = within(nav).getByRole("button", { name: "显示高级页面" });
    expect(advancedToggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(advancedToggle);
    expect(await within(nav).findByRole("link", { name: /运维与日志/ })).toBeTruthy();
    expect(within(nav).getByRole("button", { name: "隐藏高级页面" }).getAttribute("aria-expanded")).toBe("true");

    expect(document.documentElement.dataset.theme).toBe("dark");
    fireEvent.click(screen.getByRole("button", { name: "切换浅色或深色主题" }));
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(window.localStorage.getItem("etdx.theme")).toBe("light");
    fireEvent.click(screen.getByRole("button", { name: "切换浅色或深色主题" }));
    expect(document.documentElement.dataset.theme).toBe("dark");
  });

  it("opens the command palette with Ctrl+K, filters and navigates", async () => {
    window.location.hash = "#/overview";
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/health")) {
          return jsonResponse({
            service: "etdx-console",
            version: "3.3.8",
            schema_version: 23,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
          });
        }
        if (url.endsWith("/api/settings")) return jsonResponse({ items: [], restart_pending: false });
        if (url.endsWith("/api/security")) {
          return jsonResponse({
            remote: false,
            active_remote: false,
            token_set: false,
            port: 8787,
            requires_restart: false,
          });
        }
        if (url.endsWith("/api/overview")) return jsonResponse({ runs: [] });
        if (url.endsWith("/api/workbench/gates")) {
          return jsonResponse({
            source: "local",
            generated_at: "2026-04-02T07:00:00.000Z",
            trade_date: null,
            rule_version: "test",
            gates: [],
          });
        }
        if (url.endsWith("/api/tasks")) return jsonResponse({ tasks: [] });
        if (url.endsWith("/api/presets")) return jsonResponse({ presets: [] });
        if (url.endsWith("/api/egress")) return jsonResponse({});
        return jsonResponse({});
      }),
    );

    renderApp();
    await screen.findByRole("heading", { name: "今天的数据底座" });

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "搜索或跳转" });
    const input = within(dialog).getByRole("searchbox", { name: "搜索页面或工具" });
    fireEvent.change(input, { target: { value: "LLM 增强" } });
    expect(within(dialog).getByRole("option", { name: /设置 · LLM 增强/ })).toBeTruthy();

    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "搜索或跳转" })).toBeNull());

    fireEvent.click(screen.getByRole("button", { name: "搜索或跳转页面" }));
    const second = await screen.findByRole("dialog", { name: "搜索或跳转" });
    const secondInput = within(second).getByRole("searchbox", { name: "搜索页面或工具" });
    fireEvent.change(secondInput, { target: { value: "RPC" } });
    const option = within(second).getByRole("option", { name: /RPC 控制台/ });
    fireEvent.click(option);

    expect(await screen.findByRole("heading", { name: "RPC 探索台" })).toBeTruthy();
    expect(window.location.hash).toBe("#/rpc");
    expect(screen.queryByRole("dialog", { name: "搜索或跳转" })).toBeNull();
  });
});
