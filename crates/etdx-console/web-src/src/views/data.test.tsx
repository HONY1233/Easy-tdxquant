// 我的数据页：日期范围必须同时作用于单类导出与整包 ZIP，空日期不带参数。
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { DataView } from "./data";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

function renderData() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <DataView />
    </QueryClientProvider>,
  );
}

const summary = {
  code: "sh600519",
  name: "贵州茅台",
  datasets: [
    {
      key: "klines",
      label: "日K线",
      rows: 4,
      from: "2026-11-30",
      to: "2026-12-03",
    },
  ],
};

const emptyFinancials = {
  code: "sh600519",
  periods: [],
  metrics: [],
  limit: 200,
  offset: 0,
};

const emptyValuation = {
  code: "sh600519",
  items: [],
  limit: 100,
  offset: 0,
};

const emptyStatements = {
  code: "sh600519",
  report_type: null,
  items: [],
  limit: 2000,
  offset: 0,
};

const emptyOwnership = {
  code: "sh600519",
  items: [],
  limit: 20,
  offset: 0,
};

const emptyBusiness = {
  code: "000001",
  report_date: null,
  items: [],
  limit: 500,
  offset: 0,
};

const emptyCapitalStructure = {
  code: "000001",
  items: [],
  limit: 200,
  offset: 0,
};

function overviewFixture(code: string, name: string, extra?: Partial<Record<string, unknown>>) {
  return {
    code,
    name,
    profile: {
      code,
      name,
      market: "sh",
      industry_code: null,
      industry_name: null,
      province_code: null,
      ipo_date: "2001-08-27",
      total_shares: null,
      float_shares: null,
      shareholders: null,
      stock_type: "A股",
      themes: [],
      themes_json: null,
      source: "f10.stock_info",
      fetched_at: "2026-12-23T00:00:00.000Z",
      run_id: null,
    },
    financials: {
      latest_period: null,
      latest_metrics: [],
      period_count: 0,
      metric_count: 0,
    },
    valuation: { latest: null, count: 0 },
    statements: { count: 0, latest_report_date: null, report_types: [] },
    share_capital: { latest: null, count: 0 },
    shareholder_counts: { latest: null, count: 0 },
    dividends: { latest: null, count: 0 },
    business_composition: { count: 0, latest_report_date: null },
    capital_changes: { latest: null, count: 0 },
    buybacks: { latest: null, count: 0 },
    restricted_listings: { latest: null, count: 0 },
    restricted_details: { latest: null, count: 0 },
    data_status: {
      code,
      status: "partial",
      profile_status: "present",
      financials_status: "missing",
      valuation_status: "missing",
      statements_status: "missing",
      capital_structure_status: "missing",
      shareholder_counts_status: "missing",
      dividends_status: "missing",
      business_composition_status: "missing",
      capital_changes_status: "missing",
      buybacks_status: "missing",
      restricted_listings_status: "missing",
      restricted_details_status: "missing",
      profile_present: true,
      financials_present: false,
      valuation_present: false,
      statements_present: false,
      capital_structure_present: false,
      shareholder_counts_present: false,
      dividends_present: false,
      business_composition_present: false,
      capital_changes_present: false,
      buybacks_present: false,
      restricted_listings_present: false,
      restricted_details_present: false,
      stock_profile: true,
      stock_financial_periods: 0,
      stock_financial_metrics: 0,
      stock_valuation_snapshots: 0,
      stock_financial_statement_rows: 0,
      stock_share_capital_rows: 0,
      stock_shareholder_count_rows: 0,
      stock_dividend_rows: 0,
      stock_business_composition_rows: 0,
      stock_capital_change_rows: 0,
      stock_buyback_rows: 0,
      stock_restricted_listing_rows: 0,
      stock_restricted_detail_rows: 0,
      statement_report_types: [],
      missing_statement_report_types: ["zcfzb", "lyb", "xjllb"],
      latest_period: null,
      latest_valuation_date: null,
      latest_statement_date: null,
      latest_capital_as_of: null,
      latest_shareholder_report_date: null,
      latest_dividend_report_date: null,
      latest_business_report_date: null,
      latest_capital_change_date: null,
      latest_buyback_announcement_date: null,
      latest_restricted_unlock_date: null,
      latest_restricted_detail_unlock_date: null,
      missing_fields: {
        profile: ["industry_code"],
        financials: [],
        valuation: [],
      },
      fetched_at: "2026-12-23T00:00:00.000Z",
      age_seconds: 60,
      stale: false,
      stale_after_days: 7,
      normalizer_version: "stock-normalizer-v1",
      policy: { read_only: true, no_network_on_read: true },
    },
    ...extra,
  };
}

afterEach(() => {
  cleanup();
  window.location.hash = "";
  vi.unstubAllGlobals();
});

describe("DataView export date range", () => {
  it("adds from/to to every export link, and omits them when cleared", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/api/stocks/search")) {
          return jsonResponse({
            items: [{ code: "sh600519", name: "贵州茅台" }],
            source: "index",
          });
        }
        if (url.endsWith("/api/stocks/sh600519")) return jsonResponse(summary);
        if (url.includes("/api/stocks/sh600519/overview")) {
          return jsonResponse(overviewFixture("sh600519", "贵州茅台"));
        }
        if (url.includes("/api/stocks/sh600519/financials")) {
          return jsonResponse(emptyFinancials);
        }
        if (url.includes("/api/stocks/sh600519/valuation")) {
          return jsonResponse(emptyValuation);
        }
        if (url.includes("/api/stocks/sh600519/statements")) {
          return jsonResponse(emptyStatements);
        }
        if (
          url.includes("/api/stocks/sh600519/share-capital") ||
          url.includes("/api/stocks/sh600519/shareholder-counts") ||
          url.includes("/api/stocks/sh600519/dividends")
        ) {
          return jsonResponse(emptyOwnership);
        }
        if (url.includes("/business-composition")) {
          return jsonResponse(emptyBusiness);
        }
        if (
          url.includes("/capital-changes") ||
          url.includes("/buybacks") ||
          url.includes("/restricted-listings") ||
          url.includes("/restricted-details")
        ) {
          return jsonResponse(emptyCapitalStructure);
        }
        if (url.includes("/api/coverage")) return jsonResponse({ items: [] });
        if (url.includes("/api/tasks")) return jsonResponse({ items: [], tasks: [] });
        if (url.includes("/api/data/news")) {
          return jsonResponse({
            items: [
              {
                id: 1,
                title: "贵州茅台相关电报",
                published_at: "2026-12-22 10:00:00",
                source: "cls",
                category: "news.company",
                url: "https://www.cls.cn/detail/1",
                summary: "相关摘要",
              },
            ],
            total: 1,
            limit: 5,
            offset: 0,
          });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderData();
    const input = screen.getByPlaceholderText("输入代码或名称，例如 sh600519、600519、贵州茅台");
    fireEvent.change(input, { target: { value: "600519" } });
    fireEvent.click(await screen.findByRole("button", { name: /贵州茅台/ }));
    expect(await screen.findByText("日K线")).toBeTruthy();
    expect(await screen.findByText("贵州茅台相关电报")).toBeTruthy();

    const from = screen.getByLabelText("导出开始日期") as HTMLInputElement;
    const to = screen.getByLabelText("导出结束日期") as HTMLInputElement;
    fireEvent.change(from, { target: { value: "2026-12-01" } });
    fireEvent.change(to, { target: { value: "2026-12-02" } });

    const all = screen.getByRole("link", { name: "导出全部" });
    const one = screen.getByRole("link", { name: "导出" });
    for (const link of [all, one]) {
      const href = link.getAttribute("href") ?? "";
      expect(href).toContain("from=2026-12-01");
      expect(href).toContain("to=2026-12-02");
      expect(href).toContain("code=sh600519");
    }
    expect(all.getAttribute("href")).toContain("format=zip");

    fireEvent.change(from, { target: { value: "2026-12-03" } });
    expect(screen.getByText("开始日期不能晚于结束日期。")).toBeTruthy();
    for (const link of [all, one]) {
      expect(link.getAttribute("aria-disabled")).toBe("true");
      expect(link.hasAttribute("href")).toBe(false);
    }

    fireEvent.change(from, { target: { value: "" } });
    fireEvent.change(to, { target: { value: "" } });
    for (const link of [all, one]) {
      const href = link.getAttribute("href") ?? "";
      expect(href).not.toContain("from=");
      expect(href).not.toContain("to=");
    }
  });

  it("opens the stock detail directly from a telegraph deep link", async () => {
    window.location.hash = "#/data?code=000001";
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.includes("/api/stocks/search")) {
          return jsonResponse({ items: [{ code: "000001", name: "平安银行" }], source: "index" });
        }
        if (url.endsWith("/api/stocks/000001")) {
          return jsonResponse({
            code: "000001",
            name: "平安银行",
            datasets: [
              { key: "klines", label: "日K线", rows: 12, from: "2026-12-01", to: "2026-12-22" },
            ],
          });
        }
        if (url.includes("/api/stocks/000001/overview")) {
          return jsonResponse(overviewFixture("000001", "平安银行"));
        }
        if (url.includes("/api/stocks/000001/financials")) {
          return jsonResponse({ ...emptyFinancials, code: "000001" });
        }
        if (url.includes("/api/stocks/000001/valuation")) {
          return jsonResponse({ ...emptyValuation, code: "000001" });
        }
        if (url.includes("/api/stocks/000001/statements")) {
          return jsonResponse({ ...emptyStatements, code: "000001" });
        }
        if (
          url.includes("/api/stocks/000001/share-capital") ||
          url.includes("/api/stocks/000001/shareholder-counts") ||
          url.includes("/api/stocks/000001/dividends")
        ) {
          return jsonResponse({ ...emptyOwnership, code: "000001" });
        }
        if (url.includes("/business-composition")) {
          return jsonResponse(emptyBusiness);
        }
        if (
          url.includes("/capital-changes") ||
          url.includes("/buybacks") ||
          url.includes("/restricted-listings") ||
          url.includes("/restricted-details")
        ) {
          return jsonResponse(emptyCapitalStructure);
        }
        if (url.includes("/api/coverage")) return jsonResponse({ items: [] });
        if (url.includes("/api/tasks")) return jsonResponse({ items: [], tasks: [] });
        if (url.includes("/api/data/news")) {
          return jsonResponse({ items: [], total: 0, limit: 5, offset: 0 });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderData();
    expect(await screen.findByText("平安银行")).toBeTruthy();
    expect(await screen.findByText("日K线")).toBeTruthy();
    const link = screen.getByRole("link", { name: "导出全部" });
    expect(link.getAttribute("href")).toContain("code=000001");
  });

  it("shows core profile, latest financials, valuation, missing status and rebuild action", async () => {
    window.location.hash = "#/data?code=000001";
    const calls: Array<{ url: string; method: string }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        calls.push({ url, method });
        if (url.includes("/api/stocks/search")) {
          return jsonResponse({ items: [{ code: "000001", name: "平安银行" }], source: "index" });
        }
        if (url.endsWith("/api/stocks/000001")) {
          return jsonResponse({
            code: "000001",
            name: "平安银行",
            datasets: [
              { key: "financials", label: "财务快照", rows: 2, from: "2026-06-30", to: "2026-09-30" },
            ],
          });
        }
        if (url.includes("/api/stocks/000001/overview")) {
          const base = overviewFixture("000001", "平安银行");
          return jsonResponse({
            ...base,
            profile: {
              ...base.profile,
              industry_code: 1,
              industry_name: "银行",
              province_code: 18,
              total_shares: 19_405_918_750,
              float_shares: 19_405_685_000,
              shareholders: 406_492,
              themes: [{ topic_id: "1", topic_name: "跨境支付" }],
            },
            financials: {
              latest_period: {
                code: "000001",
                report_date: "2026-09-30",
                period_type: "snapshot",
                announced_at: null,
                available_at: null,
                source: "corporate.finance_batch",
                fetched_at: "2026-12-23T01:00:00.000Z",
                run_id: 2,
              },
              latest_metrics: [],
              period_count: 1,
              metric_count: 2,
            },
            valuation: { latest: null, count: 1 },
            statements: {
              count: 2,
              latest_report_date: "2026-09-30",
              report_types: [
                { report_type: "zcfzb", rows: 1, latest_report_date: "2026-09-30" },
                { report_type: "lyb", rows: 1, latest_report_date: "2026-09-30" },
              ],
            },
            share_capital: { latest: null, count: 1 },
            shareholder_counts: { latest: null, count: 1 },
            dividends: { latest: null, count: 1 },
            business_composition: { count: 2, latest_report_date: "2025-12-31" },
            capital_changes: { latest: null, count: 1 },
            buybacks: { latest: null, count: 1 },
            restricted_listings: { latest: null, count: 1 },
            restricted_details: { latest: null, count: 1 },
            data_status: {
              ...base.data_status,
              status: "partial",
              financials_status: "present",
              valuation_status: "present",
              statements_status: "present",
              capital_structure_status: "present",
              shareholder_counts_status: "present",
              dividends_status: "present",
              business_composition_status: "present",
              capital_changes_status: "present",
              buybacks_status: "present",
              restricted_listings_status: "present",
              restricted_details_status: "present",
              financials_present: true,
              valuation_present: true,
              statements_present: true,
              capital_structure_present: true,
              shareholder_counts_present: true,
              dividends_present: true,
              business_composition_present: true,
              capital_changes_present: true,
              buybacks_present: true,
              restricted_listings_present: true,
              restricted_details_present: true,
              stock_financial_periods: 1,
              stock_financial_metrics: 2,
              stock_valuation_snapshots: 1,
              stock_financial_statement_rows: 2,
              stock_share_capital_rows: 1,
              stock_shareholder_count_rows: 1,
              stock_dividend_rows: 1,
              stock_business_composition_rows: 2,
              stock_capital_change_rows: 1,
              stock_buyback_rows: 1,
              stock_restricted_listing_rows: 1,
              stock_restricted_detail_rows: 1,
              statement_report_types: ["zcfzb", "lyb"],
              missing_statement_report_types: ["xjllb"],
              latest_statement_date: "2026-09-30",
              latest_capital_as_of: "2026-06-30",
              latest_shareholder_report_date: "2026-06-30",
              latest_dividend_report_date: "2025-12-31",
              latest_business_report_date: "2025-12-31",
              latest_capital_change_date: "2026-03-31",
              latest_buyback_announcement_date: "2025-10-10",
              latest_restricted_unlock_date: "2023-06-12",
              latest_restricted_detail_unlock_date: "2026-06-30",
              latest_period: {
                code: "000001",
                report_date: "2026-09-30",
                period_type: "snapshot",
                announced_at: null,
                available_at: null,
                source: "corporate.finance_batch",
                fetched_at: "2026-12-23T01:00:00.000Z",
                run_id: 2,
              },
              missing_fields: {
                profile: [],
                financials: ["net_assets", "operating_profit"],
                valuation: ["peg"],
              },
              stale: true,
            },
          });
        }
        if (url.includes("/api/stocks/000001/financials")) {
          return jsonResponse({
            code: "000001",
            periods: [
              {
                code: "000001",
                report_date: "2026-09-30",
                period_type: "snapshot",
                announced_at: null,
                available_at: null,
                source: "corporate.finance_batch",
                fetched_at: "2026-12-23T01:00:00.000Z",
                run_id: 2,
              },
            ],
            metrics: [
              {
                code: "000001",
                report_date: "2026-09-30",
                period_type: "snapshot",
                metric_key: "eps",
                value_num: 1.25,
                value_text: null,
                unit: "元/股",
                source: "corporate.finance_batch",
                source_field: "eps",
                normalizer_version: "stock-normalizer-v1",
                fetched_at: "2026-12-23T01:00:00.000Z",
                run_id: 2,
              },
              {
                code: "000001",
                report_date: "2026-09-30",
                period_type: "snapshot",
                metric_key: "revenue",
                value_num: 120_000_000_000,
                value_text: null,
                unit: "元",
                source: "corporate.finance_batch",
                source_field: "revenue",
                normalizer_version: "stock-normalizer-v1",
                fetched_at: "2026-12-23T01:00:00.000Z",
                run_id: 2,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/valuation")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                as_of_date: "2026-12-22",
                pe_ttm: 12.34,
                pe_percentile: 35.5,
                pb_mrq: 1.2,
                pb_percentile: 20.1,
                pcf_ttm: null,
                ps_ttm: 3.4,
                peg: null,
                float_market_cap: 300_000_000_000,
                total_market_cap: 360_000_000_000,
                source: "f10.valuation",
                fetched_at: "2026-12-23T01:10:00.000Z",
                run_id: 3,
              },
            ],
            limit: 100,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/statements")) {
          return jsonResponse({
            code: "000001",
            report_type: null,
            items: [
              {
                code: "000001",
                report_date: "2026-09-30",
                report_type: "zcfzb",
                industry_template: 0,
                field_key: "T039",
                field_label: "资产总计",
                field_note: null,
                value_num: 56_061_255_922.07,
                value_text: null,
                unit: null,
                source: "f10.finance_report",
                normalizer_version: "stock-normalizer-v1",
                fetched_at: "2026-12-23T01:20:00.000Z",
                run_id: 4,
              },
              {
                code: "000001",
                report_date: "2026-09-30",
                report_type: "lyb",
                industry_template: 0,
                field_key: "T008",
                field_label: "营业收入",
                field_note: null,
                value_num: 120_000_000_000,
                value_text: null,
                unit: null,
                source: "f10.finance_report",
                normalizer_version: "stock-normalizer-v1",
                fetched_at: "2026-12-23T01:20:00.000Z",
                run_id: 4,
              },
            ],
            limit: 2000,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/share-capital")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                as_of_date: "2026-06-30",
                total_shares: 80_088_000,
                circulating_shares: 80_088_000,
                restricted_shares: null,
                a_shares: 80_088_000,
                unrestricted_circulating: 80_088_000,
                circulating_total: 80_088_000,
                source: "f10.capital_structure:structure",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 20,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/shareholder-counts")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                report_date: "2026-06-30",
                shareholder_count: 5465,
                avg_shares: 14654.7118,
                shareholders_change_pct: -9.1136,
                avg_shares_change_pct: 10.0274,
                avg_market_value_wan: 18.2,
                shareholders_change: -548,
                source: "f10.shareholders:count",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 20,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/business-composition")) {
          return jsonResponse({
            code: "000001",
            report_date: null,
            items: [
              {
                code: "000001",
                report_date: "2025-12-31",
                category: "按行业",
                sequence: "1",
                item_name: "IT分销及增值服务",
                revenue: 135_519_017_296.02,
                revenue_share_pct: 94.273414,
                cost: 131_902_017_296.02,
                cost_share_pct: 94.4,
                gross_profit: 3_617_000_000,
                profit_share_pct: 97.33,
                gross_margin_pct: 2.67,
                source: "f10.business_composition:zygc",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
              {
                code: "000001",
                report_date: "2025-12-31",
                category: "按产品",
                sequence: "2",
                item_name: "云服务",
                revenue: 8_000_000_000,
                revenue_share_pct: 5.726586,
                cost: 7_000_000_000,
                cost_share_pct: 5.6,
                gross_profit: 1_000_000_000,
                profit_share_pct: 2.67,
                gross_margin_pct: 12.5,
                source: "f10.business_composition:zygc",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 500,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/capital-changes")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                change_date: "2026-03-31",
                total_shares_after: 500_000_000,
                total_shares_before: 480_000_000,
                change_shares: 20_000_000,
                change_pct: 4.1667,
                reason_code: "1",
                source: "f10.capital_structure:changes",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/buybacks")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                latest_announcement_date: "2025-10-10",
                first_announcement_date: "2024-10-09",
                progress: "回购完成",
                repurchased_shares: 1_332_623,
                repurchased_share_pct: 1.6639,
                avg_price: 37.52,
                planned_amount_cap: 50_000_000,
                start_date: "2024-10-07",
                end_date: "2025-10-06",
                purpose: "员工持股计划",
                latest_close_price: 42.73,
                source: "f10.capital_structure:buyback",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/restricted-listings")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                unlock_date: "2023-06-12",
                announcement_date: "2023-06-05",
                start_date: "2020-06-12",
                unlock_shares: 5680,
                unlock_shares_wan: 28.77,
                unlock_market_value_wan: 1695.668,
                query_date: "2026-10-13",
                status: "实施",
                share_source: "首发、公开增发网下配售股份",
                price: 39.1,
                source: "f10.capital_structure:restricted",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/restricted-details")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                unlock_date: "2026-06-30",
                shareholder_name: "股东A",
                unlock_quantity: 123456,
                announcement_date: "2026-01-01",
                reason: "首发限售",
                query_date: "2026-06-30",
                source: "f10.capital_structure:restricted_detail",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 500,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/dividends")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                report_date: "2025-12-31",
                board_date: "2026-03-31",
                plan_text: "10转4派0.73元(含税)",
                eps: 0.7711,
                roe_weighted: 5.05,
                record_date: "2026-05-18",
                ex_dividend_date: "2026-05-19",
                progress: "实施分配",
                progress_code: "036003",
                payout_ratio: 10.14,
                distribution_target: "全体股东",
                source: "f10.dividends:fh",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 20,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/projection/rebuild")) {
          return jsonResponse({
            code: "000001",
            rebuilt: {
              profiles: 1,
              periods: 1,
              metrics: 2,
              statements: 2,
              valuations: 1,
              capital_snapshots: 1,
              shareholder_counts: 1,
              dividends: 1,
              business_compositions: 2,
              capital_changes: 1,
              buybacks: 1,
              restricted_listings: 1,
              restricted_details: 1,
              normalizer_version: "stock-normalizer-v1",
            },
          });
        }
        if (url.includes("/business-composition")) {
          return jsonResponse(emptyBusiness);
        }
        if (
          url.includes("/capital-changes") ||
          url.includes("/buybacks") ||
          url.includes("/restricted-listings") ||
          url.includes("/restricted-details")
        ) {
          return jsonResponse(emptyCapitalStructure);
        }
        if (url.includes("/api/coverage")) return jsonResponse({ items: [] });
        if (url.includes("/api/tasks")) return jsonResponse({ items: [], tasks: [] });
        if (url.includes("/api/data/news")) {
          return jsonResponse({ items: [], total: 0, limit: 5, offset: 0 });
        }
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderData();
    expect(await screen.findByText("核心画像与数据完整度")).toBeTruthy();
    expect(await screen.findByText("银行")).toBeTruthy();
    expect((await screen.findAllByText("跨境支付")).length).toBeGreaterThan(0);
    expect(await screen.findByText("1.25元/股")).toBeTruthy();
    expect(await screen.findByText("1200.00 亿元")).toBeTruthy();
    expect(await screen.findByText("12.34")).toBeTruthy();
    expect(await screen.findByText("抓取已超过 7 天")).toBeTruthy();
    expect(screen.getByText(/最新财务缺失指标：净资产、营业利润/)).toBeTruthy();
    expect(screen.getByText(/最新估值缺失字段：peg/)).toBeTruthy();
    expect(screen.getByText(/缺少报表：现金流量表/)).toBeTruthy();
    expect(await screen.findByText("56,061,255,922.07")).toBeTruthy();
    expect(await screen.findByText("5,465 户")).toBeTruthy();
    expect(await screen.findByText("10转4派0.73元(含税)")).toBeTruthy();
    expect((await screen.findAllByText("8008.80 万股")).length).toBeGreaterThan(0);
    expect(await screen.findByText("主营业务构成")).toBeTruthy();
    expect(await screen.findByText("IT分销及增值服务")).toBeTruthy();
    expect(await screen.findByText("云服务")).toBeTruthy();
    expect(await screen.findByText("1355.19 亿")).toBeTruthy();
    expect(await screen.findByText("2.67%")).toBeTruthy();
    expect(await screen.findByText("股本变动与回购")).toBeTruthy();
    expect(await screen.findByText("4.80 亿股")).toBeTruthy();
    expect(await screen.findByText("2000.00 万股")).toBeTruthy();
    expect(await screen.findByText("4.17%")).toBeTruthy();
    expect(await screen.findByText("回购完成")).toBeTruthy();
    expect(await screen.findByText("37.52 元")).toBeTruthy();
    expect(await screen.findByText("133.26 万股")).toBeTruthy();
    expect(await screen.findByText("限售解禁")).toBeTruthy();
    expect(await screen.findByText("5,680股")).toBeTruthy();
    expect(await screen.findByText("1695.67 万元")).toBeTruthy();
    expect(await screen.findByText("股东A")).toBeTruthy();
    expect(await screen.findByText("123456.00")).toBeTruthy();
    expect(await screen.findByText("首发限售")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /利润表/ }));
    expect(await screen.findByText("120,000,000,000")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /现金流量表/ }));
    expect(await screen.findByText(/还没有现金流量表投影/)).toBeTruthy();

    for (const linkName of [
      "导出画像",
      "导出财务指标",
      "导出估值",
      "导出财务报表",
      "导出股本",
      "导出股东户数",
      "导出分红",
      "导出主营构成",
      "导出股本变动",
      "导出回购",
      "导出限售流通",
      "导出解禁明细",
    ]) {
      const link = screen.getByRole("link", { name: linkName });
      expect(link.getAttribute("href")).toContain("code=000001");
    }

    fireEvent.click(screen.getByRole("button", { name: "重建本地投影" }));
    await waitFor(() => {
      expect(calls.some((call) => call.method === "POST" && call.url.includes("/projection/rebuild"))).toBe(true);
    });
  });

});
