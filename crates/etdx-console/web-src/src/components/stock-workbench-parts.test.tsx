import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { StockDiagnosticsPanel, StockWorkbenchNav } from "./stock-workbench-parts";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("StockDiagnosticsPanel", () => {
  it("renders read-only observations, missing inputs and diagnostic boundaries", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse({
          code: "sh600519",
          as_of_date: "2026-04-02",
          context_version: "stock-context-1",
          rule_version: "stock-diag-rules-2026-12-24.1",
          param_version: "stock-diag-params-2026-12-24.1",
          diagnostic_only: true,
          rules: [
            {
              rule_id: "S-D-01",
              name: "估值分位观察",
              status: "observed",
              summary: "PE 处于本地历史中位",
              observations: ["PE(TTM) 22.0"],
              missing_inputs: [],
            },
            {
              rule_id: "S-D-04",
              name: "北向持股观察",
              status: "unknown",
              summary: "缺少北向输入",
              missing_inputs: ["northbound"],
            },
          ],
          missing_inputs: ["northbound"],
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
        }),
      ),
    );

    const client = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    render(
      <QueryClientProvider client={client}>
        <StockDiagnosticsPanel code="sh600519" />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("估值分位观察")).toBeTruthy();
    expect(screen.getByText("S-D-01")).toBeTruthy();
    expect(screen.getByText(/PE\(TTM\) 22\.0/)).toBeTruthy();
    expect(screen.getByText("北向持股观察")).toBeTruthy();
    expect(screen.getByText(/缺失输入：northbound/)).toBeTruthy();
    expect(screen.getByText("不参与规则 / 硬门 / 纸面 / 下单")).toBeTruthy();
  });
});

describe("StockWorkbenchNav", () => {
  it("exposes all six workbench sections without navigating hash routes", () => {
    render(<StockWorkbenchNav />);
    const nav = screen.getByRole("navigation", { name: "工作台分区" });
    for (const label of [
      "行情与分时",
      "F10 与财务",
      "题材与板块",
      "快讯与公告",
      "只读事实诊断",
      "数据完整度",
    ]) {
      expect(screen.getByRole("button", { name: label })).toBeTruthy();
    }
    expect(nav).toBeTruthy();
    expect(() => fireEvent.click(screen.getByRole("button", { name: "行情与分时" }))).not.toThrow();
  });
});
