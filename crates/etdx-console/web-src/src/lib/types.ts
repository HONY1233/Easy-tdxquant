// 全部后端端点的类型定义。字段逐一对照 crates/etdx-console 的 handler 输出。
// 数据集行不写死 interface：列模型集中在 datasets.ts，行按 Record 渲染，
// 后端加字段前端自动可见。

export interface Health {
  service: string;
  version: string;
  schema_version: number;
  db?: {
    writable: boolean;
    auto_vacuum: number;
    /** 数据库绝对路径；单实例判定与运维页都靠它。 */
    path: string;
    /** 由 ETDX_DATA_DIR 启动的便携模式。 */
    portable: boolean;
  };
  /** 仅 unix 返回；没有 statvfs 的平台为 null。 */
  disk?: {
    free_bytes: number;
    total_bytes: number;
    free_ratio: number;
  } | null;
}

export interface Overview {
  tasks: { total: number; enabled: number };
  news: { channels: number; articles: number; bodies: number };
  storage: {
    payloads: number;
    klines: number;
    quotes: number;
    minutes: number;
    ticks: number;
    f10: number;
    financials: number;
    capital_changes: number;
    financial_reports: number;
  };
  changes: { latest_seq: number };
  runs: RunSummary[];
  audit: AuditEntry[];
  /** 计数实际测量时间（ISO）；计数按 30 秒缓存，不是实时值。 */
  counted_at: string;
}

export type TaskMode = "full" | "incremental" | "backfill" | "refresh";
export type ScheduleKind = "manual" | "interval" | "daily";
export type RunStatus = "running" | "success" | "failed" | "cancelled" | "paused";

export interface Task {
  id: number;
  name: string;
  port: number;
  dataset: string;
  method: string;
  params: Record<string, unknown>;
  mode: TaskMode;
  watermark_type: string | null;
  overlap_days: number | null;
  shard_size: number;
  max_pages: number | null;
  max_records: number | null;
  schedule_kind: ScheduleKind;
  schedule_expr: string | null;
  enabled: boolean;
  timeout_ms: number;
  retry: number;
  concurrency: number;
  retention_days: number | null;
  last_run_at: string | null;
  next_run_at: string | null;
  running: boolean;
  /** 后端补充：调度表达式是否可解析；老响应可能缺省。 */
  schedule_valid?: boolean;
  /** 该任务最近一次运行摘要，避免前端从全局 20 条运行记录反推。 */
  last_run?: RunSummary | null;
}

export interface RunSummary {
  id: number;
  task_id: number;
  trigger: string;
  mode: string;
  status: RunStatus;
  rows: number;
  bytes: number;
  pages: number;
  /** 分片总数：运行开启时写入的快照；v6 之前的老数据回退为按任务定义推导 */
  total_shards?: number;
  watermark_before?: string | null;
  watermark_after?: string | null;
  started_at: string;
  finished_at: string | null;
  duration_ms: number | null;
  error: string | null;
}

export interface NewsChannel {
  /** `source/channel_id`，用作 React key */
  key: string;
  source: string;
  channel_id: number;
  name: string;
  group_name: string | null;
  enabled: boolean;
  updated_at: string;
}

export interface McpTool {
  /** 对外名称，带 `etdx_` 前缀 */
  name: string;
  short_name: string;
  enabled: boolean;
  updated_at: string | null;
  schema: unknown;
}

export interface McpCall {
  id: number;
  tool: string;
  params_digest: string;
  started_at: string;
  duration_ms: number;
  ok: boolean;
  error_code: string | null;
}

export interface AuditEntry {
  id: number;
  ts: string;
  actor: string;
  action: string;
  target: string;
  detail?: unknown;
  ip?: string | null;
}

export interface RetentionPolicy {
  raw_days: number;
  snapshot_days: number;
  news_days: number;
  audit_days: number;
  change_keep: number;
  ticks_days: number;
  ticks_days_watch: number;
  minutes_days: number;
  klines_days: number;
}

// —— SQL 探索台 ——

export interface SqlResult {
  columns: string[];
  rows: unknown[][];
  rows_returned: number;
  truncated: boolean;
  elapsed_ms: number;
}

export interface SqlTableSchema {
  name: string;
  columns: { name: string; type: string }[];
}

// —— 数据集查询 ——

export interface DatasetPage {
  items: Record<string, unknown>[];
  limit: number;
  offset: number;
}

export interface PayloadPage extends DatasetPage {}

export interface PayloadDetail {
  id: number;
  payload: string;
}

// —— 数据集新鲜度 ——

/** 四档：未知不等于健康，未知是"从没试过"。 */
export type Freshness = "fresh" | "stale" | "dead" | "unknown";

export interface DatasetHealth {
  dataset: string;
  scope_key: string;
  /** idle / running / success / failed / paused，由库里的触发器约束 */
  status: string;
  watermark: string | null;
  last_success_at: string | null;
  last_attempt_at: string | null;
  /** null 表示没有任何锚点（从未尝试），不是 0 */
  lag_hours: number | null;
  health: Freshness;
  /** 判定原因：consecutive_failures / lag_exceeded / never_attempted / never_succeeded */
  reason: string;
  consecutive_failures: number;
  last_error: string | null;
  rows: number;
  expectation: { prefix: string; max_lag_hours: number; stale_lag_hours: number } | null;
}

export interface DatasetsPayload {
  datasets: DatasetHealth[];
  summary: { total: number; fresh: number; stale: number; dead: number; unknown: number };
  measured_at: string;
}

export interface RunShardDetail {
  run: RunSummary;
  shards: { success: number; failed: number; pending: number; running: number; recorded: number };
  failed_shards: { shard_key: string; error: string | null; rows: number; updated_at: string }[];
  failed_shards_truncated: boolean;
}

export interface RunsPayload {
  runs: RunSummary[];
  total?: number;
  limit?: number;
  offset?: number;
}

// —— 调度、覆盖率、批量与校验 ——

export interface ScheduleTask {
  id: number;
  name: string;
  enabled: boolean;
  schedule_kind: string;
  schedule_expr: string | null;
  schedule_valid: boolean;
  last_started_at: string | null;
  next_run_at: string | null;
  running: boolean;
}

export interface SchedulePayload {
  tasks: ScheduleTask[];
  now: string;
}

export interface CoveragePayload {
  dataset: string;
  code: string | null;
  from: string;
  to: string;
  calendar: string;
  expected: number;
  present: number;
  missing: string[];
  missing_count: number;
}

export interface BulkTaskResult {
  action: string;
  succeeded: number;
  failed: number;
  results: { id: number; ok: boolean; error?: string; run_id?: number }[];
}

export interface TaskValidationError {
  field: string;
  message: string;
  hint?: string;
}

export interface TaskValidation {
  ok: boolean;
  errors: TaskValidationError[];
}

export interface NewsSeedResult {
  created: { id: number; scope_key: string }[];
  skipped: string[];
  enabled_channels: number;
}

export interface RetentionReport {
  payloads: number;
  snapshots: number;
  news_articles: number;
  news_bodies: number;
  audit: number;
  changes: number;
  ticks: number;
  minutes: number;
  klines: number;
  task_rows: number;
  vacuumed: boolean;
  auto_vacuum: boolean;
}

// —— 端口目录 ——

export type CatalogSurface = "rpc" | "mcp" | "rest" | "ws";
export type CatalogStatus = "available" | "partial" | "missing";

export interface CatalogEntry {
  id: string;
  surface: CatalogSurface;
  port: string;
  family: string;
  status: CatalogStatus;
  channels: string[];
  note?: string;
}

export interface CatalogCounts {
  total: number;
  rpc: number;
  mcp: number;
  rest: number;
  ws: number;
  available: number;
  partial: number;
  missing: number;
  ports: Record<string, number>;
}

export interface CatalogPayload {
  entries: CatalogEntry[];
  counts: CatalogCounts;
}
export interface BackupFile {
  name: string;
  bytes: number;
  /** Unix 秒；按设备本地时区展示。 */
  modified: number;
}

export interface BackupList {
  directory: string;
  backups: BackupFile[];
}

export interface BackupCreated {
  name: string;
  path: string;
  bytes: number | null;
}

export interface RestoreResult {
  restored: string;
  safety: string;
  restart_recommended: boolean;
}
