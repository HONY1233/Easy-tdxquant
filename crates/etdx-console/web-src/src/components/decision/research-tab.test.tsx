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
    expect(screen.getByText(/未接外部模型/)).toBeTruthy();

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

    fireEvent.change(screen.getByLabelText("交易日（研判对象）"), {
      target: { value: "2026-04-03" },
    });
    await waitFor(() =>
      expect(
        calls.some((call) => call.url === "/api/decision/research?trade_date=2026-04-03&limit=20"),
      ).toBe(true),
    );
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
});
