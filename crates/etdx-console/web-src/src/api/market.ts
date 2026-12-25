// 市场雷达：只读展示财联社情绪/板块、东方财富涨跌停池与同花顺人气榜。
// 控制台后端有短缓存与并发请求合并，客户端只按需查询当前页签，默认不做轮询。
import { useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";

export type MarketScalar = string | number | null;

export interface MarketLimitUpBoardRow {
  name: string;
  count: MarketScalar;
  continuous_rate: MarketScalar;
}

export interface MarketEmotion {
  source: string;
  market_degree: MarketScalar;
  shsz_balance: MarketScalar;
  shsz_balance_change_px: MarketScalar;
  preview_balance: MarketScalar;
  preview_balance_change_px: MarketScalar;
  up_ratio: MarketScalar;
  up_ratio_num: MarketScalar;
  up_open_num: MarketScalar;
  performance: MarketScalar;
  up_open_ratio: MarketScalar;
  profit_ratio: MarketScalar;
  up_down_dis: Record<string, MarketScalar>;
  limit_up_board: MarketLimitUpBoardRow[];
}

export interface MarketSectorHeatItem {
  plate_code: MarketScalar;
  plate_name: MarketScalar;
  rank: MarketScalar;
  cur_heat: MarketScalar;
  rank_change: MarketScalar;
  is_new: MarketScalar;
}

export interface MarketSectorHeat {
  source: string;
  items: MarketSectorHeatItem[];
}

export interface MarketRotationPlate {
  plate_code: MarketScalar;
  plate_name: MarketScalar;
  change: MarketScalar;
}

export interface MarketRotationDay {
  trade_date: MarketScalar;
  plates: MarketRotationPlate[];
}

export interface MarketSectorRotation {
  source: string;
  days: number;
  items: MarketRotationDay[];
}

export interface MarketLimitUpItem {
  date: string;
  stock_code: string;
  stock_name: string;
  market: string;
  price: MarketScalar;
  change_pct: MarketScalar;
  amount: MarketScalar;
  circ_market: MarketScalar;
  circ_share: MarketScalar;
  turnover_rate: MarketScalar;
  continuous: MarketScalar;
  first_zt_time: MarketScalar;
  last_zt_time: MarketScalar;
  main_inflow: MarketScalar;
  open_times: MarketScalar;
  sector: string;
  zt_days: MarketScalar;
  zt_count: MarketScalar;
}

export interface MarketLimitDownItem {
  date: string;
  stock_code: string;
  stock_name: string;
  market: string;
  price: MarketScalar;
  change_pct: MarketScalar;
  amount: MarketScalar;
  circ_market: MarketScalar;
  circ_share: MarketScalar;
  turnover_rate: MarketScalar;
  days: MarketScalar;
  last_dt_time: MarketScalar;
  seal_amount: MarketScalar;
  main_inflow: MarketScalar;
  sector: string;
}

export interface MarketYesterdayLimitUpItem {
  date: string;
  stock_code: string;
  stock_name: string;
  market: string;
  price: MarketScalar;
  zt_price: MarketScalar;
  change_pct: MarketScalar;
  amount: MarketScalar;
  circ_market: MarketScalar;
  turnover_rate: MarketScalar;
  amplitude: MarketScalar;
  open_ratio: MarketScalar;
  yesterday_time: MarketScalar;
  yesterday_cont: MarketScalar;
  sector: string;
  zt_days: MarketScalar;
  zt_count: MarketScalar;
}

export interface MarketPoolResponse<T> {
  source: string;
  date: string;
  items: T[];
}

export interface MarketHotRankItem {
  rank: number;
  code: string;
  name: string;
  price: MarketScalar;
  change_pct: MarketScalar;
  change_amt: MarketScalar;
  tag: Record<string, unknown>;
}

export interface MarketHotRank {
  source: string;
  quote_enriched: boolean;
  items: MarketHotRankItem[];
}

export interface MarketZtReasonItem {
  secu_code: string;
  secu_name: string;
  last_px: MarketScalar;
  change: MarketScalar;
  up_reason: string;
}

export interface MarketZtReasons {
  source: string;
  items: MarketZtReasonItem[];
}

export interface MarketUpstreamCooldown {
  upstream: string;
  remaining_ms: number;
}

export interface MarketStatus {
  min_interval_ms: number;
  jitter_percent: number;
  max_retries: number;
  retry_base_delay_ms: number;
  cooldown_ms: number;
  completed_requests: number;
  retries: number;
  consecutive_failures: number;
  cooldown_remaining_ms: number;
  global_cooldown_remaining_ms?: number;
  upstream_cooldowns?: MarketUpstreamCooldown[];
  last_success_at: number | null;
  last_error_at: number | null;
  last_error: string | null;
  cache_entries: number;
  cache_hits: number;
  cache_misses: number;
  cache_coalesced: number;
}

const STALE_MS = 30_000;

function dateQuery(date: string): string {
  const trimmed = date.trim();
  return trimmed ? `?date=${encodeURIComponent(trimmed)}` : "";
}

export function useMarketEmotion(enabled = true) {
  return useQuery({
    queryKey: ["market", "emotion"],
    queryFn: () => get<MarketEmotion>("/api/market/emotion"),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketSectorHeat(enabled = true) {
  return useQuery({
    queryKey: ["market", "sector-heat"],
    queryFn: () => get<MarketSectorHeat>("/api/market/sector-heat"),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketSectorRotation(days: number, enabled = true) {
  return useQuery({
    queryKey: ["market", "sector-rotation", days],
    queryFn: () => get<MarketSectorRotation>(`/api/market/sector-rotation?days=${days}`),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketLimitUp(date: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "limit-up", date],
    queryFn: () =>
      get<MarketPoolResponse<MarketLimitUpItem>>(`/api/market/limit-up${dateQuery(date)}`),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketLimitDown(date: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "limit-down", date],
    queryFn: () =>
      get<MarketPoolResponse<MarketLimitDownItem>>(`/api/market/limit-down${dateQuery(date)}`),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketYesterdayLimitUp(date: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "yesterday-limit-up", date],
    queryFn: () =>
      get<MarketPoolResponse<MarketYesterdayLimitUpItem>>(
        `/api/market/yesterday-limit-up${dateQuery(date)}`,
      ),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketHotRank(limit: number, enabled = true) {
  return useQuery({
    queryKey: ["market", "hot-rank", limit],
    queryFn: () => get<MarketHotRank>(`/api/market/hot-rank?limit=${limit}`),
    enabled,
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  });
}

export function useMarketZtReasons(enabled = true) {
  return useQuery({
    queryKey: ["market", "zt-reasons"],
    queryFn: () => get<MarketZtReasons>("/api/market/zt-reasons"),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketStatus(enabled = true) {
  return useQuery({
    queryKey: ["market", "status"],
    queryFn: () => get<MarketStatus>("/api/market/status"),
    enabled,
    staleTime: 10_000,
    refetchOnWindowFocus: false,
  });
}

export function shanghaiDate(daysOffset = 0): string {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: "Asia/Shanghai",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).formatToParts(new Date());
  const pick = (type: string) => Number(parts.find((part) => part.type === type)?.value ?? 0);
  const date = new Date(Date.UTC(pick("year"), pick("month") - 1, pick("day") + daysOffset));
  return date.toISOString().slice(0, 10);
}

function queryString(params: Record<string, string | number | boolean | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value !== "") search.set(key, String(value));
  }
  const text = search.toString();
  return text ? `?${text}` : "";
}

export interface MarketKphEmotion {
  source: string;
  date: string;
  realtime: boolean;
  zt: MarketScalar;
  dt: MarketScalar;
  sjzt: MarketScalar;
  sjdt: MarketScalar;
  stzt: MarketScalar;
  stdt: MarketScalar;
  rise_num: MarketScalar;
  fall_num: MarketScalar;
  sign: MarketScalar;
  flat: MarketScalar;
  rise_dist: Record<string, MarketScalar>;
  fall_dist: Record<string, MarketScalar>;
  szln: MarketScalar;
  qscln: MarketScalar;
  s_zrcs: MarketScalar;
  q_zrcs: MarketScalar;
}

export interface MarketKphSectorItem {
  plate_id: MarketScalar;
  plate_name: MarketScalar;
  amount: MarketScalar;
  change_pct: MarketScalar;
  amplitude: MarketScalar;
  net_inflow: MarketScalar;
  net_inflow_5d: MarketScalar;
  buy_amount: MarketScalar;
  sell_amount: MarketScalar;
  turnover_rate: MarketScalar;
  market_cap: MarketScalar;
  avg_change: MarketScalar;
  stock_count: MarketScalar;
  change_pct2: MarketScalar;
}

export interface MarketKphSectorRanking {
  source: string;
  date: string;
  realtime: boolean;
  zs_type: string;
  items: MarketKphSectorItem[];
  truncated: boolean;
}

export interface MarketKphSectorStock {
  code: MarketScalar;
  name: MarketScalar;
  tags: MarketScalar;
  price: MarketScalar;
  change_pct: MarketScalar;
  amount: MarketScalar;
  turnover_rate: MarketScalar;
  float_amount: MarketScalar;
  main_buy: MarketScalar;
  main_sell: MarketScalar;
  main_net: MarketScalar;
  buy_ratio: MarketScalar;
  sell_ratio: MarketScalar;
  net_ratio: MarketScalar;
  limit_tag: MarketScalar;
  rank_tag: MarketScalar;
  recent_chg: MarketScalar;
  limit_count: MarketScalar;
  chg_1d: MarketScalar;
  chg_5d: MarketScalar;
  chg_20d: MarketScalar;
}

export interface MarketKphSectorStocks {
  source: string;
  date: string;
  plate_id: string;
  items: MarketKphSectorStock[];
  truncated: boolean;
}

export interface MarketKphLimitItem {
  code: MarketScalar;
  name: MarketScalar;
  limit_time: MarketScalar;
  open_time: MarketScalar;
  seal_amount: MarketScalar;
  limit_tag?: MarketScalar;
  limit_count?: MarketScalar;
  themes: MarketScalar;
  net_inflow: MarketScalar;
  turnover: MarketScalar;
  turnover_rate: MarketScalar;
  market_cap: MarketScalar;
  reason?: MarketScalar;
  seal_money: MarketScalar;
  industry_id: MarketScalar;
  industry_zt?: MarketScalar;
}

export interface MarketKphLimitHistory {
  source: string;
  date: string;
  kind: string;
  items: MarketKphLimitItem[];
  truncated: boolean;
}

export interface MarketKphLadderItem {
  code: MarketScalar;
  name: MarketScalar;
  continuous: MarketScalar;
  limit_time_seconds: MarketScalar;
  sector_code: MarketScalar;
  sector_name: MarketScalar;
  big_order_seal: MarketScalar;
  popularity: MarketScalar;
  sector_limit_up_count: MarketScalar;
  turnover: MarketScalar;
  sector_turnover: MarketScalar;
}

export interface MarketKphLadder {
  source: string;
  date: string;
  realtime: boolean;
  items: MarketKphLadderItem[];
}

export interface MarketStockRef {
  code: MarketScalar;
  name: MarketScalar;
}

export interface MarketKphReviewItem {
  time_min: MarketScalar;
  tag_id: MarketScalar;
  tag_name: MarketScalar;
  tag_shuxing: MarketScalar;
  sector_code: MarketScalar;
  sector_name: MarketScalar;
  detail: MarketScalar;
  stocks: MarketStockRef[];
}

export interface MarketKphReview {
  source: string;
  date: string;
  realtime: boolean;
  st: number;
  page: number;
  items: MarketKphReviewItem[];
}

export interface MarketKphResumptionStock extends MarketStockRef {
  continuous_desc: MarketScalar;
  continuous_count: MarketScalar;
  concept: MarketScalar;
  reason_tag: MarketScalar;
  reason_detail: MarketScalar;
}

export interface MarketKphResumptionGroup {
  sector_code: MarketScalar;
  sector_name: MarketScalar;
  stocks: MarketKphResumptionStock[];
}

export interface MarketKphResumption {
  source: string;
  date: string;
  st: number;
  page: number;
  nums: Record<string, unknown>;
  items: MarketKphResumptionGroup[];
}

export interface MarketClsWindItem {
  plate_code: MarketScalar;
  plate_name: MarketScalar;
  catalyst: MarketScalar;
}

export interface MarketClsWind {
  source: string;
  items: MarketClsWindItem[];
}

export interface MarketClsWindStock {
  secu_code: MarketScalar;
  secu_name: MarketScalar;
  last_px: MarketScalar;
  change: MarketScalar;
  continuous: MarketScalar;
}

export interface MarketClsWindStocks {
  source: string;
  plate_code: string;
  items: MarketClsWindStock[];
}

export interface MarketClsMainline {
  source: string;
  data: Record<string, unknown>;
}

export interface MarketEmChangeItem {
  stock_code: string;
  stock_name: string;
  market: MarketScalar;
  time: MarketScalar;
  change_pct: MarketScalar;
  change_type: string;
  change_type_name: string;
}

export interface MarketEmChanges {
  source: string;
  change_type: string;
  change_type_name: string;
  items: MarketEmChangeItem[];
  truncated: boolean;
}

export interface MarketEmChangeDetailItem {
  time: MarketScalar;
  type: MarketScalar;
  type_name: string;
  price: MarketScalar;
  change_pct: MarketScalar;
  volume: MarketScalar;
}

export interface MarketEmChangeDetail {
  source: string;
  date: string;
  code: string;
  market: string;
  items: MarketEmChangeDetailItem[];
}

export function useMarketKphEmotion(date: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "emotion-kph", date],
    queryFn: () => get<MarketKphEmotion>(`/api/market/emotion-kph${queryString({ date })}`),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketKphSectorRanking(
  date: string,
  zsType: string,
  limit: number,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "kph-sector-ranking", date, zsType, limit],
    queryFn: () =>
      get<MarketKphSectorRanking>(
        `/api/market/kph/sector-ranking${queryString({ date, zs_type: zsType, limit })}`,
      ),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketKphSectorStocks(
  plateId: string,
  date: string,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "kph-sector-stocks", plateId, date],
    queryFn: () =>
      get<MarketKphSectorStocks>(
        `/api/market/kph/sector-stocks${queryString({ plate_id: plateId, date })}`,
      ),
    enabled: enabled && Boolean(plateId) && Boolean(date),
    staleTime: 300_000,
    refetchOnWindowFocus: false,
  });
}

export function useMarketKphLimitHistory(
  date: string,
  kind: string,
  limit: number,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "kph-limit-history", date, kind, limit],
    queryFn: () =>
      get<MarketKphLimitHistory>(
        `/api/market/kph/limit-history${queryString({ date, kind, limit })}`,
      ),
    enabled: enabled && Boolean(date),
    staleTime: 300_000,
    refetchOnWindowFocus: false,
  });
}

export function useMarketKphLimitLadder(date: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "kph-limit-ladder", date],
    queryFn: () =>
      get<MarketKphLadder>(`/api/market/kph/limit-ladder${queryString({ date })}`),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketKphMarketReview(
  date: string,
  st: number,
  page: number,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "kph-market-review", date, st, page],
    queryFn: () =>
      get<MarketKphReview>(
        `/api/market/kph/market-review${queryString({ date, st, page })}`,
      ),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketKphLimitResumption(
  date: string,
  st: number,
  page: number,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "kph-limit-resumption", date, st, page],
    queryFn: () =>
      get<MarketKphResumption>(
        `/api/market/kph/limit-resumption${queryString({ date, st, page })}`,
      ),
    enabled: enabled && Boolean(date),
    staleTime: 300_000,
    refetchOnWindowFocus: false,
  });
}

export function useMarketClsWind(enabled = true) {
  return useQuery({
    queryKey: ["market", "cls-wind"],
    queryFn: () => get<MarketClsWind>("/api/market/cls/wind"),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketClsWindStocks(plateCode: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "cls-wind-stocks", plateCode],
    queryFn: () =>
      get<MarketClsWindStocks>(
        `/api/market/cls/wind-stocks${queryString({ plate_code: plateCode })}`,
      ),
    enabled: enabled && Boolean(plateCode),
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketClsMainline(enabled = true) {
  return useQuery({
    queryKey: ["market", "cls-mainline"],
    queryFn: () => get<MarketClsMainline>("/api/market/cls/mainline"),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketEmChanges(
  changeType: string,
  filterSt: boolean,
  limit: number,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "em-changes", changeType, filterSt, limit],
    queryFn: () =>
      get<MarketEmChanges>(
        `/api/market/changes${queryString({
          change_type: changeType,
          filter_st: filterSt,
          limit,
        })}`,
      ),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketEmChangeDetail(
  code: string,
  market: string,
  date: string,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "em-change-detail", code, market, date],
    queryFn: () =>
      get<MarketEmChangeDetail>(
        `/api/market/changes/detail${queryString({ code, market, date })}`,
      ),
    enabled: enabled && Boolean(code) && Boolean(market),
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  });
}

export interface MarketEmIndexItem {
  name: string;
  code: string;
  price: MarketScalar;
  change_pct: MarketScalar;
  change_amt: MarketScalar;
  volume: MarketScalar;
  amount: MarketScalar;
  high: MarketScalar;
  low: MarketScalar;
  open: MarketScalar;
  pre_close: MarketScalar;
}

export interface MarketEmIndexQuotes {
  source: string;
  all: boolean;
  items: MarketEmIndexItem[];
}

export interface MarketEmSectorItem {
  sector_code: string;
  sector_name: string;
  price: MarketScalar;
  change_pct: MarketScalar;
  change_amt: MarketScalar;
  volume: MarketScalar;
  amount: MarketScalar;
  amplitude: MarketScalar;
  turnover_rate: MarketScalar;
  total_market: MarketScalar;
  main_inflow: MarketScalar;
  lead_stock_name: string;
  lead_stock_code: string;
  lead_stock_chg: MarketScalar;
  up_count: MarketScalar;
  down_count: MarketScalar;
  top_drop_name: string;
  top_drop_code: string;
}

export interface MarketEmSectors {
  source: string;
  sector_type: string;
  items: MarketEmSectorItem[];
  truncated: boolean;
}

export interface MarketEmSectorStock {
  stock_code: string;
  stock_name: string;
}

export interface MarketEmSectorStocks {
  source: string;
  sector_code: string;
  items: MarketEmSectorStock[];
  truncated: boolean;
}

export interface MarketEmStockBelong {
  stock_code: string;
  stock_name: string;
  sector_name: string;
}

export interface MarketEmStockBelongs {
  source: string;
  items: MarketEmStockBelong[];
}

export interface MarketClsSectorIndustryItem {
  secu_name: MarketScalar;
  secu_code: MarketScalar;
  change: MarketScalar;
  main_fund_diff: MarketScalar;
  limit_up: MarketScalar;
  limit_down: MarketScalar;
  limit_up_num: MarketScalar;
  limit_down_num: MarketScalar;
  trade_status: MarketScalar;
  first_stock: Record<string, unknown>;
}

export interface MarketClsSectorIndustry {
  source: string;
  items: MarketClsSectorIndustryItem[];
}

export interface MarketClsKlineItem {
  date: MarketScalar;
  open: MarketScalar;
  close: MarketScalar;
  high: MarketScalar;
  low: MarketScalar;
  volume: MarketScalar;
  amount: MarketScalar;
  change: MarketScalar;
  change_rate: MarketScalar;
}

export interface MarketClsKline {
  source: string;
  stock_code: string;
  kline_type: string;
  limit: number;
  offset: number;
  items: MarketClsKlineItem[];
}

export interface MarketClsTimelineItem {
  date: MarketScalar;
  minute: MarketScalar;
  last_px: MarketScalar;
  business_balance: MarketScalar;
  business_amount: MarketScalar;
  open_px: MarketScalar;
  preclose_px: MarketScalar;
  av_px: MarketScalar;
}

export interface MarketClsTimeline {
  source: string;
  stock_code: string;
  items: MarketClsTimelineItem[];
}

export interface MarketWencai {
  source: string;
  query: string;
  page: number;
  perpage: number;
  title: unknown[];
  items: unknown[];
}

export function useMarketEmIndexQuotes(all: boolean, enabled = true) {
  return useQuery({
    queryKey: ["market", "em-index-quotes", all],
    queryFn: () =>
      get<MarketEmIndexQuotes>(`/api/market/em/index-quotes${queryString({ all })}`),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketEmSectors(sectorType: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "em-sectors", sectorType],
    queryFn: () =>
      get<MarketEmSectors>(`/api/market/em/sectors${queryString({ sector_type: sectorType })}`),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketEmSectorStocks(sectorCode: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "em-sector-stocks", sectorCode],
    queryFn: () =>
      get<MarketEmSectorStocks>(
        `/api/market/em/sector-stocks${queryString({ sector_code: sectorCode })}`,
      ),
    enabled: enabled && Boolean(sectorCode),
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  });
}

export function useMarketEmStockBelongs(codes: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "em-stock-belongs", codes],
    queryFn: () =>
      get<MarketEmStockBelongs>(`/api/market/em/stock-belongs${queryString({ codes })}`),
    enabled: enabled && Boolean(codes),
    staleTime: 300_000,
    refetchOnWindowFocus: false,
  });
}

export function useMarketClsSectorIndustry(enabled = true) {
  return useQuery({
    queryKey: ["market", "cls-sector-industry"],
    queryFn: () => get<MarketClsSectorIndustry>("/api/market/cls/sector-industry"),
    enabled,
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketClsStockKline(
  stockCode: string,
  klineType: string,
  limit: number,
  offset: number,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "cls-stock-kline", stockCode, klineType, limit, offset],
    queryFn: () =>
      get<MarketClsKline>(
        `/api/market/cls/stock-kline${queryString({
          stock_code: stockCode,
          kline_type: klineType,
          limit,
          offset,
        })}`,
      ),
    enabled: enabled && Boolean(stockCode),
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  });
}

export function useMarketClsStockTimeline(stockCode: string, enabled = true) {
  return useQuery({
    queryKey: ["market", "cls-stock-timeline", stockCode],
    queryFn: () =>
      get<MarketClsTimeline>(
        `/api/market/cls/stock-timeline${queryString({ stock_code: stockCode })}`,
      ),
    enabled: enabled && Boolean(stockCode),
    staleTime: STALE_MS,
    refetchOnWindowFocus: false,
  });
}

export function useMarketWencai(
  query: string,
  page: number,
  perpage: number,
  enabled = true,
) {
  return useQuery({
    queryKey: ["market", "wencai", query, page, perpage],
    queryFn: () =>
      get<MarketWencai>(
        `/api/market/wencai${queryString({ query, page, perpage })}`,
      ),
    enabled: enabled && Boolean(query),
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  });
}
