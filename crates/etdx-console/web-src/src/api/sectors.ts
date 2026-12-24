// 板块中心：只读本地板块目录/快照/资金流，显式动作才访问上游。
// 所有读取默认不自动刷新、不轮询；手动刷新与查询东财板块受后端 5 秒串行限流。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { del, delWithBody, get, post } from "@/lib/api-client";

export type SectorNamespace = "tdx" | "em" | "kph" | string;
export type SectorFlowScope = "sector" | "member";
export type SectorChartMetric = "index_value" | "change_pct" | null;
export type SectorSort = "watched" | "name" | "date" | "change_pct" | "main_net";

export interface SectorSeriesPoint {
  trade_date: string;
  source: string;
  index_value: number | null;
  change_pct: number | null;
  change_pct_unit: string;
  turnover_amount: number | null;
  amount_unit: string;
  up_count: number | null;
  down_count: number | null;
  member_count: number | null;
}

export interface SectorFlowPoint {
  trade_date: string;
  source: string;
  stock_code: string;
  main_net: number | null;
  main_net_ratio: number | null;
  amount_unit: string;
  ratio_unit: string;
}

export interface SectorOverviewItem {
  sector_id: string;
  namespace: SectorNamespace;
  sector_code: string;
  sector_name: string;
  category: string | null;
  level: number | null;
  member_count: number | null;
  watched: boolean;
  aliases: string[];
  series_source: string | null;
  chart_metric: SectorChartMetric;
  latest: SectorSeriesPoint | null;
  seven_day: SectorSeriesPoint[];
  flow_source: string | null;
  flow_latest: SectorFlowPoint | null;
  stale: boolean;
  status: "ok" | "stale" | "empty" | string;
  fetched_at: string | null;
  mixed_source: boolean;
  sources: string[];
  warnings: string[];
}

export interface SectorOverviewResponse {
  as_of: string;
  days: number;
  items: SectorOverviewItem[];
  total: number;
  limit: number;
  offset: number;
  degraded: boolean;
  warnings: string[];
}

export interface SectorCatalogItem {
  sector_id: string;
  namespace: SectorNamespace;
  sector_code: string;
  sector_name: string;
  category: string | null;
  level: number | null;
  parent_id: string | null;
  member_count: number | null;
  aliases: string[];
  watched: boolean;
  note: string | null;
  latest_trade_date: string | null;
  fetched_at: string | null;
}

export interface SectorCatalogResponse {
  items: SectorCatalogItem[];
  total: number;
  limit: number;
  offset: number;
  degraded: boolean;
  warnings: string[];
}

export interface SectorAlias {
  alias: string;
  alias_key: string;
  note: string | null;
  created_at: string;
  updated_at: string;
}

export interface SectorDetailResponse {
  sector: SectorCatalogItem;
  watch: { watched: boolean; note: string | null } | null;
  aliases: SectorAlias[];
  series_source: string | null;
  latest: SectorSeriesPoint | null;
  chart_metric: SectorChartMetric;
  seven_day: SectorSeriesPoint[];
  flow_source: string | null;
  flow_latest: SectorFlowPoint | null;
  meta: {
    amount_unit: string;
    change_pct_unit: string;
    ratio_unit: string;
    stale: boolean;
    sources: string[];
    mixed_source: boolean;
    warnings: string[];
  };
}

export interface SectorMember {
  stock_code: string;
  stock_name: string | null;
  exchange: string | null;
  weight: number | null;
  in_date: string | null;
  source: string;
  fetched_at: string;
}

export interface SectorMembersResponse {
  sector_id: string;
  sector_name: string;
  items: SectorMember[];
  total: number;
  limit: number;
  offset: number;
  stale: boolean;
  degraded: boolean;
  warnings: string[];
}

export interface SectorSnapshot {
  trade_date: string;
  source: string;
  index_value: number | null;
  change_pct: number | null;
  change_pct_unit: string;
  turnover_amount: number | null;
  amount_unit: string;
  turnover_rate: number | null;
  amplitude: number | null;
  up_count: number | null;
  down_count: number | null;
  member_count: number | null;
  lead_stock_code: string | null;
  lead_stock_name: string | null;
  lead_stock_change_pct: number | null;
  fetched_at: string;
  raw_json?: string | null;
}

export interface SectorSnapshotsResponse {
  sector_id: string;
  from: string | null;
  to: string | null;
  as_of: string;
  items: SectorSnapshot[];
  degraded: boolean;
  warnings: string[];
}

export interface SectorFlowRow {
  trade_date: string;
  source: string;
  stock_code: string;
  main_net: number | null;
  main_net_ratio: number | null;
  super_large_net: number | null;
  large_net: number | null;
  medium_net: number | null;
  small_net: number | null;
  main_buy_net: number | null;
  amount_unit: string;
  ratio_unit: string;
  extra: Record<string, unknown> | null;
  fetched_at: string;
  raw_json?: string | null;
  extra_json?: string | null;
}

export interface SectorFlowsResponse {
  sector_id: string;
  scope: SectorFlowScope;
  from: string | null;
  to: string | null;
  flow_source: string | null;
  items: SectorFlowRow[];
  unit_note: string;
  degraded: boolean;
  warnings: string[];
}

export interface SectorNewsItem {
  id: number;
  source: string;
  kind: string;
  title: string;
  summary: string | null;
  published_at: string | null;
  url: string | null;
  news_category: string | null;
  stocks: { code: string; name: string | null; change_percent: number | null }[];
  matched_by: string;
}

export interface SectorNewsResponse {
  sector_id: string;
  keywords: string[];
  items: SectorNewsItem[];
  total: number;
  limit: number;
  offset: number;
  degraded: boolean;
  warnings: string[];
}

export interface SectorWatchItem {
  sector_id: string;
  sector_code: string | null;
  sector_name: string | null;
  category: string | null;
  note: string | null;
  created_at: string;
  updated_at: string;
  latest_trade_date: string | null;
}

export interface SectorStatusResponse {
  min_interval_ms: number;
  jitter_percent: number;
  max_retries: number;
  retry_base_delay_ms: number;
  cooldown_ms: number;
  timeout_ms: number;
  operation_budget_ms: number;
  requests_started: number;
  completed_requests: number;
  retries: number;
  consecutive_failures: number;
  cooldown_remaining_ms: number;
  last_success_at: number | null;
  last_error_at: number | null;
  last_error: string | null;
  cache_entries: number;
  cache_hits: number;
  cache_misses: number;
  cache_coalesced: number;
  counts: {
    catalog: number;
    members: number;
    snapshots: number;
    flows: number;
    watchlist: number;
    aliases: number;
  };
  last_snapshot_at: number | null;
  last_flow_at: number | null;
  sources: Record<string, string>;
}

export type SectorRefreshKind =
  | "catalog"
  | "members"
  | "snapshot"
  | "flow"
  | "member_flow"
  | "stock_belongs";

export interface SectorRefreshRequest {
  kind: SectorRefreshKind;
  sector_id?: string;
  source?: string;
  code?: string;
  date?: string | null;
  from?: string | null;
  to?: string | null;
  sector_type?: string;
  arg?: string;
  zs_type?: string;
}

export interface SectorRefreshResponse {
  ok: boolean;
  kind: string;
  sector_id: string | null;
  source: string;
  code?: string;
  items?: { sector_id: string | null; sector_name: string; matched?: boolean }[];
  upserted: { catalog: number; members: number; snapshots: number; flows: number };
  degraded: boolean;
  warnings: string[];
  diagnostics: Record<string, unknown>;
}

export interface SectorTaskRequest {
  kind: "catalog" | "members" | "snapshot" | "flow" | "member_flow";
  source?: string;
  sector_ids?: string[];
  codes?: string[];
  date?: string | null;
  from?: string | null;
  to?: string | null;
  sector_type?: string;
  arg?: string;
  categories?: string[];
  schedule_kind?: string;
  schedule_expr?: string | null;
  enabled?: boolean;
  mode?: string;
  max_records?: number;
  name?: string;
}

export interface SectorTaskResponse {
  id: number;
  name: string;
  dataset: string;
  method: string;
  params: Record<string, unknown>;
  enabled: boolean;
  schedule_kind: string;
  schedule_expr: string | null;
  mode: string;
  max_records: number | null;
  created: boolean;
}

export interface StockSectorItem {
  sector_id: string | null;
  sector_code: string | null;
  sector_name: string;
  category: string | null;
  namespace: SectorNamespace;
  as_of: string | null;
  matched?: boolean;
}

export interface StockSectorsResponse {
  code: string;
  items: StockSectorItem[];
  source: "local" | "live" | "merged" | "empty" | string;
  degraded: boolean;
  warnings: string[];
}

export interface SectorOverviewParams {
  days: number;
  category?: string;
  q?: string;
  watched?: boolean;
  sort?: SectorSort;
  limit?: number;
  offset?: number;
  source?: string;
  as_of?: string;
}

function overviewQuery(params: SectorOverviewParams): string {
  const search = new URLSearchParams();
  search.set("days", String(params.days));
  if (params.category?.trim()) search.set("category", params.category.trim());
  if (params.q?.trim()) search.set("q", params.q.trim());
  if (params.watched) search.set("watched", "true");
  if (params.sort) search.set("sort", params.sort);
  if (params.limit !== undefined) search.set("limit", String(params.limit));
  if (params.offset !== undefined) search.set("offset", String(params.offset));
  if (params.source?.trim()) search.set("source", params.source.trim());
  if (params.as_of?.trim()) search.set("as_of", params.as_of.trim());
  return search.toString();
}

function sectorPath(sectorId: string): string {
  return encodeURIComponent(sectorId);
}

const READ_DEFAULTS = {
  retry: false,
  refetchOnWindowFocus: false,
} as const;

export function useSectorOverview(params: SectorOverviewParams, enabled = true) {
  return useQuery({
    queryKey: [
      "sectors",
      "overview",
      params.days,
      params.category ?? "",
      params.q ?? "",
      params.watched ?? false,
      params.sort ?? "watched",
      params.limit ?? 50,
      params.offset ?? 0,
      params.source ?? "",
      params.as_of ?? "",
    ],
    queryFn: () =>
      get<SectorOverviewResponse>(`/api/sectors/overview?${overviewQuery(params)}`),
    enabled,
    staleTime: 20_000,
    ...READ_DEFAULTS,
  });
}

export function useSectorStatus(enabled = true) {
  return useQuery({
    queryKey: ["sectors", "status"],
    queryFn: () => get<SectorStatusResponse>("/api/sectors/status"),
    enabled,
    staleTime: 10_000,
    ...READ_DEFAULTS,
  });
}

export function useSectorDetail(sectorId: string | null, days = 7) {
  return useQuery({
    queryKey: ["sectors", "detail", sectorId ?? "", days],
    queryFn: () =>
      get<SectorDetailResponse>(
        `/api/sectors/${sectorPath(sectorId ?? "")}?days=${days}`,
      ),
    enabled: Boolean(sectorId),
    staleTime: 20_000,
    ...READ_DEFAULTS,
  });
}

export function useSectorMembers(
  sectorId: string | null,
  params: { q?: string; source?: string; limit?: number; offset?: number } = {},
  enabled = true,
) {
  const search = new URLSearchParams();
  if (params.q?.trim()) search.set("q", params.q.trim());
  if (params.source?.trim()) search.set("source", params.source.trim());
  if (params.limit !== undefined) search.set("limit", String(params.limit));
  if (params.offset !== undefined) search.set("offset", String(params.offset));
  const query = search.toString();
  return useQuery({
    queryKey: [
      "sectors",
      "members",
      sectorId ?? "",
      params.q ?? "",
      params.source ?? "",
      params.limit ?? 100,
      params.offset ?? 0,
    ],
    queryFn: () =>
      get<SectorMembersResponse>(
        `/api/sectors/${sectorPath(sectorId ?? "")}/members${query ? `?${query}` : ""}`,
      ),
    enabled: enabled && Boolean(sectorId),
    staleTime: 20_000,
    ...READ_DEFAULTS,
  });
}

export function useSectorSnapshots(
  sectorId: string | null,
  params: {
    days?: number;
    from?: string;
    to?: string;
    source?: string;
    limit?: number;
    offset?: number;
  } = {},
) {
  const search = new URLSearchParams();
  if (params.days !== undefined) search.set("days", String(params.days));
  if (params.from?.trim()) search.set("from", params.from.trim());
  if (params.to?.trim()) search.set("to", params.to.trim());
  if (params.source?.trim()) search.set("source", params.source.trim());
  if (params.limit !== undefined) search.set("limit", String(params.limit));
  if (params.offset !== undefined) search.set("offset", String(params.offset));
  const query = search.toString();
  return useQuery({
    queryKey: [
      "sectors",
      "snapshots",
      sectorId ?? "",
      params.days ?? 7,
      params.from ?? "",
      params.to ?? "",
      params.source ?? "",
      params.limit ?? 100,
      params.offset ?? 0,
    ],
    queryFn: () =>
      get<SectorSnapshotsResponse>(
        `/api/sectors/${sectorPath(sectorId ?? "")}/snapshots${query ? `?${query}` : ""}`,
      ),
    enabled: Boolean(sectorId),
    staleTime: 20_000,
    ...READ_DEFAULTS,
  });
}

export function useSectorFlows(
  sectorId: string | null,
  scope: SectorFlowScope = "sector",
  days = 7,
  enabled = true,
) {
  return useQuery({
    queryKey: ["sectors", "flows", sectorId ?? "", scope, days],
    queryFn: () =>
      get<SectorFlowsResponse>(
        `/api/sectors/${sectorPath(sectorId ?? "")}/flows?scope=${scope}&days=${days}`,
      ),
    enabled: enabled && Boolean(sectorId),
    staleTime: 20_000,
    ...READ_DEFAULTS,
  });
}

export function useSectorNews(
  sectorId: string | null,
  params: { from?: string; to?: string; limit?: number; offset?: number; keyword?: string } = {},
  enabled = true,
) {
  const search = new URLSearchParams();
  if (params.from?.trim()) search.set("from", params.from.trim());
  if (params.to?.trim()) search.set("to", params.to.trim());
  if (params.limit !== undefined) search.set("limit", String(params.limit));
  if (params.offset !== undefined) search.set("offset", String(params.offset));
  if (params.keyword?.trim()) search.set("keyword", params.keyword.trim());
  const query = search.toString();
  return useQuery({
    queryKey: [
      "sectors",
      "news",
      sectorId ?? "",
      params.from ?? "",
      params.to ?? "",
      params.limit ?? 20,
      params.offset ?? 0,
      params.keyword ?? "",
    ],
    queryFn: () =>
      get<SectorNewsResponse>(
        `/api/sectors/${sectorPath(sectorId ?? "")}/news${query ? `?${query}` : ""}`,
      ),
    enabled: enabled && Boolean(sectorId),
    staleTime: 30_000,
    ...READ_DEFAULTS,
  });
}

export function useSectorWatchlist() {
  return useQuery({
    queryKey: ["sectors", "watchlist"],
    queryFn: () => get<{ items: SectorWatchItem[] }>("/api/sectors/watchlist"),
    staleTime: 20_000,
    ...READ_DEFAULTS,
  });
}

export function useSectorAliases(sectorId: string | null) {
  return useQuery({
    queryKey: ["sectors", "aliases", sectorId ?? ""],
    queryFn: () =>
      get<{ sector_id: string; items: SectorAlias[] }>(
        `/api/sectors/${sectorPath(sectorId ?? "")}/aliases`,
      ),
    enabled: Boolean(sectorId),
    staleTime: 20_000,
    ...READ_DEFAULTS,
  });
}

function invalidateSectorQueries(queryClient: ReturnType<typeof useQueryClient>) {
  void queryClient.invalidateQueries({ queryKey: ["sectors"] });
}

export function useAddSectorWatch() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: { sector_id: string; note?: string }) =>
      post<{
        sector_id: string;
        note: string | null;
        created_at: string;
        updated_at: string;
        created: boolean;
      }>("/api/sectors/watchlist", request),
    onSuccess: () => invalidateSectorQueries(queryClient),
    retry: false,
  });
}

export function useRemoveSectorWatch() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (sectorId: string) =>
      del<{ sector_id: string; removed: boolean }>(
        `/api/sectors/watchlist/${sectorPath(sectorId)}`,
      ),
    onSuccess: () => invalidateSectorQueries(queryClient),
    retry: false,
  });
}

export function useAddSectorAlias() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: { sectorId: string; alias: string; note?: string }) =>
      post<SectorAlias & { sector_id: string; created: boolean }>(
        `/api/sectors/${sectorPath(request.sectorId)}/aliases`,
        { alias: request.alias, note: request.note },
      ),
    onSuccess: () => invalidateSectorQueries(queryClient),
    retry: false,
  });
}

export function useRemoveSectorAlias() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: { sectorId: string; alias: string }) =>
      delWithBody<{
        sector_id: string;
        alias: string;
        alias_key: string;
        removed: boolean;
      }>(`/api/sectors/${sectorPath(request.sectorId)}/aliases`, { alias: request.alias }),
    onSuccess: () => invalidateSectorQueries(queryClient),
    retry: false,
  });
}

export function useSectorRefresh() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: SectorRefreshRequest) => {
      if (request.kind === "stock_belongs" || !request.sector_id) {
        return post<SectorRefreshResponse>("/api/sectors/refresh", request);
      }
      return post<SectorRefreshResponse>(
        `/api/sectors/${sectorPath(request.sector_id)}/refresh`,
        request,
      );
    },
    onSuccess: () => {
      invalidateSectorQueries(queryClient);
      void queryClient.invalidateQueries({ queryKey: ["tasks"] });
    },
    retry: false,
  });
}

export function useCreateSectorTask() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: SectorTaskRequest) =>
      post<SectorTaskResponse>("/api/sectors/tasks", request),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tasks"] });
      invalidateSectorQueries(queryClient);
    },
    retry: false,
  });
}

export function useStockSectors(code: string | null, refresh = false, enabled = true) {
  return useQuery({
    queryKey: ["sectors", "stock", code ?? "", refresh],
    queryFn: () =>
      get<StockSectorsResponse>(
        `/api/sectors/stock/${encodeURIComponent(code ?? "")}${refresh ? "?refresh=true" : ""}`,
      ),
    enabled: enabled && Boolean(code),
    staleTime: 60_000,
    ...READ_DEFAULTS,
  });
}

/**
 * 显式查询东财所属板块（单次限流）。只由按钮触发，页面加载时不会自动请求上游。
 */
export function useLiveStockSectors(code: string | null) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () =>
      get<StockSectorsResponse>(
        `/api/sectors/stock/${encodeURIComponent(code ?? "")}?refresh=true`,
      ),
    onSuccess: (data) => {
      if (code) {
        queryClient.setQueryData(["sectors", "stock", code, false], data);
      }
      invalidateSectorQueries(queryClient);
    },
    retry: false,
  });
}

export type SectorExportName =
  | "sector-catalog"
  | "sector-members"
  | "sector-snapshots"
  | "sector-flows"
  | "sector-watchlist"
  | "sector-aliases";

export function sectorExportUrl(
  name: SectorExportName,
  params: Record<string, string | number | boolean | null | undefined> = {},
): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === null || value === undefined) continue;
    const text = String(value).trim();
    if (!text) continue;
    search.set(key, text);
  }
  const query = search.toString();
  return `/api/export/${name}${query ? `?${query}` : ""}`;
}
