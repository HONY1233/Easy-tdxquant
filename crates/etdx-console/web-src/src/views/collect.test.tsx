import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CollectView } from "./collect";
import { TaskDrawer } from "@/components/task-drawer";
import type { Task } from "@/lib/types";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const now = "2026-12-19T08:00:00Z";

const pausedRun = {
  id: 10,
  task_id: 1,
  trigger: "schedule",
  mode: "incremental",
  status: "paused",
  rows: 12,
  bytes: 2048,
  pages: 2,
  total_shards: 4,
  watermark_before: "2026-12-18",
  watermark_after: null,
  started_at: now,
  finished_at: null,
  duration_ms: 1200,
  error: null,
};

const failedRun = {
  ...pausedRun,
  id: 9,
  trigger: "console",
  status: "failed",
  error: "synthetic timeout while fetching",
  finished_at: now,
  duration_ms: 3000,
};

function makeTask(overrides: Partial<Task> = {}): Task {
  return {
    id: 1,
    name: "任务A",
    port: 7710,
    dataset: "kline.daily",
    method: "bars.get",
    params: { code: ["sz000001"], period: "day", count: 200 },
    mode: "incremental",
    watermark_type: "trade_date",
    overlap_days: 0,
    shard_size: 50,
    max_pages: null,
    max_records: null,
    schedule_kind: "daily",
    schedule_expr: "17:30",
    schedule_valid: true,
    enabled: true,
    timeout_ms: 10000,
    retry: 2,
    concurrency: 1,
    retention_days: null,
    last_run_at: now,
    last_run: pausedRun as never,
    next_run_at: "2026-12-19T09:30:00Z",
    running: false,
    ...overrides,
  };
}

const presets = {
  presets: [
    {
      id: "market",
      name: "行情数据",
      task_count: 1,
      enabled_count: 1,
      enabled: true,
      task_ids: [1],
      speed: "steady",
      facets: [{ id: "market.kline", name: "日 K 线", task_count: 1, enabled_count: 1, enabled: true }],
      coverage: {
        symbols: 1,
        percent: null,
        freshness_at: now,
        rows_today: 100,
        datasets: { total: 1, fresh: 1, stale: 0, dead: 0, unknown: 0 },
      },
    },
  ],
};

const policy = {
  raw_days: 7,
  snapshot_days: 30,
  news_days: 365,
  audit_days: 90,
  change_keep: 10_000,
  ticks_days: -1,
  ticks_days_watch: 60,
  minutes_days: 365,
  klines_days: -1,
};

const datasetsPayload = {
  datasets: [
    {
      dataset: "kline.daily",
      scope_key: "port:7709",
      status: "failed",
      watermark: "2026-12-17",
      last_success_at: now,
      last_attempt_at: now,
      lag_hours: 30,
      health: "dead",
      reason: "consecutive_failures",
      consecutive_failures: 3,
      last_error: "upstream failed",
      rows: 1000,
      expectation: { prefix: "kline.", max_lag_hours: 24, stale_lag_hours: 72 },
    },
    {
      dataset: "news.market",
      scope_key: "home:hot",
      status: "paused",
      watermark: null,
      last_success_at: null,
      last_attempt_at: null,
      lag_hours: null,
      health: "unknown",
      reason: "never_attempted",
      consecutive_failures: 0,
      last_error: null,
      rows: 0,
      expectation: { prefix: "default", max_lag_hours: 48, stale_lag_hours: 96 },
    },
  ],
  summary: { total: 2, fresh: 0, stale: 0, dead: 1, unknown: 1 },
  measured_at: now,
};

function renderCollect(initial = "/collect") {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[initial]}>
        <CollectView />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

function renderDrawer(props: React.ComponentProps<typeof TaskDrawer>) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <TaskDrawer {...props} />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("CollectView", () => {
  it("shows tabs, paused runs, task filters and run detail resume", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/tasks")) {
          return jsonResponse({
            tasks: [
              makeTask(),
              makeTask({ id: 2, name: "任务B", enabled: false, running: true, last_run: null }),
            ],
          });
        }
        if (url.startsWith("/api/runs/10/resume")) {
          return jsonResponse({ run_id: 11, resumed_from: 10, status: "running" });
        }
        if (url.startsWith("/api/runs/10")) {
          return jsonResponse({
            run: pausedRun,
            shards: { success: 2, failed: 1, pending: 1, running: 0, recorded: 4 },
            failed_shards: [
              { shard_key: "shard-2", error: "synthetic timeout", rows: 0, updated_at: now },
            ],
            failed_shards_truncated: false,
          });
        }
        if (url.startsWith("/api/runs?")) {
          const params = new URLSearchParams(url.split("?")[1] ?? "");
          const all = [pausedRun, failedRun];
          const filtered = all.filter((run) => {
            if (params.get("task_id") && String(run.task_id) !== params.get("task_id")) return false;
            if (params.get("status") && run.status !== params.get("status")) return false;
            if (params.get("trigger") && run.trigger !== params.get("trigger")) return false;
            return true;
          });
          return jsonResponse({ runs: filtered, total: filtered.length, limit: 50, offset: 0 });
        }
        if (url.endsWith("/api/presets")) return jsonResponse(presets);
        if (url.endsWith("/api/schedule")) {
          return jsonResponse({
            now,
            tasks: [
              {
                id: 1,
                name: "任务A",
                enabled: true,
                schedule_kind: "daily",
                schedule_expr: "17:30",
                schedule_valid: true,
                last_started_at: now,
                next_run_at: "2026-12-19T09:30:00Z",
                running: false,
              },
            ],
          });
        }
        if (url.endsWith("/api/datasets")) return jsonResponse(datasetsPayload);
        if (url.endsWith("/api/methods")) return jsonResponse({ methods: ["bars.get"] });
        if (url.endsWith("/api/maintenance/policy")) return jsonResponse({ policy });
        return jsonResponse({});
      }),
    );

    renderCollect();

    await waitFor(() => {
      expect(
        screen
          .getAllByText("任务A")
          .some((element) => Boolean(element.closest("tr"))),
      ).toBe(true);
    });
    const taskRow = screen
      .getAllByText("任务A")
      .map((element) => element.closest("tr"))
      .find((element): element is HTMLTableRowElement => Boolean(element)) as HTMLTableRowElement;
    expect(screen.getByRole("tab", { name: "任务" }).getAttribute("aria-selected")).toBe("true");
    expect(within(taskRow).getByText("已暂停")).toBeTruthy();
    expect(within(taskRow).getByText("每日 17:30")).toBeTruthy();
    // Disabled task must show 已停用 rather than a next run.
    const rowB = (await screen.findByText("任务B")).closest("tr") as HTMLTableRowElement;
    expect(within(rowB).getAllByText("已停用").length).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole("tab", { name: "运行" }));
    expect(await screen.findByText("运行记录")).toBeTruthy();
    expect((await screen.findAllByText("已暂停")).length).toBeGreaterThan(0);
    expect(screen.getAllByText("任务A").length).toBeGreaterThan(0);

    // Run detail drawer uses GET /api/runs/{id} and exposes resume.
    fireEvent.click(screen.getAllByRole("button", { name: "详情" })[0]);
    expect(await screen.findByText("分片进度")).toBeTruthy();
    expect(screen.getByText("shard-2")).toBeTruthy();
    expect(screen.getAllByText("数据源响应超时，稍后会自动重试").length).toBeGreaterThan(0);
    const dialog = screen.getByRole("dialog", { name: "运行 #10 详情" });
    fireEvent.click(within(dialog).getByRole("button", { name: "续跑" }));
    await waitFor(() => {
      expect(
        calls.some(
          (call) => call.method === "POST" && call.url.endsWith("/api/runs/10/resume"),
        ),
      ).toBe(true);
    });

    // Clicking a task's last-run cell filters runs by that task.
    fireEvent.click(screen.getByRole("tab", { name: "任务" }));
    const row = (await screen.findAllByText("任务A"))
      .map((element) => element.closest("tr"))
      .find((element): element is HTMLTableRowElement => Boolean(element)) as HTMLTableRowElement;
    fireEvent.click(within(row).getByTitle("查看该任务的运行记录"));
    await waitFor(() => {
      const select = screen.getByLabelText("按任务筛选运行") as HTMLSelectElement;
      expect(select.value).toBe("1");
    });
  });

  it("filters runs by time range and configures task columns and density", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/tasks")) return jsonResponse({ tasks: [makeTask()] });
        if (url.endsWith("/api/presets")) return jsonResponse(presets);
        if (url.endsWith("/api/schedule")) return jsonResponse({ now, tasks: [] });
        if (url.startsWith("/api/runs")) return jsonResponse({ runs: [], total: 0, limit: 50, offset: 0 });
        return jsonResponse({});
      }),
    );

    renderCollect("/collect?tab=runs");
    await screen.findByText("运行记录");

    fireEvent.change(screen.getByLabelText("按时间范围筛选运行"), {
      target: { value: "custom" },
    });
    fireEvent.change(screen.getByLabelText("运行开始日期"), {
      target: { value: "2026-12-01" },
    });
    fireEvent.change(screen.getByLabelText("运行结束日期"), {
      target: { value: "2026-12-02" },
    });
    const expectedFrom = new Date("2026-12-01T00:00:00.000").toISOString();
    const expectedTo = new Date("2026-12-02T23:59:59.999").toISOString();
    await waitFor(() => {
      const request = calls.find((call) => {
        if (!call.url.startsWith("/api/runs?")) return false;
        const params = new URLSearchParams(call.url.split("?")[1] ?? "");
        return params.get("from") === expectedFrom && params.get("to") === expectedTo;
      });
      expect(request).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("tab", { name: "任务" }));
    await screen.findByText("任务A");
    expect(screen.getByRole("columnheader", { name: "调度" })).toBeTruthy();
    fireEvent.click(screen.getByLabelText("显示列：调度"));
    expect(screen.queryByRole("columnheader", { name: "调度" })).toBeNull();
    fireEvent.change(screen.getByLabelText("表格密度"), { target: { value: "compact" } });
    expect(document.querySelector("table")?.className).toContain("text-[12px]");
  });

  it("supports bulk actions, delete confirmation, clone and preset speed confirmation", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/tasks")) {
          return jsonResponse({ tasks: [makeTask(), makeTask({ id: 2, name: "任务B" })] });
        }
        if (url.endsWith("/api/tasks/bulk")) {
          return jsonResponse({ action: body.action, succeeded: body.ids.length, failed: 0, results: body.ids.map((id: number) => ({ id, ok: true })) });
        }
        if (url.endsWith("/api/presets") && method === "GET") return jsonResponse(presets);
        if (url.startsWith("/api/presets/market")) {
          return jsonResponse({ id: "market", speed: "fast", shard_size: 100, concurrency: 4, changed: 1 });
        }
        if (url.endsWith("/api/schedule")) return jsonResponse({ now, tasks: [] });
        if (url.endsWith("/api/methods")) return jsonResponse({ methods: ["bars.get"] });
        if (url.startsWith("/api/runs")) return jsonResponse({ runs: [], total: 0, limit: 50, offset: 0 });
        return jsonResponse({});
      }),
    );

    renderCollect();

    expect(await screen.findByText("任务B")).toBeTruthy();

    // Bulk disable selected task.
    fireEvent.click(screen.getByLabelText("选择任务 任务A"));
    expect(screen.getByText("已选 1 项")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "停用" }));
    await waitFor(() => {
      const bulk = calls.find((call) => call.url.endsWith("/api/tasks/bulk"));
      expect(bulk?.body).toEqual({ action: "disable", ids: [1] });
    });

    // Row delete is confirmed before calling the bulk delete endpoint.
    const rowB = (await screen.findByText("任务B")).closest("tr") as HTMLElement;
    fireEvent.click(within(rowB).getByRole("button", { name: "删除" }));
    expect(await screen.findByText(/将删除 1 个任务/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "确认删除" }));
    await waitFor(() => {
      expect(
        calls.some(
          (call) =>
            call.url.endsWith("/api/tasks/bulk") &&
            (call.body as { action?: string } | undefined)?.action === "delete",
        ),
      ).toBe(true);
    });

    // Clone opens the drawer prefilled with the copied task, preserving port.
    const rowA = (await screen.findByText("任务A")).closest("tr") as HTMLElement;
    fireEvent.click(within(rowA).getByRole("button", { name: "复制" }));
    expect(await screen.findByRole("dialog", { name: "新建采集任务" })).toBeTruthy();
    expect((screen.getByDisplayValue("任务A 副本") as HTMLInputElement).value).toBe("任务A 副本");
    expect((screen.getByDisplayValue("7710") as HTMLInputElement).value).toBe("7710");
    fireEvent.click(screen.getByRole("button", { name: "关闭" }));

    // Speed change requires confirmation and sends PUT /api/presets/{id}.
    fireEvent.click(screen.getByRole("button", { name: "行情数据 速度 更快" }));
    expect(screen.getByText(/自定义值会被改写/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "确认切换" }));
    await waitFor(() => {
      const put = calls.find(
        (call) => call.method === "PUT" && call.url.endsWith("/api/presets/market"),
      );
      expect(put?.body).toEqual({ speed: "fast" });
    });
  });

  it("renders all retention keys, shows permanent for -1 and prunes after confirmation", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/maintenance/policy")) return jsonResponse({ policy });
        if (url.endsWith("/api/maintenance/prune")) {
          return jsonResponse({
            policy,
            report: {
              payloads: 2,
              snapshots: 3,
              news_articles: 0,
              news_bodies: 0,
              audit: 1,
              changes: 0,
              ticks: 4,
              minutes: 5,
              klines: 6,
              task_rows: 1,
              vacuumed: true,
              auto_vacuum: true,
            },
          });
        }
        if (url.endsWith("/api/tasks")) return jsonResponse({ tasks: [] });
        if (url.startsWith("/api/runs")) return jsonResponse({ runs: [], total: 0 });
        return jsonResponse({});
      }),
    );

    renderCollect("/collect?tab=retention");

    expect(await screen.findByText("保留策略")).toBeTruthy();
    expect(await screen.findByText("逐笔成交（自选）")).toBeTruthy();
    for (const label of [
      "原始载荷",
      "行情快照",
      "新闻（列表与正文共用）",
      "审计",
      "变更保留",
      "逐笔成交（全部）",
      "逐笔成交（自选）",
      "分时",
      "K 线",
    ]) {
      expect(screen.getAllByText(label).length).toBeGreaterThan(0);
    }
    expect(screen.getAllByText("永久").length).toBeGreaterThanOrEqual(2);

    fireEvent.click(screen.getByRole("button", { name: "立即清理" }));
    expect(screen.getByText("确认立即清理")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "确认清理" }));
    expect(await screen.findByText("清理报告")).toBeTruthy();
    expect(screen.getByText("已执行增量 vacuum")).toBeTruthy();
    expect(screen.getByText("任务级清理")).toBeTruthy();
    const prune = calls.find((call) => call.method === "POST" && call.url.endsWith("/api/maintenance/prune"));
    expect(prune).toBeTruthy();
  });

  it("opens a run detail directly from a deep link", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/tasks")) return jsonResponse({ tasks: [makeTask()] });
        if (url.startsWith("/api/runs/10")) {
          return jsonResponse({
            run: pausedRun,
            shards: { success: 2, failed: 0, pending: 2, running: 0, recorded: 2 },
            failed_shards: [],
            failed_shards_truncated: false,
          });
        }
        if (url.startsWith("/api/runs?")) {
          return jsonResponse({ runs: [pausedRun], total: 1, limit: 50, offset: 0 });
        }
        return jsonResponse({});
      }),
    );

    renderCollect("/collect?tab=runs&run=10");

    expect(screen.getByRole("tab", { name: "运行" }).getAttribute("aria-selected")).toBe("true");
    expect(await screen.findByRole("dialog", { name: "运行 #10 详情" })).toBeTruthy();
    expect(await screen.findByText("分片进度")).toBeTruthy();
    expect(screen.getByText("没有失败分片。")).toBeTruthy();
  });

  it("shows health reasons, coverage gaps and seeds news tasks", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    let coverageQuery = "";
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/tasks")) return jsonResponse({ tasks: [makeTask()] });
        if (url.endsWith("/api/datasets")) return jsonResponse(datasetsPayload);
        if (url.startsWith("/api/datasets/kline.daily/coverage")) {
          coverageQuery = url;
          return jsonResponse({
            dataset: "kline.daily",
            code: "sz000001",
            from: "2026-11-19",
            to: "2026-12-19",
            calendar: "workdays",
            expected: 22,
            present: 20,
            missing: ["2026-12-01", "2026-12-02"],
            missing_count: 2,
          });
        }
        if (url.endsWith("/api/news/seed")) {
          return jsonResponse({ created: [{ id: 5, scope_key: "home:hot" }], skipped: ["home:all"], enabled_channels: 2 });
        }
        if (url.endsWith("/api/tasks/1/run")) {
          return jsonResponse({ run_id: 12, task_id: 1, status: "running" });
        }
        return jsonResponse({});
      }),
    );

    renderCollect("/collect?tab=health");

    expect(await screen.findByText("连续失败")).toBeTruthy();
    expect(screen.getByText(/期望 24h \/ 停更 72h/)).toBeTruthy();
    expect(screen.getByText("任务 #1 任务A")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "查询覆盖" }));
    expect(await screen.findByText("2026-12-01")).toBeTruthy();
    expect(screen.getByText("2026-12-02")).toBeTruthy();
    const params = new URLSearchParams(coverageQuery.split("?")[1] ?? "");
    expect(params.get("code")).toBe("sz000001");
    expect(params.get("from")).toBeTruthy();
    expect(params.get("to")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "运行补齐任务 #1" }));
    await waitFor(() => {
      expect(calls.some((call) => call.method === "POST" && call.url.endsWith("/api/tasks/1/run"))).toBe(true);
    });

    fireEvent.click(screen.getByRole("button", { name: "播种新闻任务" }));
    await waitFor(() => {
      expect(calls.some((call) => call.method === "POST" && call.url.endsWith("/api/news/seed"))).toBe(true);
    });
  });
});

describe("TaskDrawer", () => {
  it("preserves port on edit, warns on dirty close, and shows correct hints", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.endsWith("/api/methods")) return jsonResponse({ methods: ["bars.get"] });
        if (url.endsWith("/api/tasks/validate")) return jsonResponse({ ok: true, errors: [] });
        return jsonResponse({});
      }),
    );
    const confirm = vi.spyOn(window, "confirm").mockReturnValue(false);
    const onSubmit = vi.fn(async () => {});
    const onClose = vi.fn();
    const task = makeTask();
    renderDrawer({ task, pending: false, onClose, onSubmit });

    expect(screen.getByText("空 = 单页；仅 params.page 分页时生效")).toBeTruthy();
    expect(screen.getByText("空 = 沿用全局策略；填写后清理该任务写入且超期的数据（自选逐笔仍受保护）")).toBeTruthy();
    expect(screen.getByText("设置后才会推进水位")).toBeTruthy();
    const portInput = screen.getByDisplayValue("7710") as HTMLInputElement;
    expect(portInput.value).toBe("7710");

    fireEvent.change(screen.getByDisplayValue("任务A"), { target: { value: "任务A改" } });
    fireEvent.click(screen.getAllByRole("button", { name: "关闭" })[0]);
    expect(confirm).toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "保存修改" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    const [input] = onSubmit.mock.calls[0] as unknown as [{ port: number; name: string }];
    expect(input.port).toBe(7710);
    expect(input.name).toBe("任务A改");
    const validate = calls.find((call) => call.url.endsWith("/api/tasks/validate"));
    expect(validate?.method).toBe("POST");
  });

  it("maps server validation errors to fields without submitting", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/api/methods")) return jsonResponse({ methods: ["bars.get"] });
        if (url.endsWith("/api/tasks/validate")) {
          return jsonResponse({
            ok: false,
            errors: [{ field: "shard_size", message: "分片大小需在 1–100000 之间", hint: "改小一点" }],
          });
        }
        return jsonResponse({});
      }),
    );
    const onSubmit = vi.fn();
    renderDrawer({ task: makeTask(), pending: false, onClose: vi.fn(), onSubmit });

    fireEvent.click(screen.getByRole("button", { name: "保存修改" }));
    expect(await screen.findByText("分片大小需在 1–100000 之间（改小一点）")).toBeTruthy();
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("walks the creation wizard through template, validation and preview", async () => {
    const calls: { url: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, body });
        if (url.endsWith("/api/methods")) return jsonResponse({ methods: ["bars.get"] });
        if (url.endsWith("/api/tasks/validate")) return jsonResponse({ ok: true, errors: [] });
        return jsonResponse({});
      }),
    );
    const onSubmit = vi.fn(async () => {});
    renderDrawer({ task: null, seed: null, pending: false, onClose: vi.fn(), onSubmit });

    expect(screen.getByText("新建采集任务 · 1/3")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /日线全市场/ }));
    fireEvent.click(screen.getByRole("button", { name: "下一步" }));
    expect(await screen.findByDisplayValue("日线全市场")).toBeTruthy();
    expect(screen.getByDisplayValue("kline.daily")).toBeTruthy();
    expect(screen.getByDisplayValue("17:30")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "下一步" }));
    expect(await screen.findByText("确认任务")).toBeTruthy();
    expect(screen.getByText(/预计耗时/)).toBeTruthy();
    expect(calls.some((call) => call.url.endsWith("/api/tasks/validate"))).toBe(true);

    fireEvent.click(screen.getByRole("button", { name: "创建并运行" }));
    await waitFor(() => expect(onSubmit).toHaveBeenCalled());
    expect((onSubmit.mock.calls[0] as unknown as [unknown, boolean])[1]).toBe(true);
  });
});
