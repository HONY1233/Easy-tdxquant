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

export interface StockController {
  code: string;
  report_date: string;
  controlling_shareholder: string | null;
  actual_controller: string | null;
  ultimate_controller: string | null;
  controlling_share_pct: number | null;
  controlling_total_pct: number | null;
  controlling_shares: number | null;
  control_chain: string | null;
  control_chain_detail: string | null;
  controller_summary: string | null;
  company_full_name: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockTopShareholder {
  code: string;
  report_date: string;
  shareholder_name: string;
  rank: string;
  shares: number | null;
  holding_pct: number | null;
  share_nature: string | null;
  shareholder_type: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockShareholderChange {
  code: string;
  start_date: string;
  end_date: string;
  shareholder_name: string;
  avg_price: number | null;
  change_shares: number | null;
  shares_after: number | null;
  change_method: string;
  identity: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockShareholderChangePlan {
  code: string;
  latest_announcement_date: string;
  shareholder_name: string;
  detail_record_id: string;
  direction: string | null;
  shareholder_identity: string | null;
  planned_max_shares: number | null;
  planned_max_pct: number | null;
  planned_max_amount: number | null;
  start_date: string | null;
  end_date: string | null;
  progress: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockInstitution {
  code: string;
  report_date: string;
  institution_count: number | null;
  total_shares: number | null;
  change_shares: number | null;
  market_value: number | null;
  holding_pct: number | null;
  market_value_pct: number | null;
  avg_shares: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockInstitutionType {
  code: string;
  report_date: string;
  institution_type: string;
  shares: number | null;
  holding_pct: number | null;
  change_value: number | null;
  change_text: string | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockProfitForecast {
  code: string;
  base_year: string;
  alignment_flag: number | null;
  eps_year1: number | null;
  eps_year2: number | null;
  eps_year3: number | null;
  net_profit_year1: number | null;
  net_profit_year2: number | null;
  net_profit_year3: number | null;
  revenue_year1: number | null;
  revenue_year2: number | null;
  revenue_year3: number | null;
  institution_count: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockProfitForecastActual {
  code: string;
  year: string;
  eps_actual: number | null;
  net_profit_actual: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockFinanceDiagnosis {
  code: string;
  section: string;
  report_date: string;
  stock_name: string | null;
  benchmark: string | null;
  rank: number | null;
  rank_change: number | null;
  grade_code: string | null;
  score: number | null;
  percentile: number | null;
  z_value: number | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

/** present = 有文档确认字段的 typed 投影；raw_only = 仅保留原始行；missing = 本地没有。 */
export type StockF10SectionStatus = "present" | "raw_only" | "missing";

export interface StockViolation {
  code: string;
  row_key: string;
  detail_id: string | null;
  filing_date: string | null;
  progress: string | null;
  penalty_decision: string | null;
  penalty_published_date: string | null;
  case_type: string | null;
  extension: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockGuarantee {
  code: string;
  row_key: string;
  report_date: string | null;
  guarantor: string | null;
  guaranteed_party: string | null;
  amount: number | null;
  currency: string | null;
  guarantee_type: string | null;
  completed_text: string | null;
  related_party_text: string | null;
  actual_date: string | null;
  term: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockNorthboundHolding {
  code: string;
  metric_date: string;
  holding_pct: number | null;
  holding_shares: number | null;
  change_shares: number | null;
  change_pct: number | null;
  close_price: number | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockAllotmentDate {
  code: string;
  allotment_date: string;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockAllotmentDetail {
  code: string;
  allotment_date: string;
  row_key: string;
  institution_name: string | null;
  shareholder_id: string | null;
  detail_param: string | null;
  detail_flag: string | null;
  allotted_shares: number | null;
  subscribed_shares: number | null;
  allotted_amount: number | null;
  lockup_months: number | null;
  institution_type: string | null;
  unlock_date: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockIndexChange {
  code: string;
  row_key: string;
  announce_date: string | null;
  direction: string | null;
  index_name: string | null;
  announce_day_pct: number | null;
  adjust_date: string | null;
  adjust_day_pct: number | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockShareholderRanking {
  code: string;
  peer_code: string;
  peer_name: string | null;
  market: string | null;
  shareholder_count: number | null;
  change_pct: number | null;
  row_order: number;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockTopCirculatingSnapshot {
  code: string;
  report_date: string;
  total_shares: number | null;
  circulating_shares: number | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockBondHolder {
  code: string;
  row_key: string;
  bond_code: string | null;
  bond_name: string | null;
  holding_count: number | null;
  holding_pct: number | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockOverallRating {
  code: string;
  as_of_date: string;
  total_score: number | null;
  industry_rank: number | null;
  industry_total: number | null;
  market_rank: number | null;
  market_total: number | null;
  beat_market_pct: number | null;
  capital_score: number | null;
  fundamental_score: number | null;
  news_score: number | null;
  theme_score: number | null;
  industry_name: string | null;
  stock_name: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockResearchReport {
  code: string;
  row_key: string;
  detail_id: string | null;
  title: string | null;
  rating: string | null;
  analyst: string | null;
  report_date: string | null;
  server_flag: string | null;
  attachment: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockSupervisionMeasure {
  code: string;
  row_key: string;
  publish_date: string | null;
  target: string | null;
  measure: string | null;
  content: string | null;
  link: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockFinanceReview {
  code: string;
  row_key: string;
  detail_id: string | null;
  title: string | null;
  institution: string | null;
  review_date: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export type StockNewsCacheKind = "gg" | "xw" | "ly";

export interface StockNewsCache {
  code: string;
  kind: StockNewsCacheKind | string;
  row_key: string;
  rec_id: string | null;
  title: string | null;
  issue_date: string | null;
  redistime: string | null;
  tableid: string | null;
  typecode: string | null;
  typename: string | null;
  url: string | null;
  source_name: string | null;
  relatecolumn: string | null;
  roadshow_type: string | null;
  start_date: string | null;
  start_time: string | null;
  end_time: string | null;
  summary: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw_json: string;
}

export interface StockF10RawSection {
  entry: string;
  section: string;
  rows: number;
}

/** `/api/stocks/{code}/f10/raw` 与 `/api/stocks/{code}/digest` 共用的原始行视图。 */
export interface StockF10RawRow {
  code: string;
  entry: string;
  section: string;
  query_key: string;
  result_set: number;
  row_ordinal: number;
  row_key: string;
  columns: string[];
  row: unknown;
  row_cells: unknown | null;
  source: string;
  fetched_at: string;
  run_id: number | null;
}

export interface StockDetailBody {
  detail_type: string;
  record_id: string;
  title: string | null;
  content: string | null;
  content_hash: string | null;
  query_key: string;
  source: string;
  fetched_at: string;
  run_id: number | null;
  raw: unknown;
}

export interface StockPage<T> {
  code: string;
  items: T[];
  limit: number;
  offset: number;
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
  shareholder_controllers_status: "present" | "missing";
  top_shareholders_status: "present" | "missing";
  shareholder_changes_status: "present" | "missing";
  shareholder_change_plans_status: "present" | "missing";
  institutions_status: "present" | "missing";
  institution_types_status: "present" | "missing";
  profit_forecasts_status: "present" | "missing";
  profit_forecast_actuals_status: "present" | "missing";
  finance_diagnoses_status: "present" | "missing";
  violations_status: StockF10SectionStatus;
  guarantees_status: StockF10SectionStatus;
  northbound_holdings_status: StockF10SectionStatus;
  allotment_dates_status: StockF10SectionStatus;
  allotment_details_status: StockF10SectionStatus;
  index_changes_status: StockF10SectionStatus;
  shareholder_rankings_status: StockF10SectionStatus;
  top_circulating_snapshots_status: StockF10SectionStatus;
  bond_holders_status: StockF10SectionStatus;
  institution_holdings_status: StockF10SectionStatus;
  overall_ratings_status: StockF10SectionStatus;
  research_reports_status: StockF10SectionStatus;
  supervision_measures_status: StockF10SectionStatus;
  finance_reviews_status: StockF10SectionStatus;
  news_cache_status: StockF10SectionStatus;
  digest_status: StockF10SectionStatus;
  digest_sections: StockF10RawSection[];
  raw_f10_status: StockF10SectionStatus;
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
  shareholder_controllers_present: boolean;
  top_shareholders_present: boolean;
  shareholder_changes_present: boolean;
  shareholder_change_plans_present: boolean;
  institutions_present: boolean;
  institution_types_present: boolean;
  profit_forecasts_present: boolean;
  profit_forecast_actuals_present: boolean;
  finance_diagnoses_present: boolean;
  violations_present: boolean;
  guarantees_present: boolean;
  northbound_holdings_present: boolean;
  allotment_dates_present: boolean;
  allotment_details_present: boolean;
  index_changes_present: boolean;
  shareholder_rankings_present: boolean;
  top_circulating_snapshots_present: boolean;
  bond_holders_present: boolean;
  overall_ratings_present: boolean;
  research_reports_present: boolean;
  supervision_measures_present: boolean;
  finance_reviews_present: boolean;
  news_cache_present: boolean;
  raw_f10_present: boolean;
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
  stock_controller_rows: number;
  stock_top_shareholder_rows: number;
  stock_shareholder_change_rows: number;
  stock_shareholder_change_plan_rows: number;
  stock_institution_rows: number;
  stock_institution_type_rows: number;
  stock_profit_forecast_rows: number;
  stock_profit_forecast_actual_rows: number;
  stock_finance_diagnosis_rows: number;
  stock_violation_rows: number;
  stock_guarantee_rows: number;
  stock_northbound_holding_rows: number;
  stock_allotment_date_rows: number;
  stock_allotment_detail_rows: number;
  stock_index_change_rows: number;
  stock_shareholder_ranking_rows: number;
  stock_top_circulating_snapshot_rows: number;
  stock_bond_holder_rows: number;
  stock_overall_rating_rows: number;
  stock_research_report_rows: number;
  stock_supervision_measure_rows: number;
  stock_finance_review_rows: number;
  stock_news_cache_rows: number;
  stock_f10_raw_row_count: number;
  stock_f10_raw_sections: StockF10RawSection[];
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
  latest_controller_report_date: string | null;
  latest_top_shareholder_report_date: string | null;
  latest_shareholder_change_date: string | null;
  latest_shareholder_plan_announcement_date: string | null;
  latest_institution_report_date: string | null;
  latest_institution_type_report_date: string | null;
  latest_profit_forecast_base_year: string | null;
  latest_profit_forecast_actual_year: string | null;
  latest_finance_diagnosis_report_date: string | null;
  latest_violation_filing_date: string | null;
  latest_guarantee_report_date: string | null;
  latest_northbound_metric_date: string | null;
  latest_allotment_date: string | null;
  latest_allotment_detail_date: string | null;
  latest_index_change_adjust_date: string | null;
  latest_top_circulating_report_date: string | null;
  latest_overall_rating_date: string | null;
  latest_research_report_date: string | null;
  latest_supervision_publish_date: string | null;
  latest_finance_review_date: string | null;
  latest_news_cache_date: string | null;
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
  shareholder_controllers: { latest: StockController | null; count: number };
  top_shareholders: { latest: StockTopShareholder | null; count: number };
  shareholder_changes: { latest: StockShareholderChange | null; count: number };
  shareholder_change_plans: { latest: StockShareholderChangePlan | null; count: number };
  institutions: { latest: StockInstitution | null; count: number };
  institution_types: { latest: StockInstitutionType | null; count: number };
  profit_forecasts: { latest: StockProfitForecast | null; count: number };
  profit_forecast_actuals: { latest: StockProfitForecastActual | null; count: number };
  finance_diagnoses: { latest: StockFinanceDiagnosis | null; count: number };
  violations: { latest: StockViolation | null; count: number };
  guarantees: { latest: StockGuarantee | null; count: number };
  northbound_holdings: { latest: StockNorthboundHolding | null; count: number };
  allotment_dates: { latest: StockAllotmentDate | null; count: number };
  allotment_details: { latest: StockAllotmentDetail | null; count: number };
  index_changes: { latest: StockIndexChange | null; count: number };
  shareholder_rankings: { latest: StockShareholderRanking | null; count: number };
  top_circulating_snapshots: { latest: StockTopCirculatingSnapshot | null; count: number };
  bond_holders: { latest: StockBondHolder | null; count: number };
  overall_ratings: { latest: StockOverallRating | null; count: number };
  research_reports: { latest: StockResearchReport | null; count: number };
  supervision_measures: { latest: StockSupervisionMeasure | null; count: number };
  finance_reviews: { latest: StockFinanceReview | null; count: number };
  news_cache: { latest: StockNewsCache | null; count: number };
  f10_raw: { count: number; sections: StockF10RawSection[] };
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

export function useStockControllers(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-shareholder-controllers", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockController[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/shareholder-controllers?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockTopShareholders(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-top-shareholders", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockTopShareholder[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/top-shareholders?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockShareholderChanges(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-shareholder-changes", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockShareholderChange[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/shareholder-changes?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockShareholderChangePlans(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-shareholder-change-plans", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockShareholderChangePlan[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/shareholder-change-plans?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockInstitutions(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-institutions", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockInstitution[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/institutions?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockInstitutionTypes(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-institution-types", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockInstitutionType[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/institution-types?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockProfitForecasts(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-profit-forecasts", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockProfitForecast[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/profit-forecasts?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockProfitForecastActuals(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-profit-forecast-actuals", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockProfitForecastActual[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/profit-forecast-actuals?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockFinanceDiagnoses(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-finance-diagnoses", code, limit],
    queryFn: () =>
      get<{
        code: string;
        items: StockFinanceDiagnosis[];
        limit: number;
        offset: number;
      }>(`/api/stocks/${code}/finance-diagnoses?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockViolations(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-violations", code, limit],
    queryFn: () =>
      get<StockPage<StockViolation>>(`/api/stocks/${code}/violations?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockGuarantees(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-guarantees", code, limit],
    queryFn: () =>
      get<StockPage<StockGuarantee>>(`/api/stocks/${code}/guarantees?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockNorthboundHoldings(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-northbound-holdings", code, limit],
    queryFn: () =>
      get<StockPage<StockNorthboundHolding>>(
        `/api/stocks/${code}/northbound-holdings?limit=${limit}&offset=0`,
      ),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockAllotmentDates(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-allotment-dates", code, limit],
    queryFn: () =>
      get<StockPage<StockAllotmentDate>>(
        `/api/stocks/${code}/allotment-dates?limit=${limit}&offset=0`,
      ),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockAllotmentDetails(code: string | null, limit = 2000) {
  return useQuery({
    queryKey: ["stock-allotment-details", code, limit],
    queryFn: () =>
      get<StockPage<StockAllotmentDetail>>(
        `/api/stocks/${code}/allotment-details?limit=${limit}&offset=0`,
      ),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockIndexChanges(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-index-changes", code, limit],
    queryFn: () =>
      get<StockPage<StockIndexChange>>(`/api/stocks/${code}/index-changes?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockShareholderRankings(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-shareholder-rankings", code, limit],
    queryFn: () =>
      get<StockPage<StockShareholderRanking>>(
        `/api/stocks/${code}/shareholder-rankings?limit=${limit}&offset=0`,
      ),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockTopCirculatingSnapshots(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-top-circulating-snapshots", code, limit],
    queryFn: () =>
      get<StockPage<StockTopCirculatingSnapshot>>(
        `/api/stocks/${code}/top-circulating-snapshots?limit=${limit}&offset=0`,
      ),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockBondHolders(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-bond-holders", code, limit],
    queryFn: () =>
      get<StockPage<StockBondHolder>>(`/api/stocks/${code}/bond-holders?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockOverallRatings(code: string | null, limit = 200) {
  return useQuery({
    queryKey: ["stock-overall-ratings", code, limit],
    queryFn: () =>
      get<StockPage<StockOverallRating>>(`/api/stocks/${code}/overall-ratings?limit=${limit}&offset=0`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockResearchReports(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-research-reports", code, limit],
    queryFn: () =>
      get<StockPage<StockResearchReport>>(
        `/api/stocks/${code}/research-reports?limit=${limit}&offset=0`,
      ),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockSupervisionMeasures(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-supervision-measures", code, limit],
    queryFn: () =>
      get<StockPage<StockSupervisionMeasure>>(
        `/api/stocks/${code}/supervision-measures?limit=${limit}&offset=0`,
      ),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockFinanceReviews(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-finance-reviews", code, limit],
    queryFn: () =>
      get<StockPage<StockFinanceReview>>(
        `/api/stocks/${code}/finance-reviews?limit=${limit}&offset=0`,
      ),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockNewsCache(
  code: string | null,
  kind: StockNewsCacheKind,
  limit = 200,
  from?: string,
  to?: string,
) {
  const params = new URLSearchParams({ limit: String(limit), offset: "0", kind });
  if (from) params.set("from", from);
  if (to) params.set("to", to);
  return useQuery({
    queryKey: ["stock-news-cache", code, kind, from ?? "", to ?? "", limit],
    queryFn: () =>
      get<StockPage<StockNewsCache>>(`/api/stocks/${code}/news-cache?${params.toString()}`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockDigest(code: string | null, section?: string | null, limit = 200) {
  const params = new URLSearchParams({ limit: String(limit), offset: "0" });
  if (section) params.set("section", section);
  const trimmedSection = section?.trim() ?? "";
  return useQuery({
    queryKey: ["stock-digest", code, trimmedSection, limit],
    queryFn: () =>
      get<{
        code: string;
        section: string | null;
        items: StockF10RawRow[];
        limit: number;
        offset: number;
        note: string;
      }>(`/api/stocks/${code}/digest?${params.toString()}`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export interface StockF10RawFilter {
  entry?: string;
  section?: string;
  query_key?: string;
}

export function useStockF10RawRows(
  code: string | null,
  filter: StockF10RawFilter = {},
  limit = 200,
) {
  const params = new URLSearchParams({ limit: String(limit), offset: "0" });
  if (filter.entry) params.set("entry", filter.entry);
  if (filter.section) params.set("section", filter.section);
  if (filter.query_key) params.set("query_key", filter.query_key);
  return useQuery({
    queryKey: [
      "stock-f10-raw",
      code,
      filter.entry ?? "",
      filter.section ?? "",
      filter.query_key ?? "",
      limit,
    ],
    queryFn: () =>
      get<StockPage<StockF10RawRow>>(`/api/stocks/${code}/f10/raw?${params.toString()}`),
    enabled: Boolean(code),
    staleTime: 15_000,
  });
}

export function useStockDetailBody(detailType: string | null, recordId: string | null) {
  return useQuery({
    queryKey: ["stock-f10-detail", detailType, recordId],
    queryFn: () =>
      get<StockDetailBody>(
        `/api/data/f10/detail?detail_type=${encodeURIComponent(detailType ?? "")}&record_id=${encodeURIComponent(recordId ?? "")}`,
      ),
    enabled: Boolean(detailType && recordId),
    staleTime: 30_000,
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

export interface StockRebuildCounts {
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
  controllers: number;
  top_shareholders: number;
  shareholder_changes: number;
  shareholder_change_plans: number;
  institution_summaries: number;
  institution_types: number;
  shareholder_rankings: number;
  top_circulating_snapshots: number;
  bond_holders: number;
  overall_ratings: number;
  profit_forecasts: number;
  profit_forecast_actuals: number;
  finance_diagnoses: number;
  violations: number;
  guarantees: number;
  northbound_holdings: number;
  allotment_dates: number;
  allotment_details: number;
  index_changes: number;
  research_reports: number;
  supervision_measures: number;
  finance_reviews: number;
  news_cache_items: number;
  detail_bodies: number;
  raw_rows: number;
  raw_only_sections: number;
  normalizer_version: string;
}

export interface StockRebuildResult {
  code: string;
  rebuilt: StockRebuildCounts;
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
        return response.json() as Promise<StockRebuildResult>;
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
        queryClient.invalidateQueries({ queryKey: ["stock-shareholder-controllers", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-top-shareholders", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-shareholder-changes", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-shareholder-change-plans", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-institutions", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-institution-types", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-profit-forecasts", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-profit-forecast-actuals", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-finance-diagnoses", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-violations", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-guarantees", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-northbound-holdings", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-allotment-dates", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-allotment-details", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-index-changes", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-shareholder-rankings", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-top-circulating-snapshots", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-bond-holders", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-overall-ratings", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-research-reports", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-supervision-measures", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-finance-reviews", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-news-cache", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-digest", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-f10-raw", code] }),
        queryClient.invalidateQueries({ queryKey: ["stock-f10-detail"] }),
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
