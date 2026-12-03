// 运维页的行为测试：页面拿到健康信息与备份列表后，创建与恢复都必须真的
// 发出请求，而不是只改本地状态。恢复按钮前面还有一次确认——这条路径最怕
// 的是"确认了但没发请求"或"没确认就覆盖数据库"。
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { OpsView } from "./ops";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

function renderOps() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <OpsView />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("OpsView", () => {
  it("shows database and backup directory, then creates a backup", async () => {
    const calls: { url: string; body?: unknown }[] = [];
    let backups = [] as { name: string; bytes: number; modified: number }[];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, body });
        if (url.endsWith("/api/health")) {
          return jsonResponse({
            service: "eltdx-console",
            version: "3.6.0",
            schema_version: 13,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
          });
        }
        if (url.endsWith("/api/backups")) {
          return jsonResponse({ directory: "/data/backups", backups });
        }
        if (url.endsWith("/api/backup")) {
          backups = [{ name: "manual.db", bytes: 1024, modified: 1_800_000_000 }];
          return jsonResponse({ name: "manual.db", path: "/data/backups/manual.db", bytes: 1024 });
        }
        if (url.endsWith("/api/news/channels")) return jsonResponse({ items: [] });
        if (url.includes("/api/runs")) return jsonResponse({ runs: [] });
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderOps();

    expect(await screen.findByText("/data/console.db")).toBeTruthy();
    expect(screen.getByText("/data/backups")).toBeTruthy();
    expect(screen.getByText("APPDATA")).toBeTruthy();
    expect(screen.getByText("还没有备份")).toBeTruthy();

    fireEvent.change(screen.getByPlaceholderText("名称（可空，默认按时间）"), {
      target: { value: "manual" },
    });
    fireEvent.click(screen.getByRole("button", { name: "创建备份" }));

    expect(await screen.findByText("manual.db")).toBeTruthy();
    const post = calls.find((call) => call.url.endsWith("/api/backup"));
    expect(post?.body).toEqual({ name: "manual" });
  });

  it("restores only after the confirmation and sends the file name", async () => {
    const calls: { url: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, body });
        if (url.endsWith("/api/health")) {
          return jsonResponse({
            service: "eltdx-console",
            version: "3.6.0",
            schema_version: 13,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: true },
          });
        }
        if (url.endsWith("/api/backups")) {
          return jsonResponse({
            directory: "/data/backups",
            backups: [{ name: "nightly.db", bytes: 2048, modified: 1_800_000_000 }],
          });
        }
        if (url.endsWith("/api/restore")) {
          return jsonResponse({
            restored: "nightly.db",
            safety: "/data/backups/console-before-restore-1.db",
            restart_recommended: true,
          });
        }
        if (url.endsWith("/api/news/channels")) return jsonResponse({ items: [] });
        if (url.includes("/api/runs")) return jsonResponse({ runs: [] });
        throw new Error(`unexpected ${url}`);
      }),
    );
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);

    renderOps();

    expect(await screen.findByText("便携模式")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", { name: "恢复" }));

    expect(confirm).toHaveBeenCalledTimes(1);
    await waitFor(() => {
      const post = calls.find((call) => call.url.endsWith("/api/restore"));
      expect(post?.body).toEqual({ file: "nightly.db" });
    });
  });

  it("translates a failed run into plain language", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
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
        if (url.endsWith("/api/news/channels")) return jsonResponse({ items: [] });
        if (url.includes("/api/runs")) {
          return jsonResponse({
            runs: [
              {
                id: 7,
                task_id: 1,
                trigger: "manual",
                mode: "full",
                status: "failed",
                rows: 0,
                bytes: 0,
                pages: 0,
                started_at: "2026-12-03T08:00:00Z",
                finished_at: "2026-12-03T08:00:10Z",
                duration_ms: 10_000,
                error: "connection refused",
              },
            ],
          });
        }
        return jsonResponse({});
      }),
    );

    renderOps();
    expect(await screen.findByText(/连不上数据源/)).toBeTruthy();
  });

  it("does not restore when the confirmation is dismissed", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        calls.push(url);
        if (url.endsWith("/api/health")) {
          return jsonResponse({
            service: "eltdx-console",
            version: "3.6.0",
            schema_version: 13,
            db: { writable: true, auto_vacuum: 2, path: "/data/console.db", portable: false },
          });
        }
        if (url.endsWith("/api/backups")) {
          return jsonResponse({
            directory: "/data/backups",
            backups: [{ name: "nightly.db", bytes: 2048, modified: 1_800_000_000 }],
          });
        }
        if (url.endsWith("/api/news/channels")) return jsonResponse({ items: [] });
        if (url.includes("/api/runs")) return jsonResponse({ runs: [] });
        throw new Error(`unexpected ${url}`);
      }),
    );
    vi.spyOn(window, "confirm").mockReturnValue(false);

    renderOps();
    fireEvent.click(await screen.findByRole("button", { name: "恢复" }));

    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(calls.some((url) => url.endsWith("/api/restore"))).toBe(false);
  });
});
