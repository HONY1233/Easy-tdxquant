import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ResearchTab } from "./research-tab";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

function sseResponse(blocks: string[]) {
  const encoder = new TextEncoder();
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const block of blocks) controller.enqueue(encoder.encode(block));
      controller.close();
    },
  });
  return new Response(stream, {
    status: 200,
    headers: { "Content-Type": "text/event-stream" },
  });
}

const run = {
  id: 5,
  trade_date: "2026-04-02",
  decision_digest: `sha256:${"a".repeat(64)}`,
  facts_digest: `sha256:${"b".repeat(64)}`,
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
  provider: "local_explainer",
  status: "succeeded",
  idempotency_key: null,
  error: null,
  created_at: "2026-04-02T07:10:00.000Z",
  finished_at: "2026-04-02T07:10:00.000Z",
};

const detail = {
  run,
  report: {
    id: 1,
    run_id: 5,
    trade_date: "2026-04-02",
    decision_digest: run.decision_digest,
    title: "2026-04-02 规则解释稿（本地离线）",
    summary: "2026-04-02：修复阶段，方向赚钱、位置低位、象限低位赚钱；可持有，允许 持有、卖出。",
    body: "2026-04-02：修复阶段\n\n【规则解释与证据】\n1. 规则判定：修复阶段。\n\n【边界】\n本稿不提供下单指令。",
    disclaimer: "本稿仅解释确定性规则输出与证据缺口，不修改规则、参数、门控或事实，不构成投资建议，不提供下单指令。",
    created_at: "2026-04-02T07:10:00.000Z",
  },
  claims: [
    {
      id: 1,
      run_id: 5,
      report_id: 1,
      seq: 1,
      claim_type: "observation",
      text: "规则判定：2026-04-02 处于修复阶段（B1 试错，总仓上限 3 成（30%）），方向赚钱，位置低位，象限低位赚钱。",
      citations: ["rule:R-M-05", "field:limit_up_count"],
      verdict: "supported",
      created_at: "2026-04-02T07:10:00.000Z",
    },
    {
      id: 2,
      run_id: 5,
      report_id: 1,
      seq: 2,
      claim_type: "checklist",
      text: "人工核对项：退潮期、连板断层、题材一日游未编码为判定式，本次不生成通过/告警结论。",
      citations: ["manual:red_lines", "rule:R-M-04"],
      verdict: "supported",
      created_at: "2026-04-02T07:10:00.000Z",
    },
  ],
  claim_counts: { total: 2, supported: 2, unsupported: 0, unchecked: 0 },
  steps: [
    {
      id: 1,
      run_id: 5,
      seq: 1,
      kind: "load_decision",
      status: "succeeded",
      summary: "读取交易日决策、规则版本与事实/决策摘要",
      created_at: "2026-04-02T07:10:00.000Z",
    },
  ],
  tool_calls: [
    {
      id: 1,
      run_id: 5,
      seq: 1,
      tool: "decision.read",
      args: { trade_date: "2026-04-02", source: "deterministic_decision_api" },
      result_digest: run.decision_digest,
      status: "succeeded",
      error: null,
      created_at: "2026-04-02T07:10:00.000Z",
    },
  ],
  reused: false,
  policy: {
    provider: "local_explainer",
    external_model: false,
    boundary: "append-only 研判层；只读事实/规则结果，不改规则、参数、门控或事实，不下单",
  },
};

const listItem = {
  run,
  report: {
    id: 1,
    title: detail.report.title,
    summary: detail.report.summary,
    disclaimer: detail.report.disclaimer,
    created_at: detail.report.created_at,
  },
  claim_counts: detail.claim_counts,
};

const compareResponse = {
  trade_date: "2026-04-02",
  mode: "explain" as const,
  local: {
    provider: "local_explainer",
    title: "2026-04-02 规则解释稿（本地离线）",
    summary: "本地摘要",
    body: "本地正文",
    claims: [],
    citations: ["rule:R-M-05"],
    claim_counts: { total: 1, supported: 1, rejected: 0 },
  },
  external: {
    provider: "openai_compatible",
    title: "2026-04-02 规则解释稿（外部模型）",
    summary: "外部摘要",
    body: "外部正文",
    claims: [],
    citations: ["rule:R-M-05", "news:1"],
    claim_counts: { total: 2, supported: 1, rejected: 1 },
  },
  context: { news_items: 1, market_items: 0, chars: 120 },
  diff: {
    shared_citations: ["rule:R-M-05"],
    local_only_citations: [],
    external_only_citations: ["news:1"],
    local_supported: 1,
    external_supported: 1,
    external_rejected: 1,
  },
  policy: {
    read_only: true,
    external_model: true,
    persisted: false,
    boundary: "对比结果仅在本次请求内返回，不落库。",
  },
  disclaimer: "对比仅用于核对解释差异。",
};

function Harness() {
  const [date, setDate] = useState("2026-04-02");
  return <ResearchTab date={date} onDateChange={setDate} />;
}

function renderTab() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <Harness />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("ResearchTab", () => {
  it("generates a local offline research draft, shows claims and can change date", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    let created = false;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (method === "POST" && url === "/api/decision/research") {
          created = true;
          return jsonResponse(detail, 201);
        }
        if (method === "POST" && url === "/api/decision/research/compare") {
          return jsonResponse(compareResponse);
        }
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: false, ready: false, provider: "openai_compatible" });
        }
        if (url === "/api/settings") {
          return jsonResponse({
            items: [
              { key: "decision.brief.post_close_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.post_close_hour", value: 16, type: "int", restart_required: false },
              { key: "decision.brief.pre_open_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.pre_open_hour", value: 8, type: "int", restart_required: false },
            ],
            restart_pending: false,
          });
        }
        if (url.startsWith("/api/decision/briefs?")) {
          return jsonResponse({
            items: [],
            total: 0,
            limit: 20,
            kind: null,
            source: "local_deterministic",
            external_model: false,
          });
        }
        if (url.startsWith("/api/decision/research/5")) return jsonResponse(detail);
        if (url.startsWith("/api/decision/research?")) {
          return jsonResponse({
            items: created ? [listItem] : [],
            total: created ? 1 : 0,
            trade_date: url.includes("2026-04-03") ? "2026-04-03" : "2026-04-02",
            limit: 20,
            provider: "local_explainer",
            external_model: false,
          });
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );

    renderTab();
    expect(await screen.findByText("尚无研判稿")).toBeTruthy();
    expect(screen.getByText(/默认本地离线/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "生成研判稿" }));
    expect(await screen.findByText("2026-04-02 规则解释稿（本地离线）")).toBeTruthy();
    const post = calls.find((call) => call.method === "POST");
    expect(post?.body).toEqual({
      trade_date: "2026-04-02",
      provider: "local_explainer",
    });
    expect(screen.getAllByText("引用校验通过").length).toBe(2);
    expect(screen.getByText("规则 R-M-05")).toBeTruthy();
    expect(screen.getByText("人工红线（未编码）")).toBeTruthy();
    expect(screen.getByText("decision.read")).toBeTruthy();
    expect(screen.getByText("load_decision")).toBeTruthy();
    expect(screen.getByText(/未调用外部模型/)).toBeTruthy();
    expect(screen.getByText(/#5 · local_explainer/)).toBeTruthy();

    fireEvent.click(screen.getByLabelText("使用外部模型"));
    fireEvent.click(screen.getByRole("button", { name: "生成研判稿" }));
    await waitFor(() =>
      expect(calls.filter((call) => call.method === "POST")).toHaveLength(2),
    );
    expect(calls.filter((call) => call.method === "POST")[1]?.body).toEqual({
      trade_date: "2026-04-02",
      provider: "openai_compatible",
    });

    fireEvent.change(screen.getByLabelText("交易日（研判对象）"), {
      target: { value: "2026-04-03" },
    });
    await waitFor(() =>
      expect(
        calls.some((call) => call.url === "/api/decision/research?trade_date=2026-04-03&limit=20"),
      ).toBe(true),
    );

    fireEvent.click(screen.getByRole("button", { name: "对比本地/外部" }));
    expect(await screen.findByText("本地 / 外部模型对比")).toBeTruthy();
    expect(screen.getByText("临时对比")).toBeTruthy();
    expect(screen.getByText("2026-04-02 规则解释稿（外部模型）")).toBeTruthy();
    const compareCall = calls.find(
      (call) => call.method === "POST" && call.url === "/api/decision/research/compare",
    );
    expect(compareCall?.body).toEqual({ trade_date: "2026-04-03" });
  });

  it("streams an unvalidated preview and replaces it with the validated draft", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    const meta = {
      trade_date: "2026-04-02",
      mode: "explain",
      provider: "openai_compatible",
      model: "mock-model",
      prompt_version: "2026-12-23.1",
      policy: {
        read_only: true,
        external_model: true,
        persisted: false,
        unvalidated_preview: true,
        boundary: "流式预览",
      },
    };
    const done = {
      trade_date: "2026-04-02",
      mode: "explain",
      draft: compareResponse.external,
      context: compareResponse.context,
      policy: {
        read_only: true,
        external_model: true,
        persisted: false,
        unvalidated_preview: false,
        boundary: "不落库",
      },
      disclaimer: "不构成投资建议",
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (method === "POST" && url === "/api/decision/research/stream") {
          return sseResponse([
            `event: meta\ndata: ${JSON.stringify(meta)}\n\n`,
            `event: role\ndata: ${JSON.stringify({ phase: "started", role: "fundamentals", task: "research.team.fundamentals" })}\n\n`,
            `event: role\ndata: ${JSON.stringify({ phase: "finished", role: "fundamentals", task: "research.team.fundamentals", supported: 1, rejected: 0 })}\n\n`,
            `event: delta\ndata: ${JSON.stringify({ text: "{\"title\":\"流式" })}\n\n`,
            `event: delta\ndata: ${JSON.stringify({ text: "外部稿\"}" })}\n\n`,
            `event: done\ndata: ${JSON.stringify(done)}\n\n`,
          ]);
        }
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: true, ready: true, provider: "openai_compatible" });
        }
        if (url === "/api/settings") {
          return jsonResponse({
            items: [
              { key: "decision.brief.post_close_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.post_close_hour", value: 16, type: "int", restart_required: false },
              { key: "decision.brief.pre_open_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.pre_open_hour", value: 8, type: "int", restart_required: false },
            ],
            restart_pending: false,
          });
        }
        if (url.startsWith("/api/decision/briefs?")) {
          return jsonResponse({
            items: [],
            total: 0,
            limit: 20,
            kind: null,
            source: "local_deterministic",
            external_model: false,
          });
        }
        if (url.startsWith("/api/decision/research?")) {
          return jsonResponse({
            items: [],
            total: 0,
            trade_date: "2026-04-02",
            limit: 20,
            provider: "local_explainer",
            external_model: false,
          });
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );

    renderTab();
    await screen.findByText("尚无研判稿");
    expect(screen.getByRole("button", { name: "流式预览" }).hasAttribute("disabled")).toBe(true);
    fireEvent.click(screen.getByLabelText("使用外部模型"));
    fireEvent.click(screen.getByRole("button", { name: "流式预览" }));
    expect(await screen.findByText("最终已校验草稿")).toBeTruthy();
    expect(screen.getByText("已校验预览")).toBeTruthy();
    expect(screen.getByText("2026-04-02 规则解释稿（外部模型）")).toBeTruthy();
    expect(screen.getByText("外部摘要")).toBeTruthy();
    expect(screen.getByText("外部正文")).toBeTruthy();
    expect(screen.getByText("市场基本面分析员")).toBeTruthy();
    expect(screen.getByText("通过 1")).toBeTruthy();
    const streamCall = calls.find((call) => call.url === "/api/decision/research/stream");
    expect(streamCall?.body).toEqual({
      provider: "openai_compatible",
      trade_date: "2026-04-02",
    });
    expect(screen.queryByLabelText("未校验流式草稿")).toBeNull();
  });

  it("selects the external multi-role mode and sends team mode", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (method === "POST" && url === "/api/decision/research") {
          return jsonResponse(detail, 201);
        }
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: true, ready: true, provider: "openai_compatible" });
        }
        if (url === "/api/settings") {
          return jsonResponse({
            items: [
              { key: "decision.brief.post_close_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.post_close_hour", value: 16, type: "int", restart_required: false },
              { key: "decision.brief.pre_open_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.pre_open_hour", value: 8, type: "int", restart_required: false },
            ],
            restart_pending: false,
          });
        }
        if (url.startsWith("/api/decision/briefs?")) {
          return jsonResponse({
            items: [],
            total: 0,
            limit: 20,
            kind: null,
            source: "local_deterministic",
            external_model: false,
          });
        }
        if (url.startsWith("/api/decision/research/5")) return jsonResponse(detail);
        if (url.startsWith("/api/decision/research?")) {
          return jsonResponse({
            items: [],
            total: 0,
            trade_date: "2026-04-02",
            limit: 20,
            provider: "local_explainer",
            external_model: false,
          });
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );

    renderTab();
    await screen.findByText("尚无研判稿");
    fireEvent.change(screen.getByLabelText("研判模式"), { target: { value: "team" } });
    expect((screen.getByLabelText("使用外部模型") as HTMLInputElement).checked).toBe(true);
    expect(screen.getByRole("button", { name: "流式预览" }).hasAttribute("disabled")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "生成研判稿" }));
    await waitFor(() =>
      expect(calls.some((call) => call.url === "/api/decision/research")).toBe(true),
    );
    const createCall = calls.find((call) => call.url === "/api/decision/research");
    expect(createCall?.body).toEqual({
      trade_date: "2026-04-02",
      provider: "openai_compatible",
      mode: "team",
    });
  });

  it("surfaces a no-data error without showing a fake report", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (init?.method === "POST") {
          return jsonResponse(
            {
              error: {
                code: "decision_no_data",
                message: "尚无市场日事实（market_daily_fact）",
                hint: "决策台只读取已落库的 T1 事实，不生成模拟数据",
              },
            },
            404,
          );
        }
        if (url === "/api/settings") {
          return jsonResponse({
            items: [
              { key: "decision.brief.post_close_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.post_close_hour", value: 16, type: "int", restart_required: false },
              { key: "decision.brief.pre_open_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.pre_open_hour", value: 8, type: "int", restart_required: false },
            ],
            restart_pending: false,
          });
        }
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: false, ready: false, provider: "openai_compatible" });
        }
        if (url.startsWith("/api/decision/briefs?")) {
          return jsonResponse({
            items: [],
            total: 0,
            limit: 20,
            kind: null,
            source: "local_deterministic",
            external_model: false,
          });
        }
        if (url.startsWith("/api/decision/research")) {
          return jsonResponse({
            items: [],
            total: 0,
            trade_date: null,
            limit: 20,
            provider: "local_explainer",
            external_model: false,
          });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );
    renderTab();
    await screen.findByText("尚无研判稿");
    fireEvent.click(screen.getByRole("button", { name: "生成研判稿" }));
    expect(await screen.findByText("尚无市场日事实（market_daily_fact）")).toBeTruthy();
    expect(screen.getByText("决策台只读取已落库的 T1 事实，不生成模拟数据")).toBeTruthy();
    expect(screen.queryByText(/规则解释稿（本地离线）/)).toBeNull();
  });

  it("links read-only local stock facts for external research, compare and stream", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    const stockContext = {
      news_items: 0,
      market_items: 0,
      sector_items: 1,
      stock_items: 1,
      stock_codes: ["000034"],
      stock_missing_sections: 2,
      stock_raw_only_sections: 1,
      chars: 180,
    };
    const compareWithStock = {
      ...compareResponse,
      external: {
        ...compareResponse.external,
        citations: ["rule:R-M-05", "stock:000034:profile:latest", "sector:tdx:880472"],
      },
      context: stockContext,
    };
    const meta = {
      trade_date: "2026-04-02",
      mode: "explain",
      provider: "openai_compatible",
      model: "mock-model",
      prompt_version: "2026-12-23.1",
      policy: {
        read_only: true,
        external_model: true,
        persisted: false,
        unvalidated_preview: true,
        boundary: "流式预览",
      },
    };
    const done = {
      trade_date: "2026-04-02",
      mode: "explain",
      draft: compareWithStock.external,
      context: stockContext,
      policy: {
        read_only: true,
        external_model: true,
        persisted: false,
        unvalidated_preview: false,
        boundary: "不落库",
      },
      disclaimer: "不构成投资建议",
    };
    let created = false;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (method === "POST" && url === "/api/decision/research") {
          created = true;
          return jsonResponse(detail, 201);
        }
        if (method === "POST" && url === "/api/decision/research/compare") {
          return jsonResponse(compareWithStock);
        }
        if (method === "POST" && url === "/api/decision/research/stream") {
          return sseResponse([
            `event: meta\ndata: ${JSON.stringify(meta)}\n\n`,
            `event: done\ndata: ${JSON.stringify(done)}\n\n`,
          ]);
        }
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: true, ready: true, provider: "openai_compatible", model: "mock" });
        }
        if (url === "/api/settings") {
          return jsonResponse({
            items: [
              { key: "decision.brief.post_close_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.post_close_hour", value: 16, type: "int", restart_required: false },
              { key: "decision.brief.pre_open_enabled", value: false, type: "bool", restart_required: false },
              { key: "decision.brief.pre_open_hour", value: 8, type: "int", restart_required: false },
            ],
            restart_pending: false,
          });
        }
        if (url.startsWith("/api/decision/briefs?")) {
          return jsonResponse({
            items: [],
            total: 0,
            limit: 20,
            kind: null,
            source: "local_deterministic",
            external_model: false,
          });
        }
        if (url.startsWith("/api/decision/research/5")) return jsonResponse(detail);
        if (url.startsWith("/api/decision/research?")) {
          return jsonResponse({
            items: created ? [listItem] : [],
            total: created ? 1 : 0,
            trade_date: "2026-04-02",
            limit: 20,
            provider: "local_explainer",
            external_model: false,
          });
        }
        throw new Error(`unexpected ${method} ${url}`);
      }),
    );

    renderTab();
    await screen.findByText("尚无研判稿");
    const stockToggle = screen.getByLabelText("研判附本地个股事实") as HTMLInputElement;
    const sectorToggle = screen.getByLabelText("研判附本地板块事实") as HTMLInputElement;
    const stockInput = screen.getByLabelText("研判个股代码（最多 3 个）") as HTMLInputElement;
    expect(stockToggle.disabled).toBe(true);
    expect(sectorToggle.disabled).toBe(true);
    expect(stockInput.disabled).toBe(true);

    fireEvent.click(screen.getByLabelText("使用外部模型"));
    expect(stockToggle.disabled).toBe(false);
    expect(sectorToggle.disabled).toBe(false);
    expect(stockInput.disabled).toBe(true);
    fireEvent.click(stockToggle);
    fireEvent.click(sectorToggle);
    expect(stockInput.disabled).toBe(false);
    fireEvent.change(stockInput, { target: { value: "000034, 600519" } });

    fireEvent.click(screen.getByRole("button", { name: "生成研判稿" }));
    await waitFor(() =>
      expect(calls.filter((call) => call.method === "POST" && call.url === "/api/decision/research")).toHaveLength(1),
    );
    expect(
      calls.find((call) => call.method === "POST" && call.url === "/api/decision/research")?.body,
    ).toEqual({
      trade_date: "2026-04-02",
      provider: "openai_compatible",
      include_sectors: true,
      include_stock: true,
      stock_codes: ["000034", "600519"],
    });

    fireEvent.click(screen.getByRole("button", { name: "对比本地/外部" }));
    expect(await screen.findByText("本地 / 外部模型对比")).toBeTruthy();
    expect(
      calls.find((call) => call.method === "POST" && call.url === "/api/decision/research/compare")?.body,
    ).toEqual({
      trade_date: "2026-04-02",
      include_sectors: true,
      include_stock: true,
      stock_codes: ["000034", "600519"],
    });
    expect(screen.getByText("个股 000034 profile")).toBeTruthy();
    expect(screen.getByText("板块 tdx:880472")).toBeTruthy();
    expect(
      screen.getByText(/新闻 0 \/ 市场 0 \/ 板块 1 \/ 个股 1 \/ 180 字符 \/ 代码 000034 \/ 缺失 2 区 \/ 仅原始行 1 区/),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "流式预览" }));
    expect(await screen.findByText("最终已校验草稿")).toBeTruthy();
    expect(
      calls.find((call) => call.method === "POST" && call.url === "/api/decision/research/stream")?.body,
    ).toEqual({
      provider: "openai_compatible",
      trade_date: "2026-04-02",
      include_sectors: true,
      include_stock: true,
      stock_codes: ["000034", "600519"],
    });
    expect(
      screen.getAllByText(/上下文：新闻 0 \/ 市场 0 \/ 板块 1 \/ 个股 1 \/ 180 字符/).length,
    ).toBeGreaterThan(0);
  });
});
