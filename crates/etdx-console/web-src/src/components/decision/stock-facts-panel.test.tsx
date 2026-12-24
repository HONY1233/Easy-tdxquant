import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { StockFactsPanel } from "./stock-facts-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const stockContext = {
  code: "000034",
  as_of_date: "2026-04-02",
  context_version: "stock-context-v1",
  availability: {
    decision_date: "2026-04-02",
    rule: "本地已落库个股事实仅在业务日期与抓取日期均不晚于 as_of_date 时才可用；缺失与仅原始行显式标记，不补值、不触网",
  },
  sections: [
    {
      section: "profile",
      status: "present" as const,
      total_rows: 1,
      note: null,
      items: [
        {
          citation: "stock:000034:profile:latest",
          code: "000034",
          section: "profile",
          key: "latest",
          date: "2026-04-01",
          text: "公司概况 名称=测试公司 行业=软件",
          source: "f10.company_profile",
          fetched_at: "2026-04-02T01:00:00.000Z",
          run_id: 7,
        },
      ],
    },
    {
      section: "diagnoses",
      status: "raw_only" as const,
      total_rows: 0,
      note: "仅有未映射原始行，未生成 typed 事实，不猜测字段",
      items: [],
    },
    {
      section: "northbound",
      status: "missing" as const,
      total_rows: 0,
      note: "本地无已落库 typed 事实，不补值",
      items: [],
    },
  ],
  citations: ["stock:000034:profile:latest"],
  missing_sections: ["northbound"],
  raw_only_sections: ["diagnoses"],
  raw_rows_count: 3,
  raw_sections: [{ entry: "CWServ.tdxf10_gg_cwzd", section: "0", rows: 3 }],
  diagnostics: {
    rule_version: "stock-diag-rules-2026-12-24.1",
    param_version: "stock-diag-params-2026-12-24.1",
    diagnostic_only: true,
    rules: [
      {
        rule_id: "S-D-01",
        name: "治理与担保观察",
        status: "observed" as const,
        diagnostic_only: true,
        affects_rules: false,
        affects_gates: false,
        affects_orders: false,
        affects_paper: false,
        summary: "仅展示本地已落库事实并保留 provenance；不参与 P0 动作许可。",
        observations: ["公司概况 名称=测试公司 行业=软件"],
        citations: ["stock:000034:profile:latest"],
        missing_inputs: ["governance", "guarantees"],
      },
      {
        rule_id: "S-D-04",
        name: "北向持股观察",
        status: "unknown" as const,
        missing_inputs: ["northbound"],
      },
    ],
    missing_inputs: ["governance", "guarantees", "northbound"],
  },
  policy: {
    read_only: true,
    local_only: true,
    external_model: false,
    diagnostic_only: true,
    affects_rules: false,
    affects_gates: false,
    affects_orders: false,
    affects_paper: false,
    orders: false,
  },
  disclaimer:
    "本地个股事实上下文仅用于只读展示与引用，不构成投资建议、不提供交易指令；不修改规则、参数、门控、订单、纸面或回放状态；缺失与仅原始行不做猜测或补值。",
};

function makeClient() {
  return new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("StockFactsPanel", () => {
  it("loads local stock facts only after explicit submit and shows provenance, missing and raw-only", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        calls.push(url);
        if (url === "/api/decision/stocks/000034?date=2026-04-02") {
          return jsonResponse(stockContext);
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    render(
      <QueryClientProvider client={makeClient()}>
        <StockFactsPanel date="2026-04-02" />
      </QueryClientProvider>,
    );

    expect(screen.getByText("个股只读事实")).toBeTruthy();
    expect(screen.getByText("未选择个股")).toBeTruthy();
    expect(calls).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("个股代码"), { target: { value: "abc" } });
    fireEvent.click(screen.getByRole("button", { name: "查看个股事实" }));
    expect(screen.getByRole("alert").textContent).toContain("6 位股票代码");
    expect(calls).toHaveLength(0);

    fireEvent.change(screen.getByLabelText("个股代码"), { target: { value: "000034" } });
    fireEvent.click(screen.getByRole("button", { name: "查看个股事实" }));

    await waitFor(() => expect(calls).toEqual(["/api/decision/stocks/000034?date=2026-04-02"]));
    expect(await screen.findByText("公司概况 名称=测试公司 行业=软件")).toBeTruthy();
    expect(screen.getAllByText("公司概况").length).toBeGreaterThan(0);
    expect(screen.getByText(/source=f10\.company_profile/)).toBeTruthy();
    expect(screen.getByText(/fetched_at=2026-04-02T01:00:00\.000Z/)).toBeTruthy();
    expect(screen.getByText(/run_id=7/)).toBeTruthy();
    expect(screen.getAllByText("仅原始行").length).toBeGreaterThan(0);
    expect(screen.getByText(/不猜测字段、标签或单位/)).toBeTruthy();
    expect(screen.getAllByText("缺失").length).toBeGreaterThan(0);
    expect(screen.getByText(/缺失分区（不补值）/)).toBeTruthy();
    expect(screen.getAllByText(/仅有未映射原始行/).length).toBeGreaterThan(0);
    expect(screen.getByText(/CWServ\.tdxf10_gg_cwzd/)).toBeTruthy();
    expect(screen.getByText(/S-D-01/)).toBeTruthy();
    expect(screen.getByText(/缺失输入：governance、guarantees/)).toBeTruthy();
    expect(screen.getByText(/不影响规则、硬门、订单、纸面或回放/)).toBeTruthy();
    expect(screen.getByText(/stock-context-v1/)).toBeTruthy();
    expect(screen.getByText(/read_only=true/)).toBeTruthy();

    // No automatic polling: after the result settles no additional request is made.
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(calls).toHaveLength(1);
  });

  it("refetches with the new decision date when the selector changes", async () => {
    const calls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        calls.push(url);
        if (url === "/api/decision/stocks/000034?date=2026-04-02") {
          return jsonResponse(stockContext);
        }
        if (url === "/api/decision/stocks/000034?date=2026-04-01") {
          return jsonResponse({
            ...stockContext,
            as_of_date: "2026-04-01",
            sections: [
              {
                section: "profile",
                status: "missing",
                total_rows: 0,
                note: "本地无已落库 typed 事实，不补值",
                items: [],
              },
            ],
            citations: [],
            missing_sections: ["profile"],
            raw_only_sections: [],
            raw_rows_count: 0,
            raw_sections: [],
          });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    const client = makeClient();
    const { rerender } = render(
      <QueryClientProvider client={client}>
        <StockFactsPanel date="2026-04-02" initialCode="000034" />
      </QueryClientProvider>,
    );
    expect(await screen.findByText("公司概况 名称=测试公司 行业=软件")).toBeTruthy();

    rerender(
      <QueryClientProvider client={client}>
        <StockFactsPanel date="2026-04-01" initialCode="000034" />
      </QueryClientProvider>,
    );

    await waitFor(() =>
      expect(calls).toContain("/api/decision/stocks/000034?date=2026-04-01"),
    );
    expect(await screen.findByText(/缺失：本地无已落库 typed 事实/)).toBeTruthy();
    expect(screen.queryByText("公司概况 名称=测试公司 行业=软件")).toBeNull();
  });

  it("surfaces a backend error without inventing facts", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse(
          {
            error: {
              code: "bad_request",
              message: "date 必须为合法的 YYYY-MM-DD",
              hint: "请检查决策日",
            },
          },
          400,
        ),
      ),
    );

    render(
      <QueryClientProvider client={makeClient()}>
        <StockFactsPanel date="2026-13-99" initialCode="000034" />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("date 必须为合法的 YYYY-MM-DD")).toBeTruthy();
    expect(screen.getByText("请检查决策日")).toBeTruthy();
    expect(screen.queryByText(/已有事实/)).toBeNull();
  });
});
