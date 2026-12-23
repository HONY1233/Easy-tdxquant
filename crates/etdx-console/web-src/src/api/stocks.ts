// 「我的数据」：先按代码/名称找到一只票，再看它有哪些数据。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get } from "@/lib/api-client";

export interface StockHit {
  code: string;
  name: string | null;
}

export interface StockSearchResult {
  items: StockHit[];
  /** index = 有名称索引；code_only = 网关不可达，只能按代码。 */
  source: "index" | "code_only" | "empty";
}

export function useStockSearch(query: string) {
  const q = query.trim();
  return useQuery({
    queryKey: ["stock-search", q],
    queryFn: () =>
      get<StockSearchResult>(`/api/stocks/search?q=${encodeURIComponent(q)}&limit=8`),
    enabled: q.length >= 2,
    staleTime: 60_000,
  });
}

export interface SymbolDataset {
  key: string;
  label: string;
  rows: number;
  from: string | null;
  to: string | null;
}

export function useStockSummary(code: string | null) {
  return useQuery({
    queryKey: ["stock-summary", code],
    queryFn: () =>
      get<{ code: string; name: string | null; datasets: SymbolDataset[] }>(`/api/stocks/${code}`),
    enabled: Boolean(code),
    staleTime: 10_000,
  });
}

export interface StockTheme {
  topic_id: string;
  topic_name: string;
}

export interface StockProfile {
  code: string;
  name: string | null;
  market: string | null;
  industry_code: number | null;
  industry_name: string | null;
  province_code: number | null;
  ipo_date: string | null;
  total_shares: number | null;
  float_shares: number | null;
  shareholders: number | null;
  stock_type: string | null;
  themes: StockTheme[];
  themes_json: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockFinancialPeriod {
  code: string;
  report_date: string;
  period_type: string;
  announced_at: string | null;
  available_at: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockFinancialMetric {
  code: string;
  report_date: string;
  period_type: string;
  metric_key: string;
  value_num: number | null;
  value_text: string | null;
  unit: string | null;
  source: string;
  source_field: string | null;
  normalizer_version: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockFinancialStatement {
  code: string;
  report_date: string;
  report_type: "zcfzb" | "lyb" | "xjllb";
  industry_template: number;
  field_key: string;
  field_label: string | null;
  field_note: string | null;
  value_num: number | null;
  value_text: string | null;
  unit: string | null;
  source: string;
  normalizer_version: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockStatementSummary {
  count: number;
  latest_report_date: string | null;
  report_types: Array<{
    report_type: "zcfzb" | "lyb" | "xjllb";
    rows: number;
    latest_report_date: string;
  }>;
}

export interface StockValuationSnapshot {
  code: string;
  as_of_date: string;
  pe_ttm: number | null;
  pe_percentile: number | null;
  pb_mrq: number | null;
  pb_percentile: number | null;
  pcf_ttm: number | null;
  ps_ttm: number | null;
  peg: number | null;
  float_market_cap: number | null;
  total_market_cap: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockShareCapital {
  code: string;
  as_of_date: string;
  total_shares: number | null;
  circulating_shares: number | null;
  restricted_shares: number | null;
  a_shares: number | null;
  unrestricted_circulating: number | null;
  circulating_total: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockShareholderCount {
  code: string;
  report_date: string;
  shareholder_count: number | null;
  avg_shares: number | null;
  shareholders_change_pct: number | null;
  avg_shares_change_pct: number | null;
  avg_market_value_wan: number | null;
  shareholders_change: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockDividend {
  code: string;
  report_date: string;
  board_date: string;
  plan_text: string | null;
  eps: number | null;
  roe_weighted: number | null;
  record_date: string | null;
  ex_dividend_date: string | null;
  progress: string | null;
  progress_code: string | null;
  payout_ratio: number | null;
  distribution_target: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockBusinessComposition {
  code: string;
  report_date: string;
  category: string;
  sequence: string;
  item_name: string;
  revenue: number | null;
  revenue_share_pct: number | null;
  cost: number | null;
  cost_share_pct: number | null;
  gross_profit: number | null;
  profit_share_pct: number | null;
  gross_margin_pct: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockCapitalChange {
  code: string;
  change_date: string;
  total_shares_after: number | null;
  total_shares_before: number | null;
  change_shares: number | null;
  change_pct: number | null;
  reason_code: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockBuyback {
  code: string;
  latest_announcement_date: string;
  first_announcement_date: string;
  progress: string | null;
  repurchased_shares: number | null;
  repurchased_share_pct: number | null;
  avg_price: number | null;
  planned_amount_cap: number | null;
  start_date: string | null;
  end_date: string | null;
  purpose: string | null;
  latest_close_price: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockRestrictedListing {
  code: string;
  unlock_date: string;
  announcement_date: string | null;
  start_date: string | null;
  unlock_shares: number | null;
  unlock_shares_wan: number | null;
  unlock_market_value_wan: number | null;
  query_date: string | null;
  status: string | null;
  share_source: string;
  price: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockRestrictedDetail {
  code: string;
  unlock_date: string;
  shareholder_name: string;
  unlock_quantity: number | null;
  announcement_date: string | null;
  reason: string | null;
  query_date: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockDataStatus {
  code: string;
  status: "complete" | "partial" | "empty";
  profile_status: "present" | "missing";
  financials_status: "present" | "missing";
  valuation_status: "present" | "missing";
  statements_status: "present" | "missing";
  capital_structure_status: "present" | "missing";
  shareholder_counts_status: "present" | "missing";
  dividends_status: "present" | "missing";
  business_composition_status: "present" | "missing";
  capital_changes_status: "present" | "missing";
  buybacks_status: "present" | "missing";
  restricted_listings_status: "present" | "missing";
  restricted_details_status: "present" | "missing";
  profile_present: boolean;
  financials_present: boolean;
  valuation_present: boolean;
  statements_present: boolean;
  capital_structure_present: boolean;
  shareholder_counts_present: boolean;
  dividends_present: boolean;
  business_composition_present: boolean;
  capital_changes_present: boolean;
  buybacks_present: boolean;
  restricted_listings_present: boolean;
  restricted_details_present: boolean;
  stock_profile: boolean;
  stock_financial_periods: number;
  stock_financial_metrics: number;
  stock_valuation_snapshots: number;
  stock_financial_statement_rows: number;
  stock_share_capital_rows: number;
  stock_shareholder_count_rows: number;
  stock_dividend_rows: number;
  stock_business_composition_rows: number;
  stock_capital_change_rows: number;
  stock_buyback_rows: number;
  stock_restricted_listing_rows: number;
  stock_restricted_detail_rows: number;
  statement_report_types: Array<"zcfzb" | "lyb" | "xjllb">;
  missing_statement_report_types: Array<"zcfzb" | "lyb" | "xjllb">;
  latest_period: StockFinancialPeriod | null;
  latest_valuation_date: string | null;
  latest_statement_date: string | null;
  latest_capital_as_of: string | null;
  latest_shareholder_report_date: string | null;
  latest_dividend_report_date: string | null;
  latest_business_report_date: string | null;
  latest_capital_change_date: string | null;
  latest_buyback_announcement_date: string | null;
  latest_restricted_unlock_date: string | null;
  latest_restricted_detail_unlock_date: string | null;
  missing_fields: {
    profile: string[];
    financials: string[];
    valuation: string[];
  };
  fetched_at: string | null;
  age_seconds: number | null;
  stale: boolean;
  stale_after_days: number;
  normalizer_version: string;
  policy: { read_only: boolean; no_network_on_read: boolean };
}

export interface StockOverview {
  code: string;
  name: string | null;
  profile: StockProfile | null;
  financials: {
    latest_period: StockFinancialPeriod | null;
    latest_metrics: StockFinancialMetric[];
    period_count: number;
    metric_count: number;
  };
  valuation: {
    latest: StockValuationSnapshot | null;
    count: number;
  };
  statements: StockStatementSummary;
  share_capital: { latest: StockShareCapital | null; count: number };
  shareholder_counts: { latest: StockShareholderCount | null; count: number };
  dividends: { latest: StockDividend | null; count: number };
  business_composition: { count: number; latest_report_date: string | null };
  capital_changes: { latest: StockCapitalChange | null; count: number };
  buybacks: { latest: StockBuyback | null; count: number };
  restricted_listings: { latest: StockRestrictedListing | null; count: number };
  restricted_details: { latest: StockRestrictedDetail | null; count: number };
  data_status: StockDataStatus;
}

export function useStockOverview(code: string | null) {
  return useQuery({
    queryKey: ["stock-overview", code],
    queryFn: () => get<StockOverview>(`/api/stocks/${code}/overview`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockFinancials(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-financials", code, limit],
    queryFn: () =>
      get<{
        code: string;
        periods: StockFinancialPeriod[];
        metrics: StockFinancialMetric[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/financials?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockValuation(code: string | null, limit = 100) {
  return useQuery({
    queryKey: ["stock-valuation", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockValuationSnapshot[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/valuation?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockStatements(
  code: string | null,
  reportType?: "zcfzb" | "lyb" | "xjllb",
  limit = 2000,
) {
  const typeQuery = reportType ? `&report_type=${reportType}` : "";
  return useQuery({
    queryKey: ["stock-statements", code, reportType ?? "all", limit],
    queryFn: () =>
      get<{
        code: string;
        report_type: string | null;
        items: StockFinancialStatement[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/statements?limit=${limit}&offset=0${typeQuery}`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockShareCapital(code: string | null, limit = 50) {
  return useQuery({
    queryKey: ["stock-share-capital", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockShareCapital[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/share-capital?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockShareholderCounts(code: string | null, limit = 50) {
  return useQuery({
    queryKey: ["stock-shareholder-counts", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockShareholderCount[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/shareholder-counts?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockDividends(code: string | null, limit = 50) {
  return useQuery({
    queryKey: ["stock-dividends", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockDividend[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/dividends?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockBusinessComposition(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-business-composition", code, limit],
    queryFn: () =>
      get<{
        code: string;
        report_date: string | null;
        items: StockBusinessComposition[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/business-composition?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockCapitalChanges(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-capital-changes", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockCapitalChange[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/capital-changes?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockBuybacks(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-buybacks", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockBuyback[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/buybacks?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockRestrictedListings(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-restricted-listings", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockRestrictedListing[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/restricted-listings?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockRestrictedDetails(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-restricted-details", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockRestrictedDetail[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/restricted-details?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockDataStatus(code: string | null) {
  return useQuery({
    queryKey: ["stock-data-status", code],
    queryFn: () => get<StockDataStatus>(`/api/stocks/${code}/data-status`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useRebuildStockProjection(code: string | null) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () =>
      fetch(`/api/stocks/${code}/projection/rebuild`, {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
      }).then(async (response) => {
        if (!response.ok) throw new Error(await response.text());
        return response.json() as Promise<{
          code: string;
          rebuilt: {
            profiles: number;
            periods: number;
            metrics: number;
            statements: number;
            valuations: number;
            capital_snapshots: number;
            shareholder_counts: number;
            dividends: number;
            business_compositions: number;
            capital_changes: number;
            buybacks: number;
            restricted_listings: number;
            restricted_details: number;
            normalizer_version: string;
          };
        }>;
      }),
    onSuccess: async () => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["stock-overview", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-financials", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-valuation", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-statements", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-share-capital", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-shareholder-counts", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-dividends", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-business-composition", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-capital-changes", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-buybacks", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-restricted-listings", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-restricted-details", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-data-status", code] }),
      ]);
    },
  });
}

export interface RelatedNewsItem {
  id: number;
  title: string;
  published_at: string | null;
  source: string;
  category: string | null;
  url: string | null;
  summary: string | null;
}

export function useRelatedNews(keyword: string | null, limit = 5) {
  const q = keyword?.trim() ?? "";
  return useQuery({
    queryKey: ["related-news", q, limit],
    queryFn: async () =>
      (
        await get<{ items: RelatedNewsItem[] }>(
          `/api/data/news?keyword=${encodeURIComponent(q)}&limit=${limit}`,
        )
      ).items,
    enabled: q.length > 0,
    staleTime: 60_000,
  });
}

export interface CoverageBar {
  key: string;
  label: string;
  present: number;
  total: number;
}

export function useMarketCoverage() {
  return useQuery({
    queryKey: ["coverage"],
    queryFn: async () => (await get<{ items: CoverageBar[] }>("/api/coverage")).items,
    staleTime: 60_000,
  });
}
