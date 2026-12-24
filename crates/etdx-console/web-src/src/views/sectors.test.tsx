import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SectorsView } from "./sectors";
import type {
  SectorDetailResponse,
  SectorFlowsResponse,
  SectorMembersResponse,
  SectorNewsResponse,
  SectorOverviewResponse,
  SectorSeriesPoint,
  SectorStatusResponse,
} from "@/api/sectors";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const TRADE_DATES = [
  "2026-12-15",
  "2026-12-16",
  "2026-12-17",
  "2026-12-18",
  "2026-12-19",
  "2026-12-22",
  "2026-12-23",
];

function seriesPoints(options: {
  withChange?: boolean;
} = {}): SectorSeriesPoint[] {
  return [...TRADE_DATES].reverse().map((date, index) => ({
    trade_date: date,
    source: "f10",
    index_value: 1300 + (TRADE_DATES.length - index) * 5.5,
    change_pct: options.withChange ? (index === 0 ? 1.25 : -0.4) : null,
    // 后端板块解析器只产出 unknown，界面始终按原始值展示。
    change_pct_unit: "unknown",
    turnover_amount: 12219684864 + index * 1000,
    amount_unit: "unknown",
    up_count: 5,
    down_count: 42,
    member_count: 49,
  }));
}

const OVERVIEW: SectorOverviewResponse = {
  as_of: "2026-12-24",
  days: 7,
  items: [
    {
      sector_id: "tdx:880472",
      namespace: "tdx",
      sector_code: "880472",
      sector_name: "证券",
      category: "industry",
      level: null,
      member_count: 49,
      watched: true,
      aliases: ["券商"],
      series_source: "f10",
      chart_metric: "index_value",
      latest: { ...seriesPoints()[0], change_pct: 0.55 },
      seven_day: seriesPoints(),
      flow_source: "f10",
      flow_latest: {
        trade_date: "2026-12-23",
        source: "f10",
        stock_code: "",
        main_net: -983676674,
        main_net_ratio: null,
        amount_unit: "unknown",
        ratio_unit: "unknown",
      },
      stale: false,
      status: "ok",
      fetched_at: "2026-12-24T00:10:00.000Z",
      mixed_source: false,
      sources: ["f10", "tdx"],
      warnings: ["资金/涨跌幅单位未确认，按原始值展示"],
    },
    {
      sector_id: "em:BK0475",
      namespace: "em",
      sector_code: "BK0475",
      sector_name: "银行",
      category: "industry",
      level: null,
      member_count: 42,
      watched: false,
      aliases: [],
      series_source: "em",
      chart_metric: "change_pct",
      latest: {
        ...seriesPoints({ withChange: true })[0],
        source: "em",
        change_pct: 1.25,
        change_pct_unit: "unknown",
      },
      seven_day: seriesPoints({ withChange: true }).map((point) => ({
        ...point,
        source: "em",
      })),
      flow_source: "em",
      flow_latest: {
        trade_date: "2026-12-23",
        source: "em",
        stock_code: "",
        main_net: 123456,
        main_net_ratio: 12.5,
        amount_unit: "unknown",
        ratio_unit: "percentage_points",
      },
      stale: true,
      status: "stale",
      fetched_at: "2026-12-24T00:20:00.000Z",
      mixed_source: false,
      sources: ["em"],
      warnings: [],
    },
  ],
  total: 2,
  limit: 50,
  offset: 0,
  degraded: false,
  warnings: [],
};

const DETAILS: Record<string, SectorDetailResponse> = Object.fromEntries(
  OVERVIEW.items.map((item) => [
    item.sector_id,
    {
      sector: {
        sector_id: item.sector_id,
        namespace: item.namespace,
        sector_code: item.sector_code,
        sector_name: item.sector_name,
        category: item.category,
        level: item.level,
        parent_id: null,
        member_count: item.member_count,
        aliases: item.aliases,
        watched: item.watched,
        note: item.sector_id === "tdx:880472" ? "主线观察" : null,
        latest_trade_date: item.latest?.trade_date ?? null,
        fetched_at: item.fetched_at,
      },
      watch: item.watched
        ? { watched: true, note: item.sector_id === "tdx:880472" ? "主线观察" : null }
        : null,
      aliases: item.aliases.map((alias) => ({
        alias,
        alias_key: alias.toLowerCase(),
        note: "常用简称",
        created_at: "2026-12-24T00:00:00.000Z",
        updated_at: "2026-12-24T00:00:00.000Z",
      })),
      series_source: item.series_source,
      latest: item.latest,
      chart_metric: item.chart_metric,
      seven_day: item.seven_day,
      flow_source: item.flow_source,
      flow_latest: item.flow_latest,
      meta: {
        amount_unit: "unknown",
        change_pct_unit: "unknown",
        ratio_unit: "unknown",
        stale: item.stale,
        sources: item.sources,
        mixed_source: item.mixed_source,
        warnings: item.warnings,
      },
    },
  ]),
);

const MEMBERS: SectorMembersResponse = {
  sector_id: "tdx:880472",
  sector_name: "证券",
  items: [
    {
      stock_code: "600030",
      stock_name: "中信证券",
      exchange: "sh",
      weight: null,
      in_date: null,
      source: "em",
      fetched_at: "2026-12-24T00:10:00.000Z",
    },
  ],
  total: 1,
  limit: 50,
  offset: 0,
  stale: false,
  degraded: false,
  warnings: [],
};

function flowsResponse(scope: "sector" | "member"): SectorFlowsResponse {
  return {
    sector_id: "tdx:880472",
    scope,
    from: "2026-12-17",
    to: "2026-12-23",
    flow_source: "f10",
    items: [
      {
        trade_date: "2026-12-23",
        source: "f10",
        stock_code: scope === "member" ? "600030" : "",
        main_net: scope === "member" ? 52000000 : -983676674,
        main_net_ratio: 12.5,
        super_large_net: -2253107477,
        large_net: null,
        medium_net: null,
        small_net: null,
        main_buy_net: null,
        amount_unit: "unknown",
        ratio_unit: "unknown",
        extra: { N006: -2253107477, N010: -4693576860.5 },
        fetched_at: "2026-12-24T00:10:00.000Z",
      },
    ],
    unit_note: "金额单位未确认，按原始值展示，不换算为元",
    degraded: false,
    warnings: [],
  };
}

const NEWS: SectorNewsResponse = {
  sector_id: "tdx:880472",
  keywords: ["证券", "券商"],
  items: [
    {
      id: 123,
      source: "cls",
      kind: "telegraph",
      title: "券商板块午后走强",
      summary: "证券板块异动拉升。",
      published_at: "2026-12-23 16:42:00",
      url: "https://example.com/news/123",
      news_category: "news.market",
      stocks: [{ code: "600030", name: "中信证券", change_percent: null }],
      matched_by: "alias:券商",
    },
  ],
  total: 1,
  limit: 10,
  offset: 0,
  degraded: false,
  warnings: [],
};

function statusResponse(overrides: Partial<SectorStatusResponse> = {}): SectorStatusResponse {
  return {
    min_interval_ms: 5000,
    jitter_percent: 20,
    max_retries: 1,
    retry_base_delay_ms: 2000,
    cooldown_ms: 1800000,
    timeout_ms: 15000,
    operation_budget_ms: 90000,
    requests_started: 2,
    completed_requests: 2,
    retries: 0,
    consecutive_failures: 0,
    cooldown_remaining_ms: 0,
    last_success_at: 1798060000,
    last_error_at: null,
    last_error: null,
    cache_entries: 1,
    cache_hits: 2,
    cache_misses: 1,
    cache_coalesced: 0,
    counts: {
      catalog: 2,
      members: 1,
      snapshots: 14,
      flows: 8,
      watchlist: 1,
      aliases: 1,
    },
    last_snapshot_at: null,
    last_flow_at: null,
    sources: { tdx: "disabled", em: "available", kph: "available", cninfo: "unverified" },
    ...overrides,
  };
}

interface Call {
  url: string;
  path: string;
  search: URLSearchParams;
  method: string;
  body: unknown;
}

interface MockOptions {
  overview?: SectorOverviewResponse;
  status?: SectorStatusResponse;
  refreshError?: boolean;
  deferredRefresh?: { promise: Promise<Response> };
}

function installFetch(options: MockOptions = {}) {
  const calls: Call[] = [];
  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const parsed = new URL(url, "http://localhost");
    const path = decodeURIComponent(parsed.pathname);
    let body: unknown = undefined;
    if (init?.body) {
      try {
        body = JSON.parse(String(init.body));
      } catch {
        body = String(init.body);
      }
    }
    calls.push({ url, path, search: parsed.searchParams, method, body });

    if (path === "/api/sectors/overview" && method === "GET") {
      return jsonResponse(options.overview ?? OVERVIEW);
    }
    if (path === "/api/sectors/status" && method === "GET") {
      return jsonResponse(options.status ?? statusResponse());
    }
    const detailMatch = /^\/api\/sectors\/(tdx:880472|em:BK0475)$/.exec(path);
    if (detailMatch && method === "GET") {
      return jsonResponse(DETAILS[detailMatch[1]]);
    }
    if (path === "/api/sectors/tdx:880472/members" && method === "GET") {
      return jsonResponse(MEMBERS);
    }
    if (path === "/api/sectors/tdx:880472/flows" && method === "GET") {
      const scope = parsed.searchParams.get("scope") === "member" ? "member" : "sector";
      return jsonResponse(flowsResponse(scope));
    }
    if (path === "/api/sectors/tdx:880472/news" && method === "GET") {
      return jsonResponse(NEWS);
    }
    if (path === "/api/sectors/tdx:880472/aliases") {
      if (method === "GET") {
        return jsonResponse({ sector_id: "tdx:880472", items: DETAILS["tdx:880472"].aliases });
      }
      if (method === "POST") {
        const payload = body as { alias: string; note?: string };
        return jsonResponse(
          {
            sector_id: "tdx:880472",
            alias: payload.alias,
            alias_key: payload.alias.toLowerCase(),
            note: payload.note ?? null,
            created_at: "2026-12-24T01:00:00.000Z",
            updated_at: "2026-12-24T01:00:00.000Z",
            created: true,
          },
          201,
        );
      }
      if (method === "DELETE") {
        const payload = body as { alias: string };
        return jsonResponse({
          sector_id: "tdx:880472",
          alias: payload.alias,
          alias_key: payload.alias.toLowerCase(),
          removed: true,
        });
      }
    }
    if (path === "/api/sectors/tdx:880472/refresh" && method === "POST") {
      if (options.refreshError) {
        return jsonResponse(
          {
            error: {
              code: "sector_cooldown",
              message: "upstream cooldown active",
              hint: "等待冷却后再试",
            },
          },
          429,
        );
      }
      if (options.deferredRefresh) return options.deferredRefresh.promise;
      return jsonResponse({
        ok: true,
        kind: "snapshot",
        sector_id: "tdx:880472",
        source: "f10",
        upserted: { catalog: 0, members: 0, snapshots: 7, flows: 0 },
        degraded: false,
        warnings: [],
        diagnostics: { requests_started: 1, requests_completed: 1, retries: 0 },
      });
    }
    if (path === "/api/sectors/watchlist" && method === "POST") {
      const payload = body as { sector_id: string; note?: string };
      return jsonResponse(
        {
          sector_id: payload.sector_id,
          note: payload.note ?? null,
          created_at: "2026-12-24T01:00:00.000Z",
          updated_at: "2026-12-24T01:00:00.000Z",
          created: true,
        },
        201,
      );
    }
    if (path.startsWith("/api/sectors/watchlist/") && method === "DELETE") {
      const sectorId = path.slice("/api/sectors/watchlist/".length);
      return jsonResponse({ sector_id: sectorId, removed: true });
    }
    throw new Error(`unexpected ${method} ${url}`);
  });
  vi.stubGlobal("fetch", fetchMock);
  return { calls, fetchMock };
}

function renderSectors() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <SectorsView />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  window.location.hash = "";
  vi.unstubAllGlobals();
});

describe("SectorsView", () => {
  it("loads overview and status locally without upstream refresh, shows sources and cooldown", async () => {
    window.location.hash = "#/sectors";
    const { calls } = installFetch({
      status: statusResponse({ cooldown_remaining_ms: 125000 }),
    });
    renderSectors();

    expect(await screen.findByText("证券")).toBeTruthy();
    expect(await screen.findByText("银行")).toBeTruthy();

    expect(calls.some((call) => call.path === "/api/sectors/overview")).toBe(true);
    expect(calls.some((call) => call.path === "/api/sectors/status")).toBe(true);
    expect(calls.some((call) => call.url.includes("refresh=true"))).toBe(false);
    expect(calls.some((call) => call.method === "POST")).toBe(false);
    // 未选中时不应请求 detail/members/flows/news。
    expect(calls.some((call) => call.path.endsWith("/tdx:880472"))).toBe(false);
    expect(calls.some((call) => call.path.includes("/members"))).toBe(false);
    expect(calls.some((call) => call.path.includes("/flows"))).toBe(false);
    expect(calls.some((call) => call.path.includes("/news"))).toBe(false);

    expect(screen.getByText("序列 f10")).toBeTruthy();
    expect(screen.getAllByText("资金 em").length).toBeGreaterThan(0);
    expect(screen.getAllByText("序列 em").length).toBeGreaterThan(0);
    expect(screen.getAllByText("资金 f10").length).toBeGreaterThan(0);
    expect(screen.getByText("资金/涨跌幅单位未确认，按原始值展示")).toBeTruthy();
    expect(screen.getAllByText(/冷却中 125s/).length).toBeGreaterThan(0);
    expect(screen.getAllByText("过期").length).toBeGreaterThan(0);
    // 后端只产出未知单位，涨跌幅均按原始值展示且不显示百分号。
    expect(screen.queryByText("+1.25%")).toBeNull();
    expect(screen.getAllByText("原始").length).toBeGreaterThan(0);
    expect(document.body.textContent).toContain("1.25");
  });

  it("initializes selection from URL-encoded hash and loads detail, chart, flows, members, news", async () => {
    window.location.hash = "#/sectors?sector=tdx%3A880472";
    const { calls } = installFetch();
    renderSectors();

    expect(await screen.findByText("证券 · 板块详情")).toBeTruthy();
    expect(await screen.findByText("中信证券")).toBeTruthy();
    expect(await screen.findByText("券商板块午后走强")).toBeTruthy();
    expect(await screen.findByTestId("sector-seven-day")).toBeTruthy();
    expect(screen.getByTestId("sector-seven-day").querySelector("[data-testid=\"sector-seven-day-chart\"]")).toBeTruthy();

    expect(calls.some((call) => call.path === "/api/sectors/tdx:880472" && call.method === "GET")).toBe(true);
    expect(calls.some((call) => call.path === "/api/sectors/tdx:880472/members")).toBe(true);
    expect(calls.some((call) => call.path === "/api/sectors/tdx:880472/flows")).toBe(true);
    expect(calls.some((call) => call.path === "/api/sectors/tdx:880472/news")).toBe(true);
    expect(calls.some((call) => call.url.includes("refresh=true"))).toBe(false);

    // 序列来源与资金来源分开展示。
    expect(screen.getByText("序列来源 f10")).toBeTruthy();
    expect(screen.getByText("资金来源 f10")).toBeTruthy();
    expect(screen.getByText("chart_metric: index_value")).toBeTruthy();
    // 新闻电报链接使用历史关键词检索深链。
    const history = screen.getByRole("link", { name: "查看历史电报" });
    expect(history.getAttribute("href")).toBe(
      `#/telegraph?tab=history&keyword=${encodeURIComponent("证券")}`,
    );
    // 成员链接返回板块中心来源。
    const memberLink = screen.getByRole("link", { name: "600030" });
    expect(memberLink.getAttribute("href")).toBe("#/data?code=600030&from=sectors");
  });

  it("selects a sector row and writes an encoded hash", async () => {
    window.location.hash = "#/sectors";
    installFetch();
    renderSectors();
    await screen.findByText("证券");
    fireEvent.click(screen.getByText("880472"));
    await waitFor(() => {
      expect(window.location.hash).toContain("sector=tdx%3A880472");
    });
    expect(await screen.findByText("证券 · 板块详情")).toBeTruthy();
  });

  it("syncs selection on external hashchange", async () => {
    window.location.hash = "#/sectors";
    installFetch();
    renderSectors();
    await screen.findByText("证券");
    window.location.hash = "#/sectors?sector=tdx%3A880472";
    window.dispatchEvent(new HashChangeEvent("hashchange"));
    expect(await screen.findByText("证券 · 板块详情")).toBeTruthy();
  });

  it("toggles watchlist through POST and DELETE", async () => {
    window.location.hash = "#/sectors";
    const { calls } = installFetch();
    renderSectors();
    await screen.findByText("证券");

    fireEvent.click(screen.getByRole("button", { name: "加入观察 银行" }));
    await waitFor(() => {
      expect(
        calls.some(
          (call) =>
            call.path === "/api/sectors/watchlist" &&
            call.method === "POST" &&
            (call.body as { sector_id?: string }).sector_id === "em:BK0475",
        ),
      ).toBe(true);
    });
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "取消观察 证券" }).hasAttribute("disabled")).toBe(false),
    );
    fireEvent.click(screen.getByRole("button", { name: "取消观察 证券" }));
    await waitFor(() => {
      expect(
        calls.some(
          (call) =>
            call.path === "/api/sectors/watchlist/tdx:880472" && call.method === "DELETE",
        ),
      ).toBe(true);
    });
  });

  it("adds and deletes aliases using JSON body with slash and Unicode kept out of the path", async () => {
    window.location.hash = "#/sectors?sector=tdx%3A880472";
    const { calls } = installFetch();
    renderSectors();
    await screen.findByText("证券 · 板块详情");

    const aliasInput = screen.getByLabelText("新别名");
    fireEvent.change(aliasInput, { target: { value: "券商/龙头" } });
    fireEvent.change(screen.getByLabelText("别名备注"), { target: { value: "常用" } });
    fireEvent.click(screen.getByRole("button", { name: "添加别名" }));

    await waitFor(() => {
      const call = calls.find(
        (entry) => entry.path === "/api/sectors/tdx:880472/aliases" && entry.method === "POST",
      );
      expect(call).toBeTruthy();
      expect(call?.body).toEqual({ alias: "券商/龙头", note: "常用" });
    });
    const postCall = calls.find(
      (entry) => entry.path === "/api/sectors/tdx:880472/aliases" && entry.method === "POST",
    );
    expect(postCall?.url).not.toContain("券商");
    expect(postCall?.url).not.toContain(encodeURIComponent("券商/龙头"));

    fireEvent.click(screen.getByRole("button", { name: "删除别名 券商" }));
    await waitFor(() => {
      const call = calls.find(
        (entry) => entry.path === "/api/sectors/tdx:880472/aliases" && entry.method === "DELETE",
      );
      expect(call?.body).toEqual({ alias: "券商" });
    });
    const deleteCall = calls.find(
      (entry) => entry.path === "/api/sectors/tdx:880472/aliases" && entry.method === "DELETE",
    );
    expect(deleteCall?.url).not.toContain("券商");
    expect(deleteCall?.url).not.toContain(encodeURIComponent("券商"));

    // 前端先校验空别名，不发请求。
    const postsBefore = calls.filter((entry) => entry.method === "POST").length;
    fireEvent.click(screen.getByRole("button", { name: "添加别名" }));
    expect(await screen.findByText("别名不能为空")).toBeTruthy();
    expect(calls.filter((entry) => entry.method === "POST").length).toBe(postsBefore);
  });

  it("refreshes only the selected sector once and disables the button while pending", async () => {
    window.location.hash = "#/sectors?sector=tdx%3A880472";
    let resolveRefresh: (response: Response) => void = () => {};
    const deferred = {
      promise: new Promise<Response>((resolve) => {
        resolveRefresh = resolve;
      }),
    };
    const { calls } = installFetch({ deferredRefresh: deferred });
    renderSectors();
    await screen.findByText("证券 · 板块详情");

    const button = screen.getByRole("button", { name: "刷新选中板块" });
    fireEvent.click(button);
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "刷新中…" }).hasAttribute("disabled")).toBe(true);
    });
    fireEvent.click(screen.getByRole("button", { name: "刷新中…" }));
    const refreshCalls = () =>
      calls.filter(
        (call) => call.path === "/api/sectors/tdx:880472/refresh" && call.method === "POST",
      );
    expect(refreshCalls().length).toBe(1);
    expect(refreshCalls()[0].body).toEqual({
      kind: "snapshot",
      sector_id: "tdx:880472",
      source: "f10",
    });

    resolveRefresh(
      jsonResponse({
        ok: true,
        kind: "snapshot",
        sector_id: "tdx:880472",
        source: "f10",
        upserted: { catalog: 0, members: 0, snapshots: 7, flows: 0 },
        degraded: false,
        warnings: [],
        diagnostics: {},
      }),
    );
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "刷新选中板块" }).hasAttribute("disabled")).toBe(false),
    );
    expect(refreshCalls().length).toBe(1);
  });

  it("shows refresh cooldown error without retrying", async () => {
    window.location.hash = "#/sectors?sector=tdx%3A880472";
    const { calls } = installFetch({ refreshError: true });
    renderSectors();
    await screen.findByText("证券 · 板块详情");
    fireEvent.click(screen.getByRole("button", { name: "刷新选中板块" }));
    expect((await screen.findAllByText(/upstream cooldown active/)).length).toBeGreaterThan(0);
    await waitFor(() => {
      expect(
        calls.filter(
          (call) => call.path === "/api/sectors/tdx:880472/refresh" && call.method === "POST",
        ).length,
      ).toBe(1);
    });
  });

  it("exposes export links with sector_id, scope, source and date range", async () => {
    window.location.hash = "#/sectors?sector=tdx%3A880472";
    installFetch();
    renderSectors();
    await screen.findByText("证券 · 板块详情");

    const snapshot = screen.getByRole("link", { name: "导出快照 CSV" });
    const snapshotUrl = new URL(snapshot.getAttribute("href") ?? "", "http://localhost");
    expect(snapshotUrl.pathname).toBe("/api/export/sector-snapshots");
    expect(snapshotUrl.searchParams.get("sector_id")).toBe("tdx:880472");
    expect(snapshotUrl.searchParams.get("source")).toBe("f10");
    expect(snapshotUrl.searchParams.get("from")).toBe("2026-12-15");
    expect(snapshotUrl.searchParams.get("to")).toBe("2026-12-23");

    const flows = screen.getByRole("link", { name: "导出资金流 CSV" });
    const flowsUrl = new URL(flows.getAttribute("href") ?? "", "http://localhost");
    expect(flowsUrl.pathname).toBe("/api/export/sector-flows");
    expect(flowsUrl.searchParams.get("sector_id")).toBe("tdx:880472");
    expect(flowsUrl.searchParams.get("scope")).toBe("sector");
    expect(flowsUrl.searchParams.get("source")).toBe("f10");
    expect(flowsUrl.searchParams.get("from")).toBe("2026-12-15");
    expect(flowsUrl.searchParams.get("to")).toBe("2026-12-23");

    expect(screen.getByRole("link", { name: "导出目录 CSV" }).getAttribute("href")).toContain(
      "sector_id=tdx%3A880472",
    );
    expect(screen.getByRole("link", { name: "导出成员 CSV" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "导出别名 CSV" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "导出观察列表 CSV" })).toBeTruthy();
  });

  it("updates overview query for 1d/5d/7d, sort, filters and debounced search", async () => {
    window.location.hash = "#/sectors";
    const { calls } = installFetch();
    renderSectors();
    await screen.findByText("证券");

    const lastOverview = () => {
      const overviewCalls = calls.filter(
        (call) => call.path === "/api/sectors/overview" && call.method === "GET",
      );
      return overviewCalls[overviewCalls.length - 1]?.search;
    };

    fireEvent.click(screen.getByRole("button", { name: "5 日" }));
    await waitFor(() => expect(lastOverview()?.get("days")).toBe("5"));
    fireEvent.click(screen.getByRole("button", { name: "1 日" }));
    await waitFor(() => expect(lastOverview()?.get("days")).toBe("1"));
    fireEvent.click(screen.getByRole("button", { name: "7 日" }));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "7 日" }).getAttribute("aria-pressed")).toBe("true"),
    );
    expect(
      calls.some(
        (call) => call.path === "/api/sectors/overview" && call.search.get("days") === "7",
      ),
    ).toBe(true);

    fireEvent.change(screen.getByLabelText("排序方式"), { target: { value: "main_net" } });
    await waitFor(() => expect(lastOverview()?.get("sort")).toBe("main_net"));

    fireEvent.change(screen.getByLabelText("板块类别"), { target: { value: "industry" } });
    await waitFor(() => expect(lastOverview()?.get("category")).toBe("industry"));

    fireEvent.click(screen.getByRole("button", { name: "仅看观察" }));
    await waitFor(() => expect(lastOverview()?.get("watched")).toBe("true"));
    await waitFor(() => expect(window.location.hash).toContain("watched=1"));

    fireEvent.change(screen.getByLabelText("搜索板块"), { target: { value: "券商" } });
    await waitFor(() => expect(lastOverview()?.get("q")).toBe("券商"), { timeout: 1500 });
  });

  it("shows empty and degraded states without crashing", async () => {
    window.location.hash = "#/sectors";
    installFetch({
      overview: {
        as_of: "2026-12-24",
        days: 7,
        items: [],
        total: 0,
        limit: 50,
        offset: 0,
        degraded: true,
        warnings: ["本地尚无板块数据，请先运行采集任务或手动刷新"],
      },
    });
    renderSectors();
    expect(await screen.findByText("本地尚无板块数据")).toBeTruthy();
    expect(screen.getAllByText(/请先运行采集任务或手动刷新/).length).toBeGreaterThan(0);
    expect(screen.getByText("部分数据源降级：仍展示本地已有结果。")).toBeTruthy();
    expect(screen.getByText("尚未选择板块")).toBeTruthy();
  });

  it("renders detail flow member and news panels for selected sector", async () => {
    window.location.hash = "#/sectors?sector=tdx%3A880472";
    installFetch();
    renderSectors();
    await screen.findByText("证券 · 板块详情");
    const flowPanel = screen.getByText("板块资金流").closest("section");
    expect(flowPanel).toBeTruthy();
    if (flowPanel) {
      expect(await within(flowPanel).findByText("-983,676,674")).toBeTruthy();
      expect(within(flowPanel).getByText("原始分档字段（语义/单位未确认）")).toBeTruthy();
    }
    expect(await screen.findByText("板块成员")).toBeTruthy();
    expect(await screen.findByText("相关新闻 / 电报")).toBeTruthy();
  });
});
