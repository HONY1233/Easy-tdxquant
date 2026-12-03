// 设置页：每个控件都必须落到真实端点。这里覆盖两条最容易“看起来改了、
// 其实没发请求”的路径：自动备份开关和保留时长。
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { SettingsView } from "./settings";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

const policy = {
  raw_days: 30,
  snapshot_days: 30,
  news_days: 365,
  audit_days: 90,
  change_keep: 10_000,
  ticks_days: -1,
  ticks_days_watch: 60,
  minutes_days: 365,
  klines_days: -1,
};

const settingsSnapshot = {
  items: [
    { key: "backup.enabled", value: false, type: "bool", restart_required: false },
    { key: "backup.keep", value: 5, type: "int", restart_required: false },
    { key: "backup.hour", value: 2, type: "int", restart_required: false },
  ],
  restart_pending: false,
};

function renderSettings() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <SettingsView />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("SettingsView", () => {
  it("saves the backup switch and a retention choice through real requests", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/health")) {
          return jsonResponse({
            service: "eltdx-console",
            version: "3.6.0",
            schema_version: 13,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
          });
        }
        if (url.endsWith("/api/backups")) {
          return jsonResponse({ directory: "/data/backups", backups: [] });
        }
        if (url.endsWith("/api/settings") && method === "GET") {
          return jsonResponse(settingsSnapshot);
        }
        if (url.endsWith("/api/settings") && method === "PUT") {
          return jsonResponse({ applied: ["backup.enabled"], restart_required: [] });
        }
        if (url.endsWith("/api/maintenance/policy") && method === "GET") {
          return jsonResponse({ policy });
        }
        if (url.endsWith("/api/maintenance/policy") && method === "PUT") {
          return jsonResponse({ policy });
        }
        if (url.endsWith("/api/security") && method === "GET") {
          return jsonResponse({
            remote: false,
            active_remote: false,
            token_set: false,
            port: 8787,
            requires_restart: false,
          });
        }
        if (url.endsWith("/api/security/remote") && method === "PUT") {
          return jsonResponse({ remote: true, token: "abc123", requires_restart: true });
        }
        return jsonResponse({});
      }),
    );

    renderSettings();

    const toggle = await screen.findByLabelText("启用自动备份");
    fireEvent.click(toggle);

    await waitFor(() => {
      const put = calls.find((call) => call.method === "PUT" && call.url.endsWith("/api/settings"));
      expect(put?.body).toEqual({ items: { "backup.enabled": true } });
    });

    fireEvent.click(await screen.findByLabelText("原始快照保留 永久"));

    await waitFor(() => {
      const put = calls.find(
        (call) => call.method === "PUT" && call.url.endsWith("/api/maintenance/policy"),
      );
      expect(put?.body).toEqual({ raw_days: -1 });
    });

    fireEvent.click(await screen.findByLabelText("允许局域网访问"));

    await waitFor(() => {
      const put = calls.find(
        (call) => call.method === "PUT" && call.url.endsWith("/api/security/remote"),
      );
      expect(put?.body).toEqual({ remote: true });
    });
    expect(await screen.findByText("令牌只显示一次，请立即保存：")).toBeTruthy();
  });
});
