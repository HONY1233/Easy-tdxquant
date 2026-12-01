// 驾驶舱、任务、运行记录域。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { del, get, post, put } from "@/lib/api-client";
import type { Overview, RunStatus, RunSummary, Task } from "@/lib/types";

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

export function useRuns(enabled: boolean) {
  return useQuery({
    queryKey: ["runs"],
    queryFn: async () => (await get<{ runs: RunSummary[] }>("/api/runs?limit=20")).runs,
    enabled,
    staleTime: 5_000,
    // Heartbeat writes every batch, so a live run is worth 2s; otherwise 10s.
    refetchInterval: (query) =>
      query.state.data?.some((run) => run.status === "running") ? 2_000 : 10_000,
  });
}

export interface TaskInput {
  name: string;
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

export function useTaskActions() {
  const client = useQueryClient();
  const invalidate = () => {
    void client.invalidateQueries({ queryKey: ["tasks"] });
    void client.invalidateQueries({ queryKey: ["runs"] });
    void client.invalidateQueries({ queryKey: ["overview"] });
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
    cancelRun: useMutation({
      mutationFn: (id: number) => post(`/api/runs/${id}/cancel`, {}),
      onSuccess: invalidate,
    }),
  };
}

export function statusLabel(status: RunStatus): string {
  return status === "running"
    ? "运行中"
    : status === "success"
      ? "正常"
      : status === "failed"
        ? "失败"
        : "已取消";
}
