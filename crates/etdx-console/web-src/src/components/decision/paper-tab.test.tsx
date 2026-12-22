import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { PaperTab } from "./paper-tab";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

interface MockPosition {
  id: number;
  trade_date: string;
  code: string;
  name: string;
  theme: string;
  weight_pct: number;
  note: string;
  created_at: string;
  updated_at: string;
}

const decisionContext = {
  trade_date: "2026-04-02",
  data_status: "complete",
  phase: {
    code: "REPAIR",
    label: "修复",
    status: "computed",
    band: "B1",
    band_label: "试错",
    cap_pct: 3,
  },
  direction: { code: "PROFIT", label: "赚钱" },
  position: { code: "LOW", label: "低位" },
  quadrant: { code: "LOW_PROFIT", label: "低位赚钱" },
  veto: { tier: "none", label: "无 veto", reason: "方向=赚钱" },
  action: {
    allowed: ["持有", "卖出"],
    forbidden: ["新增", "加仓", "补仓", "接力"],
    flow: "hold",
    flow_label: "可持有",
    status: "partial",
    cap_pct: 3,
  },
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
  decision_digest: `sha256:${"b".repeat(64)}`,
};

function payload(positions: MockPosition[]) {
  const total = positions.reduce((sum, item) => sum + item.weight_pct, 0);
  const over = total > 30;
  return {
    trade_date: "2026-04-02",
    positions,
    summary: {
      position_count: positions.length,
      total_weight_pct: total,
      rule_cap_tenth: 3,
      rule_cap_pct: 30,
      status: positions.length === 0 ? "empty" : over ? "over_cap" : "within_cap",
      over_by_pct: over ? total - 30 : 0,
      checks: over
        ? [
            {
              code: "over_cap",
              severity: "critical",
              message: `纸面总权重 ${total}% 超过当日动作允许总仓上限 30%（3 成）。`,
            },
          ]
        : [],
    },
    decision_context: decisionContext,
    policy: {
      paper_only: true,
      affects_rules: false,
      external_model: false,
      orders: false,
      boundary: "本地纸面组合：手工维护假设权重，只对照确定性规则动作总仓上限。",
    },
    disclaimer: "本地纸面组合仅用于人工记录与规则口径核对，不构成交易建议或交易指令。",
  };
}

function renderTab(onDateChange = vi.fn()) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return {
    onDateChange,
    ...render(
      <QueryClientProvider client={client}>
        <PaperTab date="2026-04-02" onDateChange={onDateChange} />
      </QueryClientProvider>,
    ),
  };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("PaperTab", () => {
  it("loads decision context, adds a position and refreshes summary", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    let positions: MockPosition[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.startsWith("/api/decision/paper?") && method === "GET") {
          return jsonResponse(payload(positions));
        }
        if (url === "/api/decision/paper/positions" && method === "POST") {
          const request = body as {
            trade_date: string;
            code: string;
            name: string;
            theme: string;
            weight_pct: number;
            note: string;
          };
          const created: MockPosition = {
            id: 7,
            trade_date: request.trade_date,
            code: "sh600519",
            name: request.name,
            theme: request.theme,
            weight_pct: request.weight_pct,
            note: request.note,
            created_at: "2026-04-02T08:00:00.000Z",
            updated_at: "2026-04-02T08:00:00.000Z",
          };
          positions = [created];
          return jsonResponse({ position: created }, 201);
        }
        return jsonResponse({}, 404);
      }),
    );

    renderTab();
    expect(await screen.findByText(/本地纸面组合：手工维护假设权重/)).toBeTruthy();
    expect(screen.getByText(/允许动作：/)).toBeTruthy();
    expect(screen.getByText(/可持有/)).toBeTruthy();
    expect(screen.getAllByText(/总仓上限/).length).toBeGreaterThan(0);
    expect(screen.getByText("空组合")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("证券代码"), { target: { value: "600519" } });
    fireEvent.change(screen.getByLabelText("名称（可选）"), { target: { value: "贵州茅台" } });
    fireEvent.change(screen.getByLabelText("题材（可选）"), { target: { value: "白酒" } });
    fireEvent.change(screen.getByLabelText("权重（%）"), { target: { value: "20" } });
    fireEvent.change(screen.getByLabelText("备注（可选，≤500 字）"), {
      target: { value: "纸面观察" },
    });
    fireEvent.click(screen.getByRole("button", { name: "添加纸面仓位" }));

    await waitFor(() =>
      expect(calls.some((call) => call.method === "POST")).toBe(true),
    );
    const createCall = calls.find((call) => call.method === "POST");
    expect(createCall?.url).toBe("/api/decision/paper/positions");
    expect(createCall?.body).toEqual({
      trade_date: "2026-04-02",
      code: "600519",
      name: "贵州茅台",
      theme: "白酒",
      weight_pct: 20,
      note: "纸面观察",
    });

    expect(await screen.findByText("贵州茅台")).toBeTruthy();
    expect(screen.getByText("sh600519")).toBeTruthy();
    expect(screen.getByText("未超规则 cap")).toBeTruthy();
    expect(screen.getAllByText("20%").length).toBeGreaterThanOrEqual(2);
  });

  it("edits and deletes a position with inline confirmation", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    let positions: MockPosition[] = [
      {
        id: 7,
        trade_date: "2026-04-02",
        code: "sh600519",
        name: "贵州茅台",
        theme: "白酒",
        weight_pct: 35,
        note: "超限示例",
        created_at: "2026-04-02T08:00:00.000Z",
        updated_at: "2026-04-02T08:00:00.000Z",
      },
    ];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url.startsWith("/api/decision/paper?") && method === "GET") {
          return jsonResponse(payload(positions));
        }
        if (url === "/api/decision/paper/positions/7" && method === "PUT") {
          const request = body as {
            code: string;
            name: string;
            theme: string;
            weight_pct: number;
            note: string;
          };
          positions = [
            {
              ...positions[0],
              code: "sh600519",
              name: request.name,
              theme: request.theme,
              weight_pct: request.weight_pct,
              note: request.note,
            },
          ];
          return jsonResponse({ position: positions[0] });
        }
        if (url === "/api/decision/paper/positions/7" && method === "DELETE") {
          positions = [];
          return jsonResponse({ id: 7, deleted: true });
        }
        return jsonResponse({}, 404);
      }),
    );

    renderTab();
    expect(await screen.findByText("超过规则 cap")).toBeTruthy();
    expect(screen.getByText(/35% 超过当日动作允许总仓上限 30%/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "编辑" }));
    expect((screen.getByLabelText("权重（%）") as HTMLInputElement).value).toBe("35");
    fireEvent.change(screen.getByLabelText("权重（%）"), { target: { value: "30" } });
    fireEvent.click(screen.getByRole("button", { name: "保存修改" }));

    await waitFor(() => expect(calls.some((call) => call.method === "PUT")).toBe(true));
    const updateCall = calls.find((call) => call.method === "PUT");
    expect(updateCall?.url).toBe("/api/decision/paper/positions/7");
    expect(updateCall?.body).toMatchObject({
      code: "sh600519",
      weight_pct: 30,
    });
    expect(await screen.findByText("未超规则 cap")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "删除" }));
    fireEvent.click(screen.getByRole("button", { name: "确认删除" }));
    await waitFor(() => expect(calls.some((call) => call.method === "DELETE")).toBe(true));
    expect(await screen.findByText("该交易日还没有纸面仓位")).toBeTruthy();
    expect(screen.getByText("空组合")).toBeTruthy();
  });
});
