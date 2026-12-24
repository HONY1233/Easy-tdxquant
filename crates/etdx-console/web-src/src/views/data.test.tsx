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

const emptyShareholderResearch = {
  code: "000001",
  items: [],
  limit: 200,
  offset: 0,
};

const emptyF10Page = {
  code: "000001",
  items: [],
  limit: 200,
  offset: 0,
};

const F10_PAGE_PATHS = [
  "/violations",
  "/guarantees",
  "/northbound-holdings",
  "/allotment-dates",
  "/allotment-details",
  "/index-changes",
  "/shareholder-rankings",
  "/top-circulating-snapshots",
  "/bond-holders",
  "/overall-ratings",
  "/research-reports",
  "/supervision-measures",
  "/finance-reviews",
];

/** 后端新增的 F10 只读端点在空场景下统一返回空分页。 */
function emptyF10Response(url: string): Response | null {
  if (url.includes("/f10/raw")) return jsonResponse(emptyF10Page);
  if (url.includes("/news-cache")) return jsonResponse({ ...emptyF10Page, kind: null });
  if (url.includes("/digest")) {
    return jsonResponse({
      ...emptyF10Page,
      section: null,
      note: "digest rows keep their raw JSON; the method docs confirm no field mapping",
    });
  }
  if (
    url.includes("/api/stocks/") &&
    F10_PAGE_PATHS.some((path) => url.endsWith(path) || url.includes(`${path}?`))
  ) {
    return jsonResponse(emptyF10Page);
  }
  return null;
}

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
    shareholder_controllers: { latest: null, count: 0 },
    top_shareholders: { latest: null, count: 0 },
    shareholder_changes: { latest: null, count: 0 },
    shareholder_change_plans: { latest: null, count: 0 },
    institutions: { latest: null, count: 0 },
    institution_types: { latest: null, count: 0 },
    profit_forecasts: { latest: null, count: 0 },
    profit_forecast_actuals: { latest: null, count: 0 },
    finance_diagnoses: { latest: null, count: 0 },
    violations: { latest: null, count: 0 },
    guarantees: { latest: null, count: 0 },
    northbound_holdings: { latest: null, count: 0 },
    allotment_dates: { latest: null, count: 0 },
    allotment_details: { latest: null, count: 0 },
    index_changes: { latest: null, count: 0 },
    shareholder_rankings: { latest: null, count: 0 },
    top_circulating_snapshots: { latest: null, count: 0 },
    bond_holders: { latest: null, count: 0 },
    overall_ratings: { latest: null, count: 0 },
    research_reports: { latest: null, count: 0 },
    supervision_measures: { latest: null, count: 0 },
    finance_reviews: { latest: null, count: 0 },
    news_cache: { latest: null, count: 0 },
    f10_raw: { count: 0, sections: [] },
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
      shareholder_controllers_status: "missing",
      top_shareholders_status: "missing",
      shareholder_changes_status: "missing",
      shareholder_change_plans_status: "missing",
      institutions_status: "missing",
      institution_types_status: "missing",
      profit_forecasts_status: "missing",
      profit_forecast_actuals_status: "missing",
      finance_diagnoses_status: "missing",
      violations_status: "missing",
      guarantees_status: "missing",
      northbound_holdings_status: "missing",
      allotment_dates_status: "missing",
      allotment_details_status: "missing",
      index_changes_status: "missing",
      shareholder_rankings_status: "missing",
      top_circulating_snapshots_status: "missing",
      bond_holders_status: "missing",
      institution_holdings_status: "missing",
      overall_ratings_status: "missing",
      research_reports_status: "missing",
      supervision_measures_status: "missing",
      finance_reviews_status: "missing",
      news_cache_status: "missing",
      digest_status: "missing",
      digest_sections: [],
      raw_f10_status: "missing",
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
      shareholder_controllers_present: false,
      top_shareholders_present: false,
      shareholder_changes_present: false,
      shareholder_change_plans_present: false,
      institutions_present: false,
      institution_types_present: false,
      profit_forecasts_present: false,
      profit_forecast_actuals_present: false,
      finance_diagnoses_present: false,
      violations_present: false,
      guarantees_present: false,
      northbound_holdings_present: false,
      allotment_dates_present: false,
      allotment_details_present: false,
      index_changes_present: false,
      shareholder_rankings_present: false,
      top_circulating_snapshots_present: false,
      bond_holders_present: false,
      overall_ratings_present: false,
      research_reports_present: false,
      supervision_measures_present: false,
      finance_reviews_present: false,
      news_cache_present: false,
      raw_f10_present: false,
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
      stock_controller_rows: 0,
      stock_top_shareholder_rows: 0,
      stock_shareholder_change_rows: 0,
      stock_shareholder_change_plan_rows: 0,
      stock_institution_rows: 0,
      stock_institution_type_rows: 0,
      stock_profit_forecast_rows: 0,
      stock_profit_forecast_actual_rows: 0,
      stock_finance_diagnosis_rows: 0,
      stock_violation_rows: 0,
      stock_guarantee_rows: 0,
      stock_northbound_holding_rows: 0,
      stock_allotment_date_rows: 0,
      stock_allotment_detail_rows: 0,
      stock_index_change_rows: 0,
      stock_shareholder_ranking_rows: 0,
      stock_top_circulating_snapshot_rows: 0,
      stock_bond_holder_rows: 0,
      stock_overall_rating_rows: 0,
      stock_research_report_rows: 0,
      stock_supervision_measure_rows: 0,
      stock_finance_review_rows: 0,
      stock_news_cache_rows: 0,
      stock_f10_raw_row_count: 0,
      stock_f10_raw_sections: [],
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
      latest_controller_report_date: null,
      latest_top_shareholder_report_date: null,
      latest_shareholder_change_date: null,
      latest_shareholder_plan_announcement_date: null,
      latest_institution_report_date: null,
      latest_institution_type_report_date: null,
      latest_profit_forecast_base_year: null,
      latest_profit_forecast_actual_year: null,
      latest_finance_diagnosis_report_date: null,
      latest_violation_filing_date: null,
      latest_guarantee_report_date: null,
      latest_northbound_metric_date: null,
      latest_allotment_date: null,
      latest_allotment_detail_date: null,
      latest_index_change_adjust_date: null,
      latest_top_circulating_report_date: null,
      latest_overall_rating_date: null,
      latest_research_report_date: null,
      latest_supervision_publish_date: null,
      latest_finance_review_date: null,
      latest_news_cache_date: null,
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
        if (
          url.includes("/shareholder-controllers") ||
          url.includes("/top-shareholders") ||
          url.includes("/shareholder-changes") ||
          url.includes("/shareholder-change-plans") ||
          url.includes("/institutions") ||
          url.includes("/institution-types") ||
          url.includes("/profit-forecasts") ||
          url.includes("/profit-forecast-actuals") ||
          url.includes("/finance-diagnoses")
        ) {
          return jsonResponse(emptyShareholderResearch);
        }
        if (url.includes("/api/coverage")) return jsonResponse({ items: [] });
        if (url.includes("/api/sectors/stock/")) {
          return jsonResponse({ code: "000001", items: [], source: "empty", degraded: false, warnings: [] });
        }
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
        if (url.includes("/api/decision/stocks/")) {
          return jsonResponse({
            code: "000001",
            as_of_date: "2026-04-02",
            context_version: "test",
            rule_version: "stock-diag-rules-test",
            param_version: "stock-diag-params-test",
            diagnostic_only: true,
            availability: { decision_date: "2026-04-02", rule: "test" },
            rules: [],
            missing_inputs: [],
            raw_only_sections: [],
            missing_sections: [],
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
          });
        }
        if (url.includes("/api/watchlist")) {
          return jsonResponse({ codes: [], capacity: 100, mounted: true });
        }
        if (url.includes("/api/data/quotes")) return jsonResponse({ items: [], limit: 1, offset: 0 });
        if (url.includes("/api/data/klines")) return jsonResponse({ items: [], limit: 60, offset: 0 });
        if (url.includes("/api/data/minutes")) return jsonResponse({ items: [], limit: 500, offset: 0 });
        const emptyF10 = emptyF10Response(url);
        if (emptyF10) return emptyF10;
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderData();
    const input = screen.getByPlaceholderText("输入代码或名称，例如 sh600519、600519、贵州茅台");
    fireEvent.change(input, { target: { value: "600519" } });
    fireEvent.click(await screen.findByRole("button", { name: /贵州茅台/ }));
    expect(await screen.findByText("日K线")).toBeTruthy();
    expect(await screen.findByText("贵州茅台相关电报")).toBeTruthy();

    // 新增只读面板在空场景下显示明确的空态与缺失状态，不伪造数据。
    expect(await screen.findByText("治理与担保合规")).toBeTruthy();
    expect(await screen.findByText(/还没有违规处理投影/)).toBeTruthy();
    expect(await screen.findByText(/还没有对外担保投影/)).toBeTruthy();
    expect(screen.getByText("违规处理：缺")).toBeTruthy();
    expect(await screen.findByText("北向持股与增发获配")).toBeTruthy();
    expect(await screen.findByText(/还没有北向持股投影/)).toBeTruthy();
    expect(await screen.findByText("指数变动与公司概况剩余分区")).toBeTruthy();
    expect(await screen.findByText(/还没有公司概况剩余分区的原始行/)).toBeTruthy();
    expect(await screen.findByText("股东结构补充与综合评分")).toBeTruthy();
    expect(await screen.findByText(/还没有综合评分投影/)).toBeTruthy();
    expect(await screen.findByText("资讯研报、监管措施与公告路演")).toBeTruthy();
    expect(await screen.findByText(/还没有研究报告投影/)).toBeTruthy();
    expect(await screen.findByText(/还没有公司公告缓存/)).toBeTruthy();
    expect(await screen.findByText("F10 详情正文")).toBeTruthy();
    expect(await screen.findByText(/尚未选择详情正文/)).toBeTruthy();
    expect(await screen.findByText("F10 原始行与公司动态摘要")).toBeTruthy();
    expect(await screen.findByText(/暂无预测、诊断或其他未映射原始行/)).toBeTruthy();
    expect(await screen.findByText(/还没有公司动态摘要原始行/)).toBeTruthy();

    const from = screen.getByLabelText("导出开始日期") as HTMLInputElement;
    const to = screen.getByLabelText("导出结束日期") as HTMLInputElement;
    fireEvent.change(from, { target: { value: "2026-12-01" } });
    fireEvent.change(to, { target: { value: "2026-12-02" } });

    const all = screen.getByRole("link", { name: "导出全部" });
    const one = screen.getByRole("link", { name: "导出" });
    const violationExport = screen.getByRole("link", { name: "导出违规处理" });
    for (const link of [all, one, violationExport]) {
      const href = link.getAttribute("href") ?? "";
      expect(href).toContain("from=2026-12-01");
      expect(href).toContain("to=2026-12-02");
      expect(href).toContain("code=sh600519");
    }
    expect(all.getAttribute("href")).toContain("format=zip");
    expect(screen.getByRole("link", { name: "导出概况原始行" }).getAttribute("href")).toContain(
      "entry=CWServ.tdxf10_gg_gsgk",
    );
    expect(screen.getByRole("link", { name: "导出公司公告" }).getAttribute("href")).toContain(
      "kind=gg",
    );

    fireEvent.change(from, { target: { value: "2026-12-03" } });
    expect(screen.getByText("开始日期不能晚于结束日期。")).toBeTruthy();
    for (const link of [all, one, violationExport]) {
      expect(link.getAttribute("aria-disabled")).toBe("true");
      expect(link.hasAttribute("href")).toBe(false);
    }

    fireEvent.change(from, { target: { value: "" } });
    fireEvent.change(to, { target: { value: "" } });
    for (const link of [all, one, violationExport]) {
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
          return jsonResponse({ items: [{ code: "sz000001", name: "平安银行" }], source: "index" });
        }
        if (url.endsWith("/api/stocks/sz000001")) {
          return jsonResponse({
            code: "000001",
            name: "平安银行",
            datasets: [
              { key: "klines", label: "日K线", rows: 12, from: "2026-12-01", to: "2026-12-22" },
            ],
          });
        }
        if (url.includes("/api/stocks/sz000001/overview")) {
          return jsonResponse(overviewFixture("000001", "平安银行"));
        }
        if (url.includes("/api/stocks/sz000001/financials")) {
          return jsonResponse({ ...emptyFinancials, code: "000001" });
        }
        if (url.includes("/api/stocks/sz000001/valuation")) {
          return jsonResponse({ ...emptyValuation, code: "000001" });
        }
        if (url.includes("/api/stocks/sz000001/statements")) {
          return jsonResponse({ ...emptyStatements, code: "000001" });
        }
        if (
          url.includes("/api/stocks/sz000001/share-capital") ||
          url.includes("/api/stocks/sz000001/shareholder-counts") ||
          url.includes("/api/stocks/sz000001/dividends")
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
        if (
          url.includes("/shareholder-controllers") ||
          url.includes("/top-shareholders") ||
          url.includes("/shareholder-changes") ||
          url.includes("/shareholder-change-plans") ||
          url.includes("/institutions") ||
          url.includes("/institution-types") ||
          url.includes("/profit-forecasts") ||
          url.includes("/profit-forecast-actuals") ||
          url.includes("/finance-diagnoses")
        ) {
          return jsonResponse(emptyShareholderResearch);
        }
        if (url.includes("/api/coverage")) return jsonResponse({ items: [] });
        if (url.includes("/api/sectors/stock/")) {
          return jsonResponse({ code: "000001", items: [], source: "empty", degraded: false, warnings: [] });
        }
        if (url.includes("/api/tasks")) return jsonResponse({ items: [], tasks: [] });
        if (url.includes("/api/data/news")) {
          return jsonResponse({ items: [], total: 0, limit: 5, offset: 0 });
        }
        if (url.includes("/api/decision/stocks/")) {
          return jsonResponse({
            code: "000001",
            as_of_date: "2026-04-02",
            context_version: "test",
            rule_version: "stock-diag-rules-test",
            param_version: "stock-diag-params-test",
            diagnostic_only: true,
            availability: { decision_date: "2026-04-02", rule: "test" },
            rules: [],
            missing_inputs: [],
            raw_only_sections: [],
            missing_sections: [],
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
          });
        }
        if (url.includes("/api/watchlist")) {
          return jsonResponse({ codes: [], capacity: 100, mounted: true });
        }
        if (url.includes("/api/data/quotes")) return jsonResponse({ items: [], limit: 1, offset: 0 });
        if (url.includes("/api/data/klines")) return jsonResponse({ items: [], limit: 60, offset: 0 });
        if (url.includes("/api/data/minutes")) return jsonResponse({ items: [], limit: 500, offset: 0 });
        const emptyF10 = emptyF10Response(url);
        if (emptyF10) return emptyF10;
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderData();
    expect(await screen.findByText("平安银行")).toBeTruthy();
    expect(await screen.findByText("日K线")).toBeTruthy();
    const link = screen.getByRole("link", { name: "导出全部" });
    expect(link.getAttribute("href")).toContain("code=sz000001");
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
            shareholder_controllers: { latest: null, count: 1 },
            top_shareholders: { latest: null, count: 1 },
            shareholder_changes: { latest: null, count: 1 },
            shareholder_change_plans: { latest: null, count: 1 },
            institutions: { latest: null, count: 1 },
            institution_types: { latest: null, count: 1 },
            profit_forecasts: { latest: null, count: 1 },
            profit_forecast_actuals: { latest: null, count: 1 },
            finance_diagnoses: { latest: null, count: 2 },
            violations: { latest: null, count: 1 },
            guarantees: { latest: null, count: 1 },
            northbound_holdings: { latest: null, count: 1 },
            allotment_dates: { latest: null, count: 1 },
            allotment_details: { latest: null, count: 1 },
            index_changes: { latest: null, count: 1 },
            shareholder_rankings: { latest: null, count: 1 },
            top_circulating_snapshots: { latest: null, count: 1 },
            bond_holders: { latest: null, count: 1 },
            overall_ratings: { latest: null, count: 1 },
            research_reports: { latest: null, count: 1 },
            supervision_measures: { latest: null, count: 1 },
            finance_reviews: { latest: null, count: 1 },
            news_cache: { latest: null, count: 3 },
            f10_raw: { count: 3, sections: [] },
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
              shareholder_controllers_status: "present",
              top_shareholders_status: "present",
              shareholder_changes_status: "present",
              shareholder_change_plans_status: "present",
              institutions_status: "present",
              institution_types_status: "present",
              profit_forecasts_status: "present",
              profit_forecast_actuals_status: "present",
              finance_diagnoses_status: "present",
              violations_status: "present",
              guarantees_status: "present",
              northbound_holdings_status: "present",
              allotment_dates_status: "present",
              allotment_details_status: "present",
              index_changes_status: "present",
              shareholder_rankings_status: "present",
              top_circulating_snapshots_status: "present",
              bond_holders_status: "present",
              institution_holdings_status: "raw_only",
              overall_ratings_status: "present",
              research_reports_status: "present",
              supervision_measures_status: "present",
              finance_reviews_status: "present",
              news_cache_status: "present",
              digest_status: "raw_only",
              digest_sections: [
                { entry: "CWServ.tdxf10_gg_zxts", section: "tips", rows: 1 },
              ],
              raw_f10_status: "present",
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
              shareholder_controllers_present: true,
              top_shareholders_present: true,
              shareholder_changes_present: true,
              shareholder_change_plans_present: true,
              institutions_present: true,
              institution_types_present: true,
              profit_forecasts_present: true,
              profit_forecast_actuals_present: true,
              finance_diagnoses_present: true,
              violations_present: true,
              guarantees_present: true,
              northbound_holdings_present: true,
              allotment_dates_present: true,
              allotment_details_present: true,
              index_changes_present: true,
              shareholder_rankings_present: true,
              top_circulating_snapshots_present: true,
              bond_holders_present: true,
              overall_ratings_present: true,
              research_reports_present: true,
              supervision_measures_present: true,
              finance_reviews_present: true,
              news_cache_present: true,
              raw_f10_present: true,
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
              stock_controller_rows: 1,
              stock_top_shareholder_rows: 1,
              stock_shareholder_change_rows: 1,
              stock_shareholder_change_plan_rows: 1,
              stock_institution_rows: 1,
              stock_institution_type_rows: 1,
              stock_profit_forecast_rows: 1,
              stock_profit_forecast_actual_rows: 1,
              stock_finance_diagnosis_rows: 2,
              stock_violation_rows: 1,
              stock_guarantee_rows: 1,
              stock_northbound_holding_rows: 1,
              stock_allotment_date_rows: 1,
              stock_allotment_detail_rows: 1,
              stock_index_change_rows: 1,
              stock_shareholder_ranking_rows: 1,
              stock_top_circulating_snapshot_rows: 1,
              stock_bond_holder_rows: 1,
              stock_overall_rating_rows: 1,
              stock_research_report_rows: 1,
              stock_supervision_measure_rows: 1,
              stock_finance_review_rows: 1,
              stock_news_cache_rows: 3,
              stock_f10_raw_row_count: 3,
              stock_f10_raw_sections: [
                { entry: "CWServ.tdxf10_gg_gsgk", section: "0", rows: 1 },
                { entry: "CWServ.tdxf10_gg_cwzd", section: "cwzpf_zx", rows: 1 },
                { entry: "CWServ.tdxf10_gg_zbyz", section: "gqzr", rows: 1 },
              ],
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
              latest_controller_report_date: "2025-12-31",
              latest_top_shareholder_report_date: "2026-06-30",
              latest_shareholder_change_date: "2026-01-01",
              latest_shareholder_plan_announcement_date: "2026-03-13",
              latest_institution_report_date: "2026-06-30",
              latest_institution_type_report_date: "2026-06-30",
              latest_profit_forecast_base_year: "2026",
              latest_profit_forecast_actual_year: "2025",
              latest_finance_diagnosis_report_date: "2025-12-31",
              latest_violation_filing_date: "2025-07-03",
              latest_guarantee_report_date: "2025-12-31",
              latest_northbound_metric_date: "2026-04-01",
              latest_allotment_date: "2016-03-01",
              latest_allotment_detail_date: "2016-03-01",
              latest_index_change_adjust_date: "2026-06-15",
              latest_top_circulating_report_date: "2026-06-30",
              latest_overall_rating_date: "2026-05-28",
              latest_research_report_date: "2026-05-05",
              latest_supervision_publish_date: "2026-05-01",
              latest_finance_review_date: "2026-05-06",
              latest_news_cache_date: "2026-05-26",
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
        if (url.includes("/api/stocks/000001/shareholder-controllers")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                report_date: "2025-12-31",
                controlling_shareholder: "股东甲",
                actual_controller: "股东甲",
                ultimate_controller: "股东甲",
                controlling_share_pct: 17.61,
                controlling_total_pct: 17.61,
                controlling_shares: 112146,
                control_chain: "控制链A",
                control_chain_detail: "控制链B",
                controller_summary: "股东甲(17.61%)",
                company_full_name: "示例股份有限公司",
                source: "f10.shareholders:controller",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/top-shareholders")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                report_date: "2026-06-30",
                shareholder_name: "股东甲",
                rank: "1",
                shares: 112146,
                holding_pct: 17.61,
                share_nature: "流通A股",
                shareholder_type: "境内非国有法人",
                source: "f10.shareholders:top",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 500,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/profit-forecasts")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                base_year: "2026",
                alignment_flag: 0,
                eps_year1: 1.183,
                eps_year2: 1.513,
                eps_year3: 2.0,
                net_profit_year1: 85636.75,
                net_profit_year2: 109685.5,
                net_profit_year3: 145129.25,
                revenue_year1: 16179042.5,
                revenue_year2: 18074898.75,
                revenue_year3: 20479405.0,
                institution_count: 18,
                source: "f10.profit_forecast:ylyctj",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/profit-forecast-actuals")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                year: "2025",
                eps_actual: 1.05,
                net_profit_actual: 70000,
                source: "f10.profit_forecast:actuals",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/finance-diagnoses")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                section: "yynl",
                report_date: "2025-12-31",
                stock_name: "神州数码",
                benchmark: "软件服务",
                rank: 12,
                rank_change: 3,
                grade_code: "A",
                score: 78,
                percentile: 85.5,
                z_value: null,
                source: "f10.finance_diagnosis:yynl",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
              {
                code: "000001",
                section: "zzyj",
                report_date: "2025-12-31",
                stock_name: null,
                benchmark: null,
                rank: null,
                rank_change: null,
                grade_code: null,
                score: null,
                percentile: null,
                z_value: 2.35,
                source: "f10.finance_diagnosis:zzyj",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/violations")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                row_key: "rec_id:1002115",
                detail_id: "1002115",
                filing_date: "2025-07-03",
                progress: "已结案",
                penalty_decision: "罚款",
                penalty_published_date: "2025-07-10",
                case_type: "信息披露",
                extension: null,
                query_key: "q1:wgcl",
                source: "f10.governance:wgcl",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/guarantees")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                row_key: "rs0:r0",
                report_date: "2025-12-31",
                guarantor: "担保方甲",
                guaranteed_party: "被担保方乙",
                amount: 1234.5,
                currency: "人民币",
                guarantee_type: "连带责任",
                completed_text: "否",
                related_party_text: "是",
                actual_date: "2025-06-01",
                term: "3年",
                query_key: "q1:dbmx",
                source: "f10.governance:dbmx",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/northbound-holdings")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                metric_date: "2026-04-01",
                holding_pct: 0.63,
                holding_shares: 4_604_186,
                change_shares: -1_960_712,
                change_pct: -29.8666,
                close_price: 33.37,
                query_key: "q1:bszj",
                source: "f10.northbound_holding:bszj",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/allotment-dates")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                allotment_date: "2016-03-01",
                query_key: "q1:zfpg_bgq",
                source: "f10.allotment_details:zfpg_bgq",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/allotment-details")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                allotment_date: "2016-03-01",
                row_key: "id:7",
                institution_name: "获配机构甲",
                shareholder_id: "股东ID甲",
                detail_param: "详情参数甲",
                detail_flag: "7",
                allotted_shares: 1_000_000,
                subscribed_shares: 1_200_000,
                allotted_amount: 12_345_678,
                lockup_months: 6,
                institution_type: "机构类型甲",
                unlock_date: "2016-09-01",
                query_key: "q1:zfpg",
                source: "f10.allotment_details:zfpg",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/index-changes")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                row_key: "rs0:r0",
                announce_date: "2026-05-01",
                direction: "调入",
                index_name: "沪深300",
                announce_day_pct: 1.2,
                adjust_date: "2026-06-15",
                adjust_day_pct: -0.5,
                query_key: "q1:idx",
                source: "f10.company_profile:9",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/shareholder-rankings")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                peer_code: "600002",
                peer_name: "同行甲",
                market: "0",
                shareholder_count: 5450,
                change_pct: -9.1,
                row_order: 0,
                query_key: "q1:rank",
                source: "f10.shareholders:ranking",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 500,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/top-circulating-snapshots")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                report_date: "2026-06-30",
                total_shares: 60_000_000,
                circulating_shares: 50_000_000,
                query_key: "q1:ltgd",
                source: "f10.shareholders:top_circulating",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/bond-holders")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                row_key: "rec_id:88",
                bond_code: "123001",
                bond_name: "转债甲",
                holding_count: 1000,
                holding_pct: 2.5,
                query_key: "q1:bonds",
                source: "f10.shareholders:bonds",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/overall-ratings")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                as_of_date: "2026-05-28",
                total_score: 3.26,
                industry_rank: 2,
                industry_total: 40,
                market_rank: 714,
                market_total: 5523,
                beat_market_pct: 87.09,
                capital_score: 1,
                fundamental_score: 2.9,
                news_score: 4.5,
                theme_score: 5,
                industry_name: "行业甲",
                stock_name: "股票名甲",
                query_key: "q1:pf",
                source: "f10.stock_score:pf",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/research-reports")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                row_key: "T011:1629068",
                detail_id: "1629068",
                title: "研报标题甲",
                rating: "买入评级",
                analyst: "研究员甲",
                report_date: "2026-05-05",
                server_flag: "0",
                attachment: "ybdz-1",
                query_key: "q1:r",
                source: "f10.company_news:gsyj",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 500,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/supervision-measures")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                row_key: "rs0:r0",
                publish_date: "2026-05-01",
                target: "对象甲",
                measure: "监管措施甲",
                content: "措施内容甲",
                link: "https://example.test/letter",
                query_key: "q1:s",
                source: "f10.company_news:jgcs",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 500,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/finance-reviews")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                row_key: "rec_id:9001",
                detail_id: "9001",
                title: "点评标题甲",
                institution: "点评机构甲",
                review_date: "2026-05-06",
                query_key: "q1:f",
                source: "f10.company_news:finance_review",
                fetched_at: "2026-12-23T09:00:00.000Z",
                run_id: 5,
                raw_json: "{}",
              },
            ],
            limit: 500,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/news-cache")) {
          const kind = /[?&]kind=([^&]+)/.exec(url)?.[1] ?? "";
          const baseRow = {
            code: "000001",
            row_key: "",
            rec_id: null,
            title: null,
            issue_date: null,
            redistime: null,
            tableid: null,
            typecode: null,
            typename: null,
            url: null,
            source_name: null,
            relatecolumn: null,
            roadshow_type: null,
            start_date: null,
            start_time: null,
            end_time: null,
            summary: null,
            query_key: `q1:${kind}`,
            source: `f10.cache_list:${kind}`,
            fetched_at: "2026-12-23T09:00:00.000Z",
            run_id: 5,
            raw_json: "{}",
          };
          const items =
            kind === "gg"
              ? [
                  {
                    ...baseRow,
                    kind: "gg",
                    row_key: "rec_id:1225329064",
                    rec_id: "1225329064",
                    title: "公告标题甲",
                    issue_date: "2026-05-26 00:00:00",
                    typename: "年度报告",
                    url: "http://example.test/a.pdf",
                    source_name: "交易所",
                  },
                ]
              : kind === "xw"
                ? [
                    {
                      ...baseRow,
                      kind: "xw",
                      row_key: "rec_id:news-1",
                      rec_id: "news-1",
                      title: "新闻标题甲",
                      issue_date: "2026-05-27",
                      relatecolumn: "相关栏目甲",
                      source_name: "财经媒体",
                    },
                  ]
                : kind === "ly"
                  ? [
                      {
                        ...baseRow,
                        kind: "ly",
                        row_key: "rs0:r0",
                        title: "路演标题甲",
                        roadshow_type: "业绩说明会",
                        start_date: "2026-05-28",
                        start_time: "15:00",
                        end_time: "16:00",
                        summary: "路演摘要甲",
                        url: "https://example.test/roadshow",
                      },
                    ]
                  : [];
          return jsonResponse({
            code: "000001",
            kind: kind || null,
            items,
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/digest")) {
          return jsonResponse({
            code: "000001",
            section: null,
            items: [
              {
                code: "000001",
                entry: "CWServ.tdxf10_gg_zxts",
                section: "tips",
                query_key: "q1:tips",
                result_set: 0,
                row_ordinal: 0,
                row_key: "rs0:r0",
                columns: ["gsdw"],
                row: { gsdw: "摘要原值" },
                row_cells: null,
                source: "f10.digest:tips",
                fetched_at: "2026-12-24T00:00:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
            note: "digest rows keep their raw JSON; the method docs confirm no field mapping",
          });
        }
        if (url.includes("/api/stocks/000001/f10/raw")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                entry: "CWServ.tdxf10_gg_gsgk",
                section: "0",
                query_key: "q1:gsgk0",
                result_set: 0,
                row_ordinal: 0,
                row_key: "rs0:r0",
                columns: ["T001"],
                row: { T001: "公司概况原值" },
                row_cells: null,
                source: "f10.company_profile:0",
                fetched_at: "2026-12-24T00:00:00.000Z",
                run_id: 5,
              },
              {
                code: "000001",
                entry: "CWServ.tdxf10_gg_cwzd",
                section: "cwzpf_zx",
                query_key: "q1:cwzd",
                result_set: 0,
                row_ordinal: 0,
                row_key: "rs0:r0",
                columns: ["N001"],
                row: { N001: "诊断原值" },
                row_cells: null,
                source: "f10.finance_diagnosis:cwzpf_zx",
                fetched_at: "2026-12-24T00:00:00.000Z",
                run_id: 5,
              },
              {
                code: "000001",
                entry: "CWServ.tdxf10_gg_zbyz",
                section: "gqzr",
                query_key: "q1:gqzr",
                result_set: 0,
                row_ordinal: 0,
                row_key: "rs0:r0",
                columns: ["T001"],
                row: { T001: "治理原值" },
                row_cells: null,
                source: "f10.governance:gqzr",
                fetched_at: "2026-12-24T00:00:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/data/f10/detail")) {
          if (url.includes("detail_type=cwfx") && url.includes("record_id=9001")) {
            return jsonResponse({
              detail_type: "cwfx",
              record_id: "9001",
              title: "点评正文标题",
              content: "点评正文内容",
              content_hash: "hash-9001",
              query_key: "q1:detail",
              source: "f10.detail:cwfx",
              fetched_at: "2026-12-24T00:00:00.000Z",
              run_id: 5,
              raw: { Title: "点评正文标题", Txt: "点评正文内容" },
            });
          }
          return new Response(
            JSON.stringify({ error: { code: "detail_not_found", message: "detail_not_found" } }),
            { status: 404, headers: { "Content-Type": "application/json" } },
          );
        }
        if (url.includes("/api/stocks/000001/institutions")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                report_date: "2026-06-30",
                institution_count: 42,
                total_shares: 12345678,
                change_shares: 234567,
                market_value: 987654321,
                holding_pct: 15.25,
                market_value_pct: 14.75,
                avg_shares: 293944.7,
                source: "f10.shareholders:institutions",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/institution-types")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                report_date: "2026-06-30",
                institution_type: "基金",
                shares: 8000000,
                holding_pct: 9.88,
                change_value: 120000,
                change_text: "增持",
                source: "f10.shareholders:institution_types",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 500,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/shareholder-changes")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                start_date: "2026-01-01",
                end_date: "2026-03-31",
                shareholder_name: "股东乙",
                avg_price: 12.5,
                change_shares: 200000,
                shares_after: 1200000,
                change_method: "集中竞价",
                identity: "董事",
                source: "f10.shareholders:changes",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
            offset: 0,
          });
        }
        if (url.includes("/api/stocks/000001/shareholder-change-plans")) {
          return jsonResponse({
            code: "000001",
            items: [
              {
                code: "000001",
                latest_announcement_date: "2026-03-13",
                shareholder_name: "股东乙",
                detail_record_id: "1078327",
                direction: "减持",
                shareholder_identity: "董事",
                planned_max_shares: 220937,
                planned_max_pct: 0.0305,
                planned_max_amount: 3000000,
                start_date: "2026-04-07",
                end_date: "2026-07-06",
                progress: "进行中",
                source: "f10.shareholders:plan",
                fetched_at: "2026-12-23T01:30:00.000Z",
                run_id: 5,
              },
            ],
            limit: 200,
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
              controllers: 1,
              top_shareholders: 1,
              shareholder_changes: 1,
              shareholder_change_plans: 1,
              institution_summaries: 1,
              institution_types: 1,
              profit_forecasts: 1,
              profit_forecast_actuals: 1,
              finance_diagnoses: 2,
              violations: 1,
              guarantees: 1,
              northbound_holdings: 1,
              allotment_dates: 1,
              allotment_details: 1,
              index_changes: 1,
              research_reports: 1,
              supervision_measures: 1,
              finance_reviews: 1,
              news_cache_items: 3,
              detail_bodies: 1,
              raw_rows: 3,
              raw_only_sections: 2,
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
        if (
          url.includes("/shareholder-controllers") ||
          url.includes("/top-shareholders") ||
          url.includes("/shareholder-changes") ||
          url.includes("/shareholder-change-plans") ||
          url.includes("/institutions") ||
          url.includes("/institution-types") ||
          url.includes("/profit-forecasts") ||
          url.includes("/profit-forecast-actuals") ||
          url.includes("/finance-diagnoses")
        ) {
          return jsonResponse(emptyShareholderResearch);
        }
        if (url.includes("/api/coverage")) return jsonResponse({ items: [] });
        if (url.includes("/api/sectors/stock/")) {
          return jsonResponse({ code: "000001", items: [], source: "empty", degraded: false, warnings: [] });
        }
        if (url.includes("/api/tasks")) return jsonResponse({ items: [], tasks: [] });
        if (url.includes("/api/data/news")) {
          return jsonResponse({ items: [], total: 0, limit: 5, offset: 0 });
        }
        if (url.includes("/api/decision/stocks/")) {
          return jsonResponse({
            code: "000001",
            as_of_date: "2026-04-02",
            context_version: "test",
            rule_version: "stock-diag-rules-test",
            param_version: "stock-diag-params-test",
            diagnostic_only: true,
            availability: { decision_date: "2026-04-02", rule: "test" },
            rules: [],
            missing_inputs: [],
            raw_only_sections: [],
            missing_sections: [],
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
          });
        }
        if (url.includes("/api/watchlist")) {
          return jsonResponse({ codes: [], capacity: 100, mounted: true });
        }
        if (url.includes("/api/data/quotes")) return jsonResponse({ items: [], limit: 1, offset: 0 });
        if (url.includes("/api/data/klines")) return jsonResponse({ items: [], limit: 60, offset: 0 });
        if (url.includes("/api/data/minutes")) return jsonResponse({ items: [], limit: 500, offset: 0 });
        const emptyF10 = emptyF10Response(url);
        if (emptyF10) return emptyF10;
        throw new Error(`unexpected ${url}`);
      }),
    );

    renderData();
    expect(await screen.findByText("核心画像与数据完整度")).toBeTruthy();
    expect((await screen.findAllByText("银行")).length).toBeGreaterThan(0);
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
    expect(await screen.findByText("控股股东与十大股东")).toBeTruthy();
    expect(await screen.findByText("股东甲(17.61%)")).toBeTruthy();
    expect(await screen.findByText("示例股份有限公司")).toBeTruthy();
    expect(await screen.findByText("境内非国有法人")).toBeTruthy();
    expect(await screen.findByText("股东变动与增减持计划")).toBeTruthy();
    expect(await screen.findByText("集中竞价")).toBeTruthy();
    expect(await screen.findByText("12.50 元")).toBeTruthy();
    expect(await screen.findByText("减持")).toBeTruthy();
    expect(await screen.findByText("进行中")).toBeTruthy();
    expect(await screen.findByText("300.00 万元")).toBeTruthy();
    expect(await screen.findByText("机构持股与类型分布")).toBeTruthy();
    expect(await screen.findByText("1234.57 万股")).toBeTruthy();
    expect(await screen.findByText("9.88 亿元")).toBeTruthy();
    expect(await screen.findByText("15.25%")).toBeTruthy();
    expect(await screen.findByText("29.39 万股")).toBeTruthy();
    expect(await screen.findByText("机构持股汇总")).toBeTruthy();
    expect(await screen.findByText("机构类型分布")).toBeTruthy();
    expect(await screen.findByText("9.88%")).toBeTruthy();
    expect(await screen.findByText("12.00 万元")).toBeTruthy();
    expect(await screen.findByText("增持")).toBeTruthy();
    expect(await screen.findByText("盈利预测与历史实际")).toBeTruthy();
    expect(await screen.findByText("机构盈利预测")).toBeTruthy();
    expect(await screen.findByText("历史实际值")).toBeTruthy();
    expect(await screen.findByText("1.183")).toBeTruthy();
    expect(await screen.findByText("1.513")).toBeTruthy();
    expect(await screen.findByText("85,636.75")).toBeTruthy();
    expect(await screen.findByText("16,179,042.5")).toBeTruthy();
    expect(await screen.findByText("1.05")).toBeTruthy();
    expect(await screen.findByText("70,000")).toBeTruthy();
    expect(await screen.findByText("财务诊断")).toBeTruthy();
    expect(await screen.findByText("营运能力")).toBeTruthy();
    expect(await screen.findByText("Z值预警")).toBeTruthy();
    expect(await screen.findByText("85.5")).toBeTruthy();
    expect(await screen.findByText("2.35")).toBeTruthy();

    // 治理与担保
    expect(await screen.findByText("治理与担保合规")).toBeTruthy();
    expect(await screen.findByText("已结案")).toBeTruthy();
    expect(await screen.findByText("罚款")).toBeTruthy();
    expect(await screen.findByText("信息披露")).toBeTruthy();
    expect(await screen.findByText("1002115")).toBeTruthy();
    expect(await screen.findByText("担保方甲")).toBeTruthy();
    expect(await screen.findByText("被担保方乙")).toBeTruthy();
    expect(await screen.findByText("1,234.5")).toBeTruthy();
    expect(await screen.findByText("连带责任")).toBeTruthy();
    expect(await screen.findByText("违规处理：有")).toBeTruthy();
    expect(await screen.findByText("担保明细：有")).toBeTruthy();

    // 北向持股与增发获配
    expect(await screen.findByText("北向持股与增发获配")).toBeTruthy();
    expect(await screen.findByText("2026-04-01")).toBeTruthy();
    expect(await screen.findByText("0.63%")).toBeTruthy();
    expect(await screen.findByText("4,604,186")).toBeTruthy();
    expect(await screen.findByText("-29.87%")).toBeTruthy();
    expect(await screen.findByText("33.37")).toBeTruthy();
    expect(await screen.findByText("获配机构甲")).toBeTruthy();
    expect(await screen.findByText("股东ID甲")).toBeTruthy();
    expect(await screen.findByText("12,345,678")).toBeTruthy();
    expect(await screen.findByText("2016-09-01")).toBeTruthy();
    expect(await screen.findByText("北向持股：有")).toBeTruthy();
    expect(await screen.findByText("增发日期：有")).toBeTruthy();
    expect(await screen.findByText("增发明细：有")).toBeTruthy();

    // 指数变动与公司概况剩余分区
    expect(await screen.findByText("指数变动与公司概况剩余分区")).toBeTruthy();
    expect(await screen.findByText("调入")).toBeTruthy();
    expect(await screen.findByText("沪深300")).toBeTruthy();
    expect(await screen.findByText("1.20%")).toBeTruthy();
    expect(await screen.findByText("-0.50%")).toBeTruthy();
    expect(await screen.findByText("指数变动：有")).toBeTruthy();
    expect(await screen.findByText("公司概况剩余分区（仅原始行）")).toBeTruthy();
    expect(await screen.findByText(/公司概况原值/)).toBeTruthy();

    // 股东剩余与综合评分
    expect(await screen.findByText("股东结构补充与综合评分")).toBeTruthy();
    expect(await screen.findByText("同行甲")).toBeTruthy();
    expect(await screen.findByText("5,450")).toBeTruthy();
    expect(await screen.findByText("-9.10%")).toBeTruthy();
    expect(await screen.findByText("60,000,000")).toBeTruthy();
    expect(await screen.findByText("50,000,000")).toBeTruthy();
    expect(await screen.findByText("123001")).toBeTruthy();
    expect(await screen.findByText("转债甲")).toBeTruthy();
    expect(await screen.findByText("2.50%")).toBeTruthy();
    expect(await screen.findByText("2026-05-28")).toBeTruthy();
    expect(await screen.findByText("3.26")).toBeTruthy();
    expect(await screen.findByText("2 / 40")).toBeTruthy();
    expect(await screen.findByText("714 / 5,523")).toBeTruthy();
    expect(await screen.findByText("87.09%")).toBeTruthy();
    expect(await screen.findByText("股票名甲")).toBeTruthy();
    expect(await screen.findByText("同行排名：有")).toBeTruthy();
    expect(await screen.findByText("流通快照：有")).toBeTruthy();
    expect(await screen.findByText("债券持有人：有")).toBeTruthy();
    expect(await screen.findByText("机构明细：仅原始行")).toBeTruthy();
    expect(await screen.findByText("综合评分：有")).toBeTruthy();

    // 资讯研报、监管措施与公告路演
    expect(await screen.findByText("资讯研报、监管措施与公告路演")).toBeTruthy();
    expect(await screen.findByText("研报标题甲")).toBeTruthy();
    expect(await screen.findByText("买入评级")).toBeTruthy();
    expect(await screen.findByText("研究员甲")).toBeTruthy();
    expect(await screen.findByText("1629068")).toBeTruthy();
    expect(await screen.findByText("对象甲")).toBeTruthy();
    expect(await screen.findByText("监管措施甲")).toBeTruthy();
    expect(await screen.findByText("措施内容甲")).toBeTruthy();
    expect(await screen.findByText("点评标题甲")).toBeTruthy();
    expect(await screen.findByText("点评机构甲")).toBeTruthy();
    expect(await screen.findByText("9001")).toBeTruthy();
    expect(await screen.findByText("公告标题甲")).toBeTruthy();
    expect(await screen.findByText("年度报告")).toBeTruthy();
    expect(await screen.findByText("新闻标题甲")).toBeTruthy();
    expect(await screen.findByText("相关栏目甲")).toBeTruthy();
    expect(await screen.findByText("路演标题甲")).toBeTruthy();
    expect(await screen.findByText("路演摘要甲")).toBeTruthy();
    expect(await screen.findByText("业绩说明会")).toBeTruthy();
    expect(await screen.findByText("研报：有")).toBeTruthy();
    expect(await screen.findByText("监管措施：有")).toBeTruthy();
    expect(await screen.findByText("财报点评：有")).toBeTruthy();
    expect(await screen.findByText("资讯缓存：有")).toBeTruthy();

    // 原始行与 digest（仅原始行只读视图）
    expect(await screen.findByText("F10 原始行与公司动态摘要")).toBeTruthy();
    expect(await screen.findByText("预测与诊断剩余分区（仅原始行）")).toBeTruthy();
    expect(await screen.findByText(/诊断原值/)).toBeTruthy();
    expect(await screen.findByText("其他原始行")).toBeTruthy();
    expect(await screen.findByText(/治理原值/)).toBeTruthy();
    expect(await screen.findByText("公司动态摘要（digest，仅原始行）")).toBeTruthy();
    expect(await screen.findByText(/摘要原值/)).toBeTruthy();
    expect(await screen.findByText("digest tips · 1 行")).toBeTruthy();
    expect(await screen.findByText("原始行：有")).toBeTruthy();
    expect(await screen.findByText("公司摘要：仅原始行")).toBeTruthy();

    // 详情正文：从财报点评记录触发读取，并给出实际 detail_type 导出链接。
    fireEvent.click(screen.getByRole("button", { name: "查看正文" }));
    expect(await screen.findByText("点评正文标题")).toBeTruthy();
    expect(await screen.findByText("点评正文内容")).toBeTruthy();
    expect(screen.getByRole("link", { name: "导出详情正文" }).getAttribute("href")).toContain(
      "detail_type=cwfx",
    );
    expect(screen.getByRole("link", { name: "导出详情正文" }).getAttribute("href")).toContain(
      "record_id=9001",
    );
    // 手动读取未入库详情时显示接口错误，不伪造正文。
    fireEvent.change(screen.getByLabelText("详情类型"), { target: { value: "sjqd" } });
    fireEvent.change(screen.getByLabelText("记录 ID"), { target: { value: "missing" } });
    fireEvent.click(screen.getByRole("button", { name: "读取正文" }));
    expect(await screen.findByText("detail_not_found")).toBeTruthy();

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
      "导出控股股东",
      "导出十大股东",
      "导出股东变动",
      "导出增减持计划",
      "导出机构汇总",
      "导出机构类型",
      "导出盈利预测",
      "导出预测实际",
      "导出财务诊断",
      "导出违规处理",
      "导出担保明细",
      "导出北向持股",
      "导出增发日期",
      "导出增发明细",
      "导出指数变动",
      "导出概况原始行",
      "导出同行股东排名",
      "导出流通股东快照",
      "导出债券持有人",
      "导出综合评分",
      "导出研报",
      "导出监管措施",
      "导出财报点评",
      "导出公司公告",
      "导出公司新闻",
      "导出路演",
      "导出原始行",
    ]) {
      const link = screen.getByRole("link", { name: linkName });
      expect(link.getAttribute("href")).toContain("code=000001");
    }
    const overviewRawExport = screen.getByRole("link", { name: "导出概况原始行" });
    expect(overviewRawExport.getAttribute("href")).toContain("entry=CWServ.tdxf10_gg_gsgk");
    const announcementExport = screen.getByRole("link", { name: "导出公司公告" });
    expect(announcementExport.getAttribute("href")).toContain("kind=gg");

    fireEvent.click(screen.getByRole("button", { name: "重建本地投影" }));
    await waitFor(() => {
      expect(calls.some((call) => call.method === "POST" && call.url.includes("/projection/rebuild"))).toBe(true);
    });
  }, 20_000);

});
