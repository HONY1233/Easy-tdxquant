import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SectorFlowPanel } from "./sector-flow-panel";
import type { SectorFlowRow } from "@/api/sectors";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const ROW: SectorFlowRow = {
  trade_date: "2026-12-23",
  source: "f10",
  stock_code: "",
  main_net: -983676674,
  main_net_ratio: 12.5,
  super_large_net: -100,
  large_net: null,
  medium_net: null,
  small_net: null,
  main_buy_net: null,
  amount_unit: "unknown",
  ratio_unit: "unknown",
  extra: { N006: -2253107477, N010: -4693576860.5 },
  fetched_at: "2026-12-24T00:10:00.000Z",
};

function flowBody(overrides: Partial<{ items: SectorFlowRow[]; degraded: boolean; warnings: string[]; scope: string }> = {}) {
  return {
    sector_id: "tdx:880472",
    scope: overrides.scope ?? "sector",
    from: "2026-12-17",
    to: "2026-12-23",
    flow_source: "f10",
    items: overrides.items ?? [ROW],
    unit_note: "金额单位未确认，按原始值展示，不换算为元",
    degraded: overrides.degraded ?? false,
    warnings: overrides.warnings ?? [],
  };
}

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <SectorFlowPanel sectorId="tdx:880472" days={7} />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe("SectorFlowPanel", () => {
  it("shows unknown-unit note, raw values without conversion, extra fields and degraded warning", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse(flowBody({ degraded: true, warnings: ["refresh_failed: timeout"] })),
      ),
    );
    renderPanel();

    expect(await screen.findByText("-983,676,674")).toBeTruthy();
    expect(screen.getByText("金额单位未确认，按原始值展示，不换算为元")).toBeTruthy();
    expect(screen.getByText("12.50")).toBeTruthy();
    expect(screen.getAllByText("单位未确认").length).toBeGreaterThan(0);
    expect(screen.getByText(/原始分档字段（语义\/单位未确认）/)).toBeTruthy();
    expect(screen.getByText("N006")).toBeTruthy();
    expect(screen.getByText("N010")).toBeTruthy();
    expect(screen.getByText(/数据源降级/)).toBeTruthy();
    expect(screen.getByText("refresh_failed: timeout")).toBeTruthy();
    expect(document.body.textContent).not.toContain("亿");
  });

  it("only shows percent sign when ratio unit is percentage_points", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse(
          flowBody({
            items: [{ ...ROW, main_net_ratio: 3.2, ratio_unit: "percentage_points" }],
          }),
        ),
      ),
    );
    renderPanel();
    expect(await screen.findByText("+3.20%")).toBeTruthy();
    expect(screen.queryByText("单位未确认")).toBeNull();
  });

  it("switches to member scope and requests member flows", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("scope=member")) {
        return jsonResponse(
          flowBody({
            scope: "member",
            items: [{ ...ROW, stock_code: "600030", main_net: 42 }],
          }),
        );
      }
      return jsonResponse(flowBody());
    });
    vi.stubGlobal("fetch", fetchMock);
    renderPanel();
    await screen.findByText("-983,676,674");
    fireEvent.click(screen.getByRole("tab", { name: "成员明细" }));
    expect(await screen.findByText("600030")).toBeTruthy();
    expect(fetchMock.mock.calls.some(([url]) => String(url).includes("scope=member"))).toBe(true);
  });

  it("renders empty state for sector and member scopes", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        if (String(input).includes("scope=member")) {
          return jsonResponse(flowBody({ scope: "member", items: [], warnings: ["本地尚无板块资金流数据"] }));
        }
        return jsonResponse(flowBody({ items: [], warnings: ["本地尚无板块资金流数据"] }));
      }),
    );
    renderPanel();
    expect(await screen.findByText(/需先运行 sector\.flow/)).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "成员明细" }));
    expect(await screen.findByText(/需先运行 sector\.member_flow/)).toBeTruthy();
  });

  it("renders error state without crashing", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse({ error: { code: "sector_store_error", message: "boom" } }, 500),
      ),
    );
    renderPanel();
    expect(await screen.findByText("boom")).toBeTruthy();
  });
});
