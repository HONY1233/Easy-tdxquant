import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { BriefsPanel } from "./briefs-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const brief = {
  id: 7,
  kind: "post_close" as const,
  brief_date: "2026-04-02",
  decision_trade_date: "2026-04-02",
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
  title: "2026-04-02 盘后复盘简报（本地确定性）",
  body: "【规则结论】2026-04-02 处于修复阶段。\n【固定说明】仅复述规则输出。",
  disclaimer:
    "本简报由本地确定性规则生成，仅复述规则输出与证据缺口，不调用外部模型、不预测行情、不构成投资建议、不提供交易指令。",
  source: "local_deterministic",
  provider: "local_deterministic",
  citations: [],
  created_at: "2026-04-02T08:00:00.000Z",
};

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <BriefsPanel date="2026-04-02" />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("BriefsPanel", () => {
  it("generates local briefs, toggles schedule and renders the body", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    let created = false;
    let items: { key: string; value: unknown; type: string; restart_required: boolean }[] = [
      { key: "decision.brief.post_close_enabled", value: false, type: "bool", restart_required: false },
      { key: "decision.brief.post_close_hour", value: 16, type: "int", restart_required: false },
      { key: "decision.brief.pre_open_enabled", value: false, type: "bool", restart_required: false },
      { key: "decision.brief.pre_open_hour", value: 8, type: "int", restart_required: false },
    ];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url === "/api/settings" && method === "GET") {
          return jsonResponse({ items, restart_pending: false });
        }
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: false, ready: false, provider: "openai_compatible" });
        }
        if (url === "/api/settings" && method === "PUT") {
          const patch = (body as { items: Record<string, unknown> }).items;
          items = items.map((item) =>
            item.key in patch ? { ...item, value: patch[item.key] } : item,
          );
          return jsonResponse({ applied: Object.keys(patch), restart_required: [] });
        }
        if (method === "POST" && url === "/api/decision/briefs") {
          created = true;
          const requestedKind = (body as { kind: string }).kind;
          return jsonResponse(
            {
              brief:
                requestedKind === "pre_open"
                  ? {
                      ...brief,
                      id: 8,
                      kind: "pre_open",
                      brief_date: "2026-04-03",
                      title: "2026-04-03 盘前简报（基准交易日 2026-04-02，本地确定性）",
                    }
                  : brief,
              reused: false,
            },
            201,
          );
        }
        if (url === "/api/decision/briefs?limit=20") {
          return jsonResponse({
            items: created ? [brief] : [],
            total: created ? 1 : 0,
            limit: 20,
            kind: null,
            source: "local_deterministic",
            external_model: false,
          });
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );

    renderPanel();
    expect(await screen.findByText("尚无本地简报")).toBeTruthy();
    const postToggle = screen.getByLabelText("启用自动盘后复盘");
    await waitFor(() => expect(postToggle.hasAttribute("disabled")).toBe(false));

    fireEvent.click(screen.getByRole("button", { name: "生成盘后复盘" }));
    expect(
      (await screen.findAllByText("2026-04-02 盘后复盘简报（本地确定性）")).length,
    ).toBeGreaterThan(0);
    const post = calls.find((call) => call.method === "POST");
    expect(post?.body).toEqual({ kind: "post_close", date: "2026-04-02" });
    expect(screen.getAllByText(/【规则结论】/).length).toBeGreaterThan(0);
    expect(screen.getByText("本地确定性")).toBeTruthy();
    expect(screen.getAllByText(/不提供交易指令/).length).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole("button", { name: "生成盘前简报" }));
    await waitFor(() =>
      expect(
        calls.filter((call) => call.method === "POST").some((call) => {
          const body = call.body as { kind: string; date?: string };
          return body.kind === "pre_open" && body.date === "2026-04-02";
        }),
      ).toBe(true),
    );

    fireEvent.click(postToggle);
    await waitFor(() => {
      const put = calls.find((call) => call.method === "PUT" && call.url === "/api/settings");
      expect(put?.body).toEqual({ items: { "decision.brief.post_close_enabled": true } });
    });
    await waitFor(() => expect(postToggle.getAttribute("aria-checked")).toBe("true"));
  });

  it("surfaces a no-data error without showing a fake brief", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url === "/api/settings") {
          return jsonResponse({ items: [], restart_pending: false });
        }
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: false, ready: false, provider: "openai_compatible" });
        }
        if (init?.method === "POST") {
          return jsonResponse(
            {
              error: {
                code: "decision_no_data",
                message: "尚无市场日事实（market_daily_fact）",
                hint: "请先采集或导入市场日事实",
              },
            },
            404,
          );
        }
        if (url === "/api/decision/briefs?limit=20") {
          return jsonResponse({
            items: [],
            total: 0,
            limit: 20,
            kind: null,
            source: "local_deterministic",
            external_model: false,
          });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );
    renderPanel();
    await screen.findByText("尚无本地简报");
    fireEvent.click(screen.getByRole("button", { name: "生成盘后复盘" }));
    expect(await screen.findByText("生成简报失败")).toBeTruthy();
    expect(screen.getByText("尚无市场日事实（market_daily_fact）")).toBeTruthy();
    expect(screen.getByText("请先采集或导入市场日事实")).toBeTruthy();
    expect(screen.queryByText("本地确定性")).toBeNull();
  });
});
