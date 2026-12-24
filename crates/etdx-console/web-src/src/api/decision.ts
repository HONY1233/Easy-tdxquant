// 决策台只读 API：市场事实 → 确定性规则输出；不写库、不下单。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, del, get, post, postSse, put } from "@/lib/api-client";

export interface MarketDailyFact {
  trade_date: string;
  up_count: number | null;
  down_count: number | null;
  limit_up_count: number | null;
  limit_down_count: number | null;
  broken_count: number | null;
  broken_rate: number | null;
  promotion_1to2: number | null;
  promotion_2to3: number | null;
  prev_limit_premium: number | null;
  prev_lianban_premium: number | null;
  max_ladder_height: number | null;
  big_loss_count: number | null;
  heat_synthetic: number | null;
  turnover_wan_yi: number | null;
  index_pct: number | null;
  data_version: string;
  source_run_ids: string | null;
  available_at: string;
  captured_at: string;
}

export interface DirectionSignal {
  field: string;
  label: string;
  value: number | null;
  positive: boolean | null;
}

export interface DirectionOutput {
  code: string;
  label: string;
  status: string;
  signals: DirectionSignal[];
  positive_count: number | null;
  strong_signal: boolean;
  strong_reason: string;
  reason: string;
}

export interface PositionOutput {
  code: string;
  label: string;
  status: string;
  ratio: number | null;
  current: number | null;
  peak: number | null;
  anchor_date: string | null;
  threshold: number;
  reason: string;
}

export interface QuadrantOutput {
  code: string;
  label: string;
  status: string;
  reason: string;
}

export interface PhaseOutput {
  code: string;
  label: string;
  status: string;
  band: string | null;
  band_label: string | null;
  cap_pct: number | null;
  hi60: boolean | null;
  stage_window: number;
  reason: string;
}

export interface VetoOutput {
  tier: string;
  label: string;
  actions: string[];
  strong_signal: boolean;
  reason: string;
}

export interface GateOutput {
  rule_id: string;
  name: string;
  status: string;
  value: number | null;
  threshold: number | null;
  reason: string;
  audit: unknown;
}

export interface HintOutput {
  rule_id: string;
  name: string;
  status: string;
  value: number | null;
  threshold: number | null;
  note: string;
}

export interface BudgetConstraints {
  total_cap_pct: number | null;
  single_stock_cap_pct: number;
  single_stock_board_cap_pct: number;
  holdings_min: number;
  holdings_max: number;
  same_theme_no_stack: boolean;
}

export interface ActionOutput {
  allowed: string[];
  forbidden: string[];
  stage_allow: string[];
  flow: string;
  flow_label: string;
  cap_pct: number | null;
  status: string;
  reason: string;
  unknown_reason: string[];
}

export interface SkippedRule {
  rule_id: string;
  code: string;
  detail: string;
}

export interface TransitionOutput {
  previous_phase: string | null;
  previous_quadrant: string | null;
  previous_veto_tier: string | null;
  axis_flip_evidence: string[];
  changed: boolean;
}

export interface EvidenceItem {
  rule_id: string;
  title: string;
  fields: string[];
  summary: string;
}

export interface RuleDecision {
  trade_date: string;
  as_of: string | null;
  decision_time: string;
  rule_version: string;
  param_version: string;
  data_version: string;
  facts_digest: string;
  decision_digest: string;
  data_status: string;
  fact: MarketDailyFact;
  phase: PhaseOutput;
  direction: DirectionOutput;
  position: PositionOutput;
  quadrant: QuadrantOutput;
  veto: VetoOutput;
  action: ActionOutput;
  gates: GateOutput[];
  hints: HintOutput[];
  constraints: BudgetConstraints;
  skipped: SkippedRule[];
  missing_fields: string[];
  unknown_reason: string[];
  evidence: EvidenceItem[];
  transition: TransitionOutput;
  history_days: number;
}

export interface IndexContext {
  code: string;
  bars: number;
  available: boolean;
}

export interface DecisionDayResponse {
  decision: RuleDecision;
  index_context: IndexContext;
  evaluated_rows: number;
  excluded_unavailable: number;
}

export interface HistoryItem {
  trade_date: string;
  as_of: string | null;
  decision_time: string;
  data_status: string;
  phase: { code: string; label: string; band: string | null; cap_pct: number | null };
  direction: { code: string; label: string };
  position: { code: string; label: string };
  quadrant: { code: string; label: string };
  veto: { tier: string; label: string };
  action: {
    allowed: string[];
    flow: string;
    flow_label: string;
    status: string;
    cap_pct: number | null;
  };
  gates: { rule_id: string; status: string; reason: string }[];
  skipped_count: number;
  facts_digest: string;
  decision_digest: string;
}

export interface DecisionHistoryResponse {
  items: HistoryItem[];
  total: number;
  offset: number;
  limit: number;
  unavailable: number;
  from: string | null;
  to: string | null;
  rule_version: string;
  param_version: string;
}

export interface RuleCatalogEntry {
  rule_id: string;
  name: string;
  layer: string;
  status: string;
  summary: string;
  missing_behavior: string;
}

export interface RuleCatalog {
  rule_version: string;
  param_version: string;
  params: Record<string, number>;
  actions_order: string[];
  rules: RuleCatalogEntry[];
  phase_bands: {
    phase: string;
    label: string;
    status: string;
    band: string | null;
    band_label: string | null;
    cap_pct: number | null;
    note: string;
  }[];
  stage_allow?: Record<string, string[]>;
  gate_policy?: Record<string, string>;
  disabled_bands: string[];
  description_labels: { id: string; note: string }[];
  manual_red_lines: { id: string; note: string }[];
  not_enabled: { group: string; note: string }[];
  constraints: Record<string, unknown>;
  notes: string[];
}

export interface DecisionReadiness {
  state: string;
  ready: boolean;
  full_gate_ready: boolean;
  rule_version: string;
  param_version: string;
  market_fact: {
    count: number;
    latest_trade_date: string | null;
    latest_available_at: string | null;
    latest_core_complete: boolean;
    missing_core_fields: string[];
    note: string;
  };
  index_context: {
    code: string;
    bars: number;
    latest_trade_date: string | null;
    available: boolean;
    note: string;
  };
  pending: { rule_id: string; status: string; note: string }[];
  limitations: string[];
}

export interface DecisionHistoryParams {
  from?: string;
  to?: string;
  limit?: number;
  offset?: number;
}

export function historyQuery(params: DecisionHistoryParams): string {
  const query = new URLSearchParams();
  if (params.from) query.set("from", params.from);
  if (params.to) query.set("to", params.to);
  query.set("limit", String(params.limit ?? 30));
  if (params.offset) query.set("offset", String(params.offset));
  return query.toString();
}

export function useDecisionDay(date?: string) {
  return useQuery({
    queryKey: ["decision", "day", date || "latest"],
    queryFn: () =>
      get<DecisionDayResponse>(
        date ? `/api/decision/day?date=${encodeURIComponent(date)}` : "/api/decision/day",
      ),
    staleTime: 15_000,
  });
}

export function useDecisionHistory(params: DecisionHistoryParams, enabled = true) {
  return useQuery({
    queryKey: ["decision", "history", params],
    queryFn: () =>
      get<DecisionHistoryResponse>(`/api/decision/history?${historyQuery(params)}`),
    enabled,
    staleTime: 15_000,
  });
}

export function useDecisionRules() {
  return useQuery({
    queryKey: ["decision", "rules"],
    queryFn: () => get<RuleCatalog>("/api/decision/rules"),
    staleTime: Infinity,
  });
}

export function useDecisionReadiness() {
  return useQuery({
    queryKey: ["decision", "readiness"],
    queryFn: () => get<DecisionReadiness>("/api/decision/readiness"),
    staleTime: 15_000,
  });
}

// —— P1 研判层（append-only 本地离线解释稿） ——

export interface ResearchRun {
  id: number;
  trade_date: string;
  decision_digest: string;
  facts_digest: string;
  rule_version: string;
  param_version: string;
  provider: string;
  status: string;
  idempotency_key: string | null;
  error: string | null;
  created_at: string;
  finished_at: string | null;
}

export interface ResearchReport {
  id: number;
  run_id: number;
  trade_date: string;
  decision_digest: string;
  title: string;
  summary: string;
  body: string;
  disclaimer: string;
  created_at: string;
}

export interface ResearchClaimItem {
  id: number;
  run_id: number;
  report_id: number;
  seq: number;
  claim_type: string;
  text: string;
  citations: string[];
  verdict: string;
  created_at: string;
}

export interface ResearchStep {
  id: number;
  run_id: number;
  seq: number;
  kind: string;
  status: string;
  summary: string;
  created_at: string;
}

export interface ResearchToolCall {
  id: number;
  run_id: number;
  seq: number;
  tool: string;
  args: unknown;
  result_digest: string | null;
  status: string;
  error: string | null;
  created_at: string;
}

export interface ResearchClaimCounts {
  total: number;
  supported: number;
  unsupported: number;
  unchecked: number;
}

export interface ResearchDetail {
  run: ResearchRun;
  report: ResearchReport | null;
  claims: ResearchClaimItem[];
  claim_counts: ResearchClaimCounts;
  steps: ResearchStep[];
  tool_calls: ResearchToolCall[];
  reused: boolean;
  policy: {
    provider: string;
    external_model: boolean;
    boundary: string;
  };
}

export interface ResearchListItem {
  run: ResearchRun;
  report: {
    id: number;
    title: string;
    summary: string;
    disclaimer: string;
    created_at: string;
  } | null;
  claim_counts: ResearchClaimCounts;
}

export interface ResearchListResponse {
  items: ResearchListItem[];
  total: number;
  trade_date: string | null;
  limit: number;
  provider: string;
  external_model: boolean;
}

export interface DecisionContextSummary {
  news_items: number;
  market_items: number;
  sector_items?: number;
  chars: number;
  stock_items?: number;
  stock_codes?: string[];
  stock_missing_sections?: number;
  stock_raw_only_sections?: number;
}

export interface ResearchCreateInput {
  trade_date?: string;
  provider?: string;
  idempotency_key?: string;
  mode?: "explain" | "digest" | "team";
  include_news?: boolean;
  include_market?: boolean;
  include_sectors?: boolean;
  include_stock?: boolean;
  stock_codes?: string[];
}

export interface LlmUsageToday {
  calls: number;
  prompt_tokens: number;
  completion_tokens: number;
  total_tokens: number;
  daily_call_limit: number;
  daily_token_limit: number;
}

export interface LlmStatus {
  provider: string;
  enabled: boolean;
  ready: boolean;
  base_url: string;
  model: string;
  api_key_env: string;
  api_key_configured: boolean;
  timeout_ms: number;
  max_tokens: number;
  min_interval_ms: number;
  max_retries: number;
  proxy_configured: boolean;
  daily_call_limit: number;
  daily_token_limit: number;
  cooldown_seconds: number;
  context_max_chars: number;
  news_max_items: number;
  prompt_version: string;
  usage_today?: LlmUsageToday;
  cooldown_remaining_seconds?: number;
  budget_exhausted?: boolean;
  error: string | null;
  boundary: string;
}

export function useLlmStatus() {
  return useQuery({
    queryKey: ["decision", "llm", "status"],
    queryFn: () => get<LlmStatus>("/api/decision/llm"),
    staleTime: 10_000,
  });
}

export interface LlmTestResponse {
  ok: boolean;
  model: string;
  latency_ms: number;
  echo: unknown;
  boundary: string;
}

export interface LlmCallLog {
  id: number;
  task: string;
  provider: string;
  model: string;
  prompt_version: string;
  status: string;
  error_code: string | null;
  prompt_tokens: number;
  completion_tokens: number;
  total_tokens: number;
  duration_ms: number;
  created_at: string;
}

export interface LlmCallLogsResponse {
  items: LlmCallLog[];
  limit: number;
  boundary: string;
}

export function useLlmCallLogs(limit = 10) {
  return useQuery({
    queryKey: ["decision", "llm", "calls", limit],
    queryFn: () => get<LlmCallLogsResponse>(`/api/decision/llm/calls?limit=${limit}`),
    staleTime: 10_000,
  });
}

export function useTestLlmConnection() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => post<LlmTestResponse>("/api/decision/llm/test", {}),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["decision", "llm", "status"] });
      void client.invalidateQueries({ queryKey: ["decision", "llm", "calls"] });
    },
  });
}

export function useResearchList(tradeDate?: string, limit = 20) {
  return useQuery({
    queryKey: ["decision", "research", "list", tradeDate || "all", limit],
    queryFn: () => {
      const query = new URLSearchParams();
      if (tradeDate) query.set("trade_date", tradeDate);
      query.set("limit", String(limit));
      return get<ResearchListResponse>(`/api/decision/research?${query.toString()}`);
    },
    staleTime: 10_000,
  });
}

export function useResearchDetail(id: number | null) {
  return useQuery({
    queryKey: ["decision", "research", "detail", id],
    queryFn: () => get<ResearchDetail>(`/api/decision/research/${id}`),
    enabled: id !== null && id > 0,
    staleTime: 30_000,
  });
}

export function useCreateResearch() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: ResearchCreateInput) =>
      post<ResearchDetail>("/api/decision/research", input),
    onSuccess: (detail) => {
      client.setQueryData(["decision", "research", "detail", detail.run.id], detail);
      void client.invalidateQueries({ queryKey: ["decision", "research"] });
    },
  });
}

export interface ResearchCompareInput {
  trade_date?: string;
  mode?: "explain" | "digest" | "team";
  include_news?: boolean;
  include_market?: boolean;
  include_sectors?: boolean;
  include_stock?: boolean;
  stock_codes?: string[];
}

export interface ResearchCompareSide {
  provider: string;
  title: string;
  summary: string;
  body: string;
  claims: {
    seq: number;
    claim_type: string;
    text: string;
    citations: string[];
    verdict: string;
  }[];
  citations: string[];
  claim_counts: {
    total: number;
    supported: number;
    rejected: number;
  };
}

export interface ResearchCompareResponse {
  trade_date: string;
  mode: "explain" | "digest" | "team";
  local: ResearchCompareSide;
  external: ResearchCompareSide;
  context: DecisionContextSummary;
  diff: {
    shared_citations: string[];
    local_only_citations: string[];
    external_only_citations: string[];
    local_supported: number;
    external_supported: number;
    external_rejected: number;
  };
  policy: {
    read_only: boolean;
    external_model: boolean;
    persisted: boolean;
    boundary: string;
  };
  disclaimer: string;
}

export function useCompareResearch() {
  return useMutation({
    mutationFn: (input: ResearchCompareInput) =>
      post<ResearchCompareResponse>("/api/decision/research/compare", input),
  });
}

export interface ResearchStreamInput {
  trade_date?: string;
  mode?: "explain" | "digest" | "team";
  include_news?: boolean;
  include_market?: boolean;
  include_sectors?: boolean;
  include_stock?: boolean;
  stock_codes?: string[];
}

export interface ResearchStreamMeta {
  trade_date: string;
  mode: "explain" | "digest" | "team";
  provider: string;
  model: string;
  prompt_version: string;
  roles?: string[];
  policy: {
    read_only: boolean;
    external_model: boolean;
    persisted: boolean;
    unvalidated_preview: boolean;
    boundary: string;
  };
}

export interface ResearchRoleEvent {
  phase: "started" | "finished";
  role: string;
  task: string;
  supported?: number;
  rejected?: number;
  result_digest?: string;
}

export interface ResearchStreamDone {
  trade_date: string;
  mode: "explain" | "digest" | "team";
  draft: ResearchCompareSide;
  context: DecisionContextSummary;
  policy: {
    read_only: boolean;
    external_model: boolean;
    persisted: boolean;
    unvalidated_preview: boolean;
    boundary: string;
  };
  disclaimer: string;
}

export interface ResearchStreamHandlers {
  onMeta?: (meta: ResearchStreamMeta) => void;
  onRole?: (event: ResearchRoleEvent) => void;
  onDelta?: (delta: string, full: string) => void;
  onDone?: (done: ResearchStreamDone) => void;
}

/**
 * External research SSE preview: delta is raw unvalidated model content; done
 * carries the server-validated draft and never persists anything.
 */
export async function streamResearch(
  input: ResearchStreamInput,
  handlers: ResearchStreamHandlers,
): Promise<void> {
  let full = "";
  await postSse(
    "/api/decision/research/stream",
    { provider: "openai_compatible", ...input },
    {
      onEvent: (event, data) => {
        if (event === "meta") {
          handlers.onMeta?.(data as ResearchStreamMeta);
        } else if (event === "role") {
          handlers.onRole?.(data as ResearchRoleEvent);
        } else if (event === "delta") {
          const delta = String((data as { text?: unknown })?.text ?? "");
          full += delta;
          handlers.onDelta?.(delta, full);
        } else if (event === "done") {
          handlers.onDone?.(data as ResearchStreamDone);
        } else if (event === "error") {
          const payload = data as {
            error?: { message?: string; hint?: string };
            status?: number;
          };
          throw new ApiError(
            payload?.error?.message || "流式预览失败",
            payload?.status ?? 500,
            payload?.error?.hint,
          );
        }
      },
    },
  );
}

// —— P2 Phase A：D40 纸面回放（事前登记 + 追加式评估） ——

export interface ReplayRun {
  id: number;
  from_date: string;
  to_date: string;
  pre_registration: string;
  rule_version: string;
  param_version: string;
  created_at: string;
}

export interface ReplayPeriodMetrics {
  days: number;
  cumulative_return_pct: number;
  max_drawdown_pct: number;
  sharpe: number | null;
  avg_exposure_pct: number;
  flat_days: number;
}

export interface ReplayMetricReport extends ReplayPeriodMetrics {
  years: Record<string, ReplayPeriodMetrics>;
}

export interface ReplayEvaluation {
  methodology: {
    return_basis: string;
    modes: Record<string, string>;
    metrics: string;
    annualization: number;
    risk_free_rate: number;
    year_grouping: string;
    separate_reporting: string;
  };
  baselines: {
    empty: ReplayMetricReport;
    index_hold: ReplayMetricReport;
  };
  modes: {
    cap_tenth: ReplayMetricReport;
    overlay: ReplayMetricReport;
  };
}

export interface ReplayCounts {
  facts_in_range: number;
  decisions: number;
  return_days: number;
  unavailable: number;
  missing_index_bar: number;
  no_next_return: number;
}

export interface ReplaySummary {
  phase_counts: Record<string, number>;
  quadrant_counts: Record<string, number>;
  veto_tier_counts: Record<string, number>;
  flow_counts: Record<string, number>;
  gate_counts: Record<string, Record<string, number>>;
  hint_counts: Record<string, Record<string, number>>;
  allowed_action_days: Record<string, number>;
  unknown_action_days: number;
  skipped_rule_counts: Record<string, number>;
  data_status_counts: Record<string, number>;
  phase_quadrant_matrix: Record<string, Record<string, number>>;
  transition_changed_days: number;
  veto_active_days: number;
}

export interface ReplayResult {
  header: string;
  disclaimer: string;
  rule_version: string;
  param_version: string;
  range: {
    requested_from: string | null;
    requested_to: string | null;
    first_decision: string;
    last_decision: string;
  };
  counts: ReplayCounts;
  summary: ReplaySummary;
  evaluation: ReplayEvaluation;
}

export interface ReplayMetricsSummary {
  decisions: number;
  return_days: number;
  cap_tenth_cumulative_return_pct: number;
  overlay_cumulative_return_pct: number;
  index_hold_cumulative_return_pct: number;
}

export interface ReplayListItem {
  run: ReplayRun;
  metrics: ReplayMetricsSummary;
}

export interface ReplayListResponse {
  items: ReplayListItem[];
  total: number;
  limit: number;
  rule_version: string;
  param_version: string;
  header: string;
  disclaimer: string;
}

export interface ReplayDetail {
  run: ReplayRun;
  result: ReplayResult;
}

export interface ReplayCreateInput {
  from?: string;
  to?: string;
  pre_registration: string;
}

export function useReplayList(limit = 20) {
  return useQuery({
    queryKey: ["decision", "replay", "list", limit],
    queryFn: () => get<ReplayListResponse>(`/api/decision/replay?limit=${limit}`),
    staleTime: 10_000,
  });
}

export function useReplayDetail(id: number | null) {
  return useQuery({
    queryKey: ["decision", "replay", "detail", id],
    queryFn: () => get<ReplayDetail>(`/api/decision/replay/${id}`),
    enabled: id !== null && id > 0,
    staleTime: 30_000,
  });
}

export function useCreateReplay() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: ReplayCreateInput) =>
      post<ReplayDetail>("/api/decision/replay", input),
    onSuccess: (detail) => {
      client.setQueryData(["decision", "replay", "detail", detail.run.id], detail);
      void client.invalidateQueries({ queryKey: ["decision", "replay"] });
    },
  });
}

// —— P2 Phase B：本地确定性盘后/盘前简报（追加式、可定时） ——

export type BriefKind = "post_close" | "pre_open";

export interface DecisionBrief {
  id: number;
  kind: BriefKind;
  brief_date: string;
  decision_trade_date: string;
  rule_version: string;
  param_version: string;
  title: string;
  body: string;
  disclaimer: string;
  source: string;
  provider: string;
  citations: string[];
  created_at: string;
}

export interface BriefListResponse {
  items: DecisionBrief[];
  total: number;
  limit: number;
  kind: BriefKind | null;
  source: string;
  provider?: string;
  external_model: boolean;
}

export interface BriefCreateInput {
  kind: BriefKind;
  date?: string;
  provider?: "local_deterministic" | "openai_compatible";
  include_news?: boolean;
  include_market?: boolean;
  include_sectors?: boolean;
  include_stock?: boolean;
  stock_codes?: string[];
}

export interface BriefCreateResponse {
  brief: DecisionBrief;
  reused: boolean;
  fallback?: boolean;
}

export function useBriefList() {
  return useQuery({
    queryKey: ["decision", "briefs", "list"],
    queryFn: () => get<BriefListResponse>("/api/decision/briefs?limit=20"),
    staleTime: 10_000,
  });
}

export function useCreateBrief() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: BriefCreateInput) =>
      post<BriefCreateResponse>("/api/decision/briefs", input),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["decision", "briefs"] }),
  });
}

// —— P3 Phase A：本地受限只读问答（固定意图，不调用外部模型） ——

export type DecisionAskIntent =
  | "decision"
  | "veto"
  | "gaps"
  | "gates"
  | "rule"
  | "stock"
  | "unsupported"
  | "llm";

export interface DecisionAskPolicy {
  read_only: boolean;
  external_model: boolean;
  orders: boolean;
  boundary: string;
}

export interface DecisionAskResponse {
  question: string;
  intent: DecisionAskIntent;
  answer: string;
  citations: string[];
  trade_date: string | null;
  rule_ids: string[];
  rule_version: string;
  param_version: string;
  decision_digest: string | null;
  provider?: string;
  context?: DecisionContextSummary;
  stock_codes?: string[];
  as_of_date?: string;
  stock_items?: number;
  missing_sections?: number;
  raw_only_sections?: number;
  policy: DecisionAskPolicy;
  disclaimer: string;
}

export interface DecisionAskInput {
  question: string;
  date?: string;
  provider?: string;
  include_news?: boolean;
  include_market?: boolean;
  include_sectors?: boolean;
  include_stock?: boolean;
  stock_codes?: string[];
}

export function useAskDecision() {
  return useMutation({
    mutationFn: (input: DecisionAskInput) =>
      post<DecisionAskResponse>("/api/decision/ask", input),
  });
}

// —— 个股只读事实（按决策日关联本地已落库 typed/raw 行，不触网、不改规则/门控/订单/纸面） ——

export type DecisionStockSectionStatus = "present" | "raw_only" | "missing";

export interface DecisionStockFactItem {
  citation: string;
  code: string;
  section: string;
  key: string;
  date: string | null;
  text: string;
  source: string;
  fetched_at: string | null;
  run_id: number | null;
}

export interface DecisionStockSection {
  section: string;
  status: DecisionStockSectionStatus;
  total_rows: number;
  note: string | null;
  items: DecisionStockFactItem[];
  raw_only?: boolean;
}

export interface DecisionStockRawSection {
  entry: string;
  section: string;
  rows: number;
}

export interface DecisionStockDiagnosticRule {
  rule_id: string;
  name: string;
  layer?: string;
  status: "observed" | "raw_only" | "unknown";
  diagnostic_only?: boolean;
  affects_rules?: boolean;
  affects_gates?: boolean;
  affects_orders?: boolean;
  affects_paper?: boolean;
  summary?: string;
  observations?: string[];
  citations?: string[];
  evidence?: DecisionStockFactItem[];
  missing_inputs: string[];
}

export interface DecisionStockDiagnostics {
  rule_version: string;
  param_version: string;
  diagnostic_only: boolean;
  rules: DecisionStockDiagnosticRule[];
  missing_inputs: string[];
  evidence_count?: number;
  disclaimer?: string;
}

export interface DecisionStockContextResponse {
  code: string;
  as_of_date: string;
  context_version: string;
  availability: {
    decision_date: string;
    rule: string;
  };
  sections: DecisionStockSection[];
  citations: string[];
  missing_sections: string[];
  raw_only_sections: string[];
  raw_rows_count: number;
  raw_sections: DecisionStockRawSection[];
  diagnostics: DecisionStockDiagnostics;
  policy: {
    read_only: boolean;
    local_only: boolean;
    external_model: boolean;
    diagnostic_only: boolean;
    affects_rules: boolean;
    affects_gates: boolean;
    affects_orders: boolean;
    affects_paper: boolean;
    orders: boolean;
  };
  disclaimer: string;
}

export interface DecisionStockDiagnosticsResponse extends DecisionStockDiagnostics {
  code: string;
  as_of_date: string;
  context_version: string;
  availability: {
    decision_date: string;
    rule: string;
  };
  raw_only_sections: string[];
  missing_sections: string[];
  policy: DecisionStockContextResponse["policy"];
}

export function useDecisionStockContext(code: string | null, date?: string) {
  return useQuery({
    queryKey: ["decision", "stock-context", code ?? "", date || "latest"],
    queryFn: () => {
      const query = date ? `?date=${encodeURIComponent(date)}` : "";
      return get<DecisionStockContextResponse>(
        `/api/decision/stocks/${encodeURIComponent(code ?? "")}${query}`,
      );
    },
    enabled: Boolean(code),
    staleTime: 60_000,
  });
}

export function useDecisionStockDiagnostics(code: string | null, date?: string) {
  return useQuery({
    queryKey: ["decision", "stock-diagnostics", code ?? "", date || "latest"],
    queryFn: () => {
      const query = date ? `?date=${encodeURIComponent(date)}` : "";
      return get<DecisionStockDiagnosticsResponse>(
        `/api/decision/stocks/${encodeURIComponent(code ?? "")}/diagnostics${query}`,
      );
    },
    enabled: Boolean(code),
    staleTime: 60_000,
  });
}

// —— P3 Phase B：本地规则事件提醒（只读派生 + 可选浏览器通知） ——

export type DecisionAlertSeverity = "critical" | "warning" | "info";

export interface DecisionAlertItem {
  code: string;
  severity: DecisionAlertSeverity;
  title: string;
  body: string;
  rule_id?: string;
  citations: string[];
}

export interface DecisionAlertsResponse {
  trade_date: string;
  alerts: DecisionAlertItem[];
  counts: {
    critical: number;
    warning: number;
    info: number;
    total: number;
  };
  rule_version: string;
  param_version: string;
  decision_digest: string;
  policy: {
    read_only: boolean;
    external_model: boolean;
    orders: boolean;
    delivery: string;
    boundary: string;
  };
  disclaimer: string;
}

export function useDecisionAlerts(date?: string) {
  return useQuery({
    queryKey: ["decision", "alerts", date || "latest"],
    queryFn: () =>
      get<DecisionAlertsResponse>(
        date
          ? `/api/decision/alerts?date=${encodeURIComponent(date)}`
          : "/api/decision/alerts",
      ),
    staleTime: 15_000,
  });
}


// —— P3 Phase C：本地纸面组合（手工仓位 + 规则 cap 对照） ——

export interface PaperPosition {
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

export interface PaperCheck {
  code: string;
  severity: "critical" | "warning";
  message: string;
}

export interface PaperSummary {
  position_count: number;
  total_weight_pct: number;
  rule_cap_tenth: number | null;
  rule_cap_pct: number | null;
  status: "empty" | "within_cap" | "over_cap" | "cap_unknown";
  over_by_pct: number;
  checks: PaperCheck[];
}

export interface PaperDecisionContext {
  trade_date: string;
  data_status: string;
  phase: {
    code: string;
    label: string;
    status: string;
    band: string | null;
    band_label: string | null;
    cap_pct: number | null;
  };
  direction: { code: string; label: string };
  position: { code: string; label: string };
  quadrant: { code: string; label: string };
  veto: { tier: string; label: string; reason: string };
  action: {
    allowed: string[];
    forbidden: string[];
    flow: string;
    flow_label: string;
    status: string;
    cap_pct: number | null;
  };
  rule_version: string;
  param_version: string;
  decision_digest: string;
}

export interface PaperResponse {
  trade_date: string;
  positions: PaperPosition[];
  summary: PaperSummary;
  decision_context: PaperDecisionContext;
  policy: {
    paper_only: boolean;
    affects_rules: boolean;
    external_model: boolean;
    orders: boolean;
    boundary: string;
  };
  disclaimer: string;
}

export interface PaperPositionFields {
  code: string;
  name: string;
  theme: string;
  weight_pct: number;
  note: string;
}

export interface PaperPositionCreateInput extends PaperPositionFields {
  trade_date: string;
}

export interface PaperPositionUpdateInput extends PaperPositionFields {
  id: number;
}

export function useDecisionPaper(date?: string) {
  return useQuery({
    queryKey: ["decision", "paper", date || "latest"],
    queryFn: () =>
      get<PaperResponse>(
        date ? `/api/decision/paper?date=${encodeURIComponent(date)}` : "/api/decision/paper",
      ),
    staleTime: 10_000,
  });
}

export function useCreatePaperPosition() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: PaperPositionCreateInput) =>
      post<{ position: PaperPosition }>("/api/decision/paper/positions", input),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["decision", "paper"] }),
  });
}

export function useUpdatePaperPosition() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, ...fields }: PaperPositionUpdateInput) =>
      put<{ position: PaperPosition }>(`/api/decision/paper/positions/${id}`, fields),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["decision", "paper"] }),
  });
}

export function useDeletePaperPosition() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: number) =>
      del<{ id: number; deleted: boolean }>(`/api/decision/paper/positions/${id}`),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["decision", "paper"] }),
  });
}

// —— T1 事实本地导入（仅写 market_daily_fact / sh000001 日线与审计） ——

export interface DecisionFactMissingCore {
  trade_date: string;
  missing_core_fields: string[];
}

export interface DecisionFactImportResponse {
  source: string;
  facts_imported: number;
  facts_created: number;
  facts_updated: number;
  trade_dates: string[];
  missing_core_by_date: DecisionFactMissingCore[];
  same_day_unavailable: string[];
  index_bars_imported: number;
  index_dates: string[];
  policy: {
    local_file_import: boolean;
    affects_rules: boolean;
    external_model: boolean;
    orders: boolean;
    writes: string[];
    boundary: string;
  };
  disclaimer: string;
}

export function useImportDecisionFacts() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: Record<string, unknown>) =>
      post<DecisionFactImportResponse>("/api/decision/facts/import", input),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["decision"] }),
  });
}

// —— T1 事实网关汇总（收盘后写事实 / sh000001 日线与审计） ——

export interface DecisionFactSyncInputs {
  index: {
    code: string;
    previous_trade_date: string;
    trade_date: string;
    previous_close: number | null;
    close: number | null;
    pct: number | null;
  };
  ladder: {
    target_rows: number;
    target_rows_after_exclusion: number;
    previous_rows: number;
    previous_rows_after_exclusion: number;
    previous_data_available: boolean;
    limit_up: number;
    broken: number;
    limit_down: number;
    previous_limit_up: number;
    yesterday_limit_up_candidates: number;
    yesterday_yizi_detected: number;
    yesterday_yizi_unknown: number;
    yesterday_non_yizi_sample: number;
    yesterday_lianban_sample: number;
  };
  universe: {
    a_shares: number;
    suspended: number;
    active: number;
    big_loss_sample: number;
    snapshots: number;
    missing_snapshots: number;
    unusable_snapshots: number;
  };
}

export interface DecisionFactSyncResponse {
  source: string;
  trade_date: string;
  previous_trade_date: string;
  fact: MarketDailyFact;
  facts_imported: number;
  facts_created: number;
  facts_updated: number;
  trade_dates: string[];
  index_bars_imported: number;
  index_dates: string[];
  missing_core_fields: string[];
  diagnostics: string[];
  inputs: DecisionFactSyncInputs;
  available_at: string;
  captured_at: string;
  data_version: string;
  policy: {
    gateway_sync: boolean;
    affects_rules: boolean;
    external_model: boolean;
    orders: boolean;
    session_gate: boolean;
    writes: string[];
    boundary: string;
  };
  disclaimer: string;
}

export function useSyncDecisionFacts() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => post<DecisionFactSyncResponse>("/api/decision/facts/sync"),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["decision"] }),
  });
}

// —— T1 事实历史回填（网关历史指数/F10/个股日线；历史大面数留空） ——

export interface DecisionFactBackfillInputs {
  index: DecisionFactSyncInputs["index"];
  ladder: DecisionFactSyncInputs["ladder"];
  universe: {
    historical?: boolean;
    snapshots?: number;
    universe_available?: boolean;
    [key: string]: unknown;
  };
}

export type DecisionFactBackfillStatus =
  | "created"
  | "updated"
  | "skipped_existing"
  | "skipped_unavailable";

export interface DecisionFactBackfillItem {
  trade_date: string;
  previous_trade_date: string | null;
  status: DecisionFactBackfillStatus;
  fact: MarketDailyFact | null;
  missing_core_fields: string[];
  diagnostics: string[];
  inputs: DecisionFactBackfillInputs | null;
}

export interface DecisionFactBackfillResponse {
  source: string;
  data_version: string;
  start_date: string;
  end_date: string;
  skip_existing: boolean;
  facts_imported: number;
  facts_created: number;
  facts_updated: number;
  facts_skipped: number;
  trade_dates: string[];
  skipped_dates: string[];
  items: DecisionFactBackfillItem[];
  index_bars_imported: number;
  index_dates: string[];
  policy: {
    gateway_backfill: boolean;
    historical_big_loss_unavailable: boolean;
    affects_rules: boolean;
    external_model: boolean;
    orders: boolean;
    writes: string[];
    boundary: string;
  };
  disclaimer: string;
}

export interface DecisionFactBackfillInput {
  start_date: string;
  end_date: string;
  skip_existing: boolean;
}

export function useBackfillDecisionFacts() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: DecisionFactBackfillInput) =>
      post<DecisionFactBackfillResponse>("/api/decision/facts/backfill", input),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["decision"] }),
  });
}

// —— T2–T4 分层事实（本地显式导入、只读展示）与诊断规则 ——

export interface ThemeDailyFact {
  trade_date: string;
  theme_code: string;
  theme_name: string;
  member_count: number | null;
  limit_up_count: number | null;
  lianban_count: number | null;
  highest_ladder_level: number | null;
  total_seal_amount: number | null;
  turnover_wan_yi: number | null;
  limit_up_reason: string | null;
  data_version: string;
  source_run_ids: string | null;
  available_at: string;
  captured_at: string;
}

export interface StockLimitDailyFact {
  trade_date: string;
  code: string;
  theme_code: string | null;
  limit_status: string;
  limit_streak: number | null;
  ladder_level: number | null;
  limit_up_count: number | null;
  seal_amount: number | null;
  seal_to_float: number | null;
  year_limit_up_days: number | null;
  alignment: string | null;
  data_version: string;
  source_run_ids: string | null;
  available_at: string;
  captured_at: string;
}

export interface NewHighLeaderDailyFact {
  trade_date: string;
  board_code: string;
  board_name: string;
  new_high_member_count: number | null;
  turnover_wan_yi: number | null;
  leader_code: string | null;
  leader_name: string | null;
  data_version: string;
  source_run_ids: string | null;
  available_at: string;
  captured_at: string;
}

export interface LayerFactsResponse {
  source: string;
  trade_date: string | null;
  themes: ThemeDailyFact[];
  stock_limits: StockLimitDailyFact[];
  new_high_leaders: NewHighLeaderDailyFact[];
  counts: {
    themes: number;
    stock_limits: number;
    new_high_leaders: number;
  };
  missing_fields: {
    themes: Record<string, number>;
    stock_limits: Record<string, number>;
    new_high_leaders: Record<string, number>;
  };
  policy: {
    local_facts: boolean;
    affects_rules: boolean;
    external_model: boolean;
    orders: boolean;
    writes: string[];
    boundary: string;
  };
  disclaimer: string;
}

export interface LayerFactsImportResponse {
  source: string;
  themes_imported: number;
  themes_created: number;
  themes_updated: number;
  stock_limits_imported: number;
  stock_limits_created: number;
  stock_limits_updated: number;
  new_high_leaders_imported: number;
  new_high_leaders_created: number;
  new_high_leaders_updated: number;
  trade_dates: string[];
  missing_fields: {
    themes: Record<string, number>;
    stock_limits: Record<string, number>;
    new_high_leaders: Record<string, number>;
  };
  policy: {
    local_file_import: boolean;
    affects_rules: boolean;
    external_model: boolean;
    orders: boolean;
    writes: string[];
    boundary: string;
  };
  disclaimer: string;
}

export function useLayerFacts(date?: string) {
  const query = date ? `?date=${encodeURIComponent(date)}` : "";
  return useQuery({
    queryKey: ["decision", "layers", date ?? "latest"],
    queryFn: () => get<LayerFactsResponse>(`/api/decision/layers${query}`),
    staleTime: 10_000,
  });
}

export function useImportLayerFacts() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: Record<string, unknown>) =>
      post<LayerFactsImportResponse>("/api/decision/layers/import", input),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["decision"] }),
  });
}

export interface LayerRuleResult {
  rule_id: string;
  name: string;
  layer: string;
  status: string;
  summary: string;
  output: Record<string, unknown>;
  missing_inputs: string[];
  missing_definitions: string[];
  reasons: string[];
}

export interface LayerRulesResponse {
  source: string;
  trade_date: string;
  rule_version: string;
  param_version: string;
  diagnostic_only: boolean;
  policy: {
    diagnostic_only: boolean;
    affects_rules: boolean;
    affects_gates: boolean;
    external_model: boolean;
    orders: boolean;
  };
  inputs: {
    themes: number;
    stock_limits: number;
    new_high_leaders: number;
    market_context_available: boolean;
  };
  rules: LayerRuleResult[];
  missing_inputs: string[];
  disclaimer: string;
}

export function useLayerRules(date?: string) {
  const query = date ? `?date=${encodeURIComponent(date)}` : "";
  return useQuery({
    queryKey: ["decision", "layers", "rules", date ?? "latest"],
    queryFn: () => get<LayerRulesResponse>(`/api/decision/layers/rules${query}`),
    staleTime: 10_000,
  });
}
