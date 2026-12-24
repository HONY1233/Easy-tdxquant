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
            service: "etdx-console",
            version: "3.3.8",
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
        if (url.endsWith("/api/selfcheck")) {
          return jsonResponse({ ok: true, checked_at: "2026-12-03T00:00:00Z", items: [] });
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

  it("creates a backup and restores only after the inline confirmation", async () => {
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
            service: "etdx-console",
            version: "3.3.8",
            schema_version: 13,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
          });
        }
        if (url.endsWith("/api/backups")) {
          return jsonResponse({
            directory: "/data/backups",
            backups: [{ name: "auto-2026-01-01.db", bytes: 2048, modified: 1_700_000_000 }],
          });
        }
        if (url.endsWith("/api/settings")) return jsonResponse(settingsSnapshot);
        if (url.endsWith("/api/maintenance/policy")) return jsonResponse({ policy });
        if (url.endsWith("/api/security")) {
          return jsonResponse({
            remote: false,
            active_remote: false,
            token_set: false,
            port: 8787,
            requires_restart: false,
          });
        }
        if (url.endsWith("/api/backup")) {
          return jsonResponse({ name: "manual-2026-01-02.db", path: "/data/backups/manual-2026-01-02.db", bytes: 1024 });
        }
        if (url.endsWith("/api/restore")) {
          return jsonResponse({
            restored: "auto-2026-01-01.db",
            safety: "manual-2026-01-02.db",
            restart_recommended: true,
          });
        }
        if (url.endsWith("/api/selfcheck")) {
          return jsonResponse({ ok: true, checked_at: "2026-12-03T00:00:00Z", items: [] });
        }
        return jsonResponse({});
      }),
    );

    renderSettings();

    fireEvent.click(await screen.findByRole("button", { name: "立即备份" }));
    await waitFor(() => {
      expect(calls.some((call) => call.method === "POST" && call.url.endsWith("/api/backup"))).toBe(true);
    });

    fireEvent.click(await screen.findByRole("button", { name: "恢复" }));
    expect(await screen.findByRole("button", { name: "确认恢复" })).toBeTruthy();
    expect(calls.some((call) => call.url.endsWith("/api/restore"))).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: "确认恢复" }));
    await waitFor(() => {
      const restore = calls.find((call) => call.url.endsWith("/api/restore"));
      expect(restore?.method).toBe("POST");
      expect(restore?.body).toEqual({ file: "auto-2026-01-01.db" });
    });
  });

  it("saves Sina limiter settings independently from CLS", async () => {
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
            service: "etdx-console",
            version: "3.3.8",
            schema_version: 21,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
          });
        }
        if (url.endsWith("/api/backups")) return jsonResponse({ directory: "/data/backups", backups: [] });
        if (url.endsWith("/api/settings") && method === "GET") return jsonResponse(settingsSnapshot);
        if (url.endsWith("/api/settings") && method === "PUT") {
          return jsonResponse({
            applied: ["news.sina.min_interval_ms"],
            restart_required: ["news.sina.min_interval_ms"],
          });
        }
        if (url.endsWith("/api/maintenance/policy")) return jsonResponse({ policy });
        if (url.endsWith("/api/security")) {
          return jsonResponse({
            remote: false,
            active_remote: false,
            token_set: false,
            port: 8787,
            requires_restart: false,
          });
        }
        if (url.endsWith("/api/selfcheck")) {
          return jsonResponse({ ok: true, checked_at: "2026-12-03T00:00:00Z", items: [] });
        }
        return jsonResponse({});
      }),
    );

    renderSettings();

    const select = await screen.findByLabelText("新浪请求最小间隔");
    fireEvent.change(select, { target: { value: "2000" } });

    await waitFor(() => {
      const put = calls.find((call) => call.method === "PUT" && call.url.endsWith("/api/settings"));
      expect(put?.body).toEqual({ items: { "news.sina.min_interval_ms": 2000 } });
    });

    const retryDelay = await screen.findByLabelText("新浪重试基础延迟");
    fireEvent.change(retryDelay, { target: { value: "4000" } });

    await waitFor(() => {
      const put = calls
        .filter((call) => call.method === "PUT" && call.url.endsWith("/api/settings"))
        .find(
          (call) =>
            (call.body as { items?: Record<string, number> } | undefined)?.items?.[
              "news.sina.retry_base_delay_ms"
            ] === 4000,
        );
      expect(put?.body).toEqual({ items: { "news.sina.retry_base_delay_ms": 4000 } });
    });
  });

  it("saves market radar limiter settings independently", async () => {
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
            service: "etdx-console",
            version: "3.3.8",
            schema_version: 23,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
          });
        }
        if (url.endsWith("/api/backups")) return jsonResponse({ directory: "/data/backups", backups: [] });
        if (url.endsWith("/api/settings") && method === "GET") return jsonResponse(settingsSnapshot);
        if (url.endsWith("/api/settings") && method === "PUT") {
          return jsonResponse({
            applied: ["market.timeout_ms"],
            restart_required: ["market.timeout_ms"],
          });
        }
        if (url.endsWith("/api/maintenance/policy")) return jsonResponse({ policy });
        if (url.endsWith("/api/security")) {
          return jsonResponse({
            remote: false,
            active_remote: false,
            token_set: false,
            port: 8787,
            requires_restart: false,
          });
        }
        if (url.endsWith("/api/selfcheck")) {
          return jsonResponse({ ok: true, checked_at: "2026-12-03T00:00:00Z", items: [] });
        }
        return jsonResponse({});
      }),
    );

    renderSettings();

    const select = await screen.findByLabelText("市场雷达请求超时");
    fireEvent.change(select, { target: { value: "15000" } });

    await waitFor(() => {
      const put = calls.find((call) => call.method === "PUT" && call.url.endsWith("/api/settings"));
      expect(put?.body).toEqual({ items: { "market.timeout_ms": 15000 } });
    });
  });

  it("scrolls to a requested section from the hash query", async () => {
    const scrollSpy = vi.fn();
    const original = Element.prototype.scrollIntoView;
    Element.prototype.scrollIntoView = scrollSpy;
    window.location.hash = "#/settings?section=settings-llm";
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
        if (url.endsWith("/api/backups")) return jsonResponse({ directory: "/data/backups", backups: [] });
        if (url.endsWith("/api/settings")) return jsonResponse(settingsSnapshot);
        if (url.endsWith("/api/maintenance/policy")) return jsonResponse({ policy });
        if (url.endsWith("/api/security")) {
          return jsonResponse({
            remote: false,
            active_remote: false,
            token_set: false,
            port: 8787,
            requires_restart: false,
          });
        }
        if (url.endsWith("/api/selfcheck")) {
          return jsonResponse({ ok: true, checked_at: "2026-12-03T00:00:00Z", items: [] });
        }
        return jsonResponse({});
      }),
    );
    try {
      renderSettings();
      await waitFor(() => {
        expect(scrollSpy).toHaveBeenCalledWith({ behavior: "smooth", block: "start" });
      });
    } finally {
      Element.prototype.scrollIntoView = original;
      window.location.hash = "";
    }
  });

  it("saves sector center limiter settings independently", async () => {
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
            service: "etdx-console",
            version: "3.3.8",
            schema_version: 38,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
          });
        }
        if (url.endsWith("/api/backups")) return jsonResponse({ directory: "/data/backups", backups: [] });
        if (url.endsWith("/api/settings") && method === "GET") return jsonResponse(settingsSnapshot);
        if (url.endsWith("/api/settings") && method === "PUT") {
          return jsonResponse({
            applied: ["sector.min_interval_ms"],
            restart_required: ["sector.min_interval_ms"],
          });
        }
        if (url.endsWith("/api/maintenance/policy")) return jsonResponse({ policy });
        if (url.endsWith("/api/security")) {
          return jsonResponse({
            remote: false,
            active_remote: false,
            token_set: false,
            port: 8787,
            requires_restart: false,
          });
        }
        if (url.endsWith("/api/selfcheck")) {
          return jsonResponse({ ok: true, checked_at: "2026-12-03T00:00:00Z", items: [] });
        }
        return jsonResponse({});
      }),
    );

    renderSettings();

    const interval = await screen.findByLabelText("板块请求最小间隔");
    fireEvent.change(interval, { target: { value: "10000" } });
    await waitFor(() => {
      const put = calls.find((call) => call.method === "PUT" && call.url.endsWith("/api/settings"));
      expect(put?.body).toEqual({ items: { "sector.min_interval_ms": 10000 } });
    });

    const budget = await screen.findByLabelText("板块单次操作预算");
    fireEvent.change(budget, { target: { value: "180000" } });
    await waitFor(() => {
      const put = calls
        .filter((call) => call.method === "PUT" && call.url.endsWith("/api/settings"))
        .find(
          (call) =>
            (call.body as { items?: Record<string, number> } | undefined)?.items?.[
              "sector.operation_budget_ms"
            ] === 180000,
        );
      expect(put?.body).toEqual({ items: { "sector.operation_budget_ms": 180000 } });
    });
  });
});
