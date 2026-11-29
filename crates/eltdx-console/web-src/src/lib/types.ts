// 全部后端端点的类型定义。字段逐一对照 crates/eltdx-console 的 handler 输出。
// 数据集行不写死 interface：列模型集中在 datasets.ts，行按 Record 渲染，
// 后端加字段前端自动可见。

export interface Health {
  service: string;
  version: string;
  schema_version: number;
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
export type RunStatus = "running" | "success" | "failed" | "cancelled";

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
  /** 对外名称，带 `eltdx_` 前缀 */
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
  [key: string]: unknown;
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
