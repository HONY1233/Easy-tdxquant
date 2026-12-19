// 驾驶舱、任务、运行记录域。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { del, get, post, put } from "@/lib/api-client";
import type {
  BulkTaskResult,
  Overview,
  RunsPayload,
  RunStatus,
  Task,
  TaskValidation,
} from "@/lib/types";

export function useOverview() {
  return useQuery({
    queryKey: ["overview"],
    queryFn: () => get<Overview>("/api/overview"),
    staleTime: 10_000,
    refetchInterval: 15_000,
  });
}

export interface MethodsPayload {
  /** 网关签名白名单；写进任务的方法名必须落在这个集合里 */
  methods: string[];
  websocket_only?: string[];
}

/** 方法白名单随进程固定，不必重取。 */
export function useMethods() {
  return useQuery({
    queryKey: ["methods"],
    queryFn: () => get<MethodsPayload>("/api/methods"),
    staleTime: Infinity,
  });
}

export function useTasks(enabled: boolean) {
  return useQuery({
    queryKey: ["tasks"],
    queryFn: async () => (await get<{ tasks: Task[] }>("/api/tasks")).tasks,
    enabled,
    staleTime: 10_000,
    refetchInterval: 15_000,
  });
}

export interface RunFilters {
  task_id?: number;
  status?: RunStatus | "";
  trigger?: string;
  /** UTC ISO lower bound or YYYY-MM-DD; backend normalizes. */
  from?: string;
  /** UTC ISO upper bound or YYYY-MM-DD; backend normalizes. */
  to?: string;
  limit?: number;
  offset?: number;
}

function runsQuery(filters: RunFilters): string {
  const params = new URLSearchParams();
  if (filters.task_id !== undefined) params.set("task_id", String(filters.task_id));
  if (filters.status) params.set("status", filters.status);
  if (filters.trigger) params.set("trigger", filters.trigger);
  if (filters.from) params.set("from", filters.from);
  if (filters.to) params.set("to", filters.to);
  params.set("limit", String(filters.limit ?? 50));
  if (filters.offset) params.set("offset", String(filters.offset));
  return params.toString();
}

export function useRunList(enabled: boolean, filters: RunFilters = {}) {
  return useQuery({
    queryKey: ["runs", filters],
    queryFn: () => get<RunsPayload>(`/api/runs?${runsQuery(filters)}`),
    enabled,
    staleTime: 5_000,
    // Heartbeat writes every batch, so a live run is worth 2s; otherwise 10s.
    refetchInterval: (query) =>
      query.state.data?.runs.some((run) => run.status === "running") ? 2_000 : 10_000,
  });
}

/** 兼容旧调用方：只关心最近运行数组时直接取 `data`。 */
export function useRuns(enabled: boolean, filters: RunFilters = {}) {
  const query = useRunList(enabled, { limit: 20, ...filters });
  return { ...query, data: query.data?.runs };
}

export interface TaskInput {
  name: string;
  port: number;
  dataset: string;
  method: string;
  /** 直接发对象：后端把 params 解析成 JSON 对象，传字符串会被 400 拒绝 */
  params: Record<string, unknown>;
  mode: string;
  schedule_kind: string;
  schedule_expr: string | null;
  shard_size: number;
  concurrency: number;
  timeout_ms: number;
  retry: number;
  watermark_type?: string | null;
  overlap_days?: number | null;
  max_pages?: number | null;
  max_records?: number | null;
  retention_days?: number | null;
}

/** 新建/编辑抽屉的字段级预检；不写数据库。 */
export function validateTask(input: TaskInput): Promise<TaskValidation> {
  return post<TaskValidation>("/api/tasks/validate", input);
}

export type BulkAction = "enable" | "disable" | "run" | "delete";

export function useTaskActions() {
  const client = useQueryClient();
  const invalidate = () => {
    void client.invalidateQueries({ queryKey: ["tasks"] });
    void client.invalidateQueries({ queryKey: ["runs"] });
    void client.invalidateQueries({ queryKey: ["overview"] });
    void client.invalidateQueries({ queryKey: ["presets"] });
    void client.invalidateQueries({ queryKey: ["datasets"] });
    void client.invalidateQueries({ queryKey: ["schedule"] });
  };
  return {
    create: useMutation({
      mutationFn: (input: TaskInput) => post<{ id: number }>("/api/tasks", input),
      onSuccess: invalidate,
    }),
    update: useMutation({
      mutationFn: ({ id, input }: { id: number; input: TaskInput }) =>
        put<Task>(`/api/tasks/${id}`, input),
      onSuccess: invalidate,
    }),
    remove: useMutation({
      mutationFn: (id: number) => del<{ id: number; deleted: boolean }>(`/api/tasks/${id}`),
      onSuccess: invalidate,
    }),
    toggle: useMutation({
      mutationFn: ({ id, enabled }: { id: number; enabled: boolean }) =>
        post(`/api/tasks/${id}/toggle`, { enabled }),
      onSuccess: invalidate,
    }),
    runNow: useMutation({
      mutationFn: (id: number) => post<{ run_id: number }>(`/api/tasks/${id}/run`, {}),
      onSuccess: invalidate,
    }),
    bulk: useMutation({
      mutationFn: ({ action, ids }: { action: BulkAction; ids: number[] }) =>
        post<BulkTaskResult>("/api/tasks/bulk", { action, ids }),
      onSuccess: invalidate,
    }),
    cancelRun: useMutation({
      mutationFn: (id: number) => post(`/api/runs/${id}/cancel`, {}),
      onSuccess: invalidate,
    }),
    pauseRun: useMutation({
      mutationFn: (id: number) => post(`/api/runs/${id}/pause`, {}),
      onSuccess: invalidate,
    }),
    resumeRun: useMutation({
      mutationFn: (id: number) => post<{ run_id: number }>(`/api/runs/${id}/resume`, {}),
      onSuccess: invalidate,
    }),
  };
}

export function statusLabel(status: RunStatus): string {
  switch (status) {
    case "running":
      return "运行中";
    case "success":
      return "正常";
    case "failed":
      return "失败";
    case "paused":
      return "已暂停";
    case "cancelled":
      return "已取消";
    default:
      return status;
  }
}
