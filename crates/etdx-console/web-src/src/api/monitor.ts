// 监控域：数据新鲜度、分片明细、调度、覆盖率、分类。
//
// 这些接口回答的是"数据还在更新吗"，与 /api/overview 的"进程还在跑吗"是两件事。
// 新鲜度以小时为单位，30 秒轮询足够；分片明细只在抽屉打开时按需拉。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "@/lib/api-client";
import type {
  CoveragePayload,
  DatasetsPayload,
  NewsSeedResult,
  RunShardDetail,
  SchedulePayload,
} from "@/lib/types";

export function useDatasets(enabled: boolean) {
  return useQuery({
    queryKey: ["datasets"],
    queryFn: () => get<DatasetsPayload>("/api/datasets"),
    enabled,
    staleTime: 15_000,
    refetchInterval: 30_000,
  });
}

export function useSchedule(enabled: boolean) {
  return useQuery({
    queryKey: ["schedule"],
    queryFn: () => get<SchedulePayload>("/api/schedule"),
    enabled,
    staleTime: 15_000,
    refetchInterval: 30_000,
  });
}

export function useCoverage(
  dataset: string | null,
  code: string | null,
  from: string,
  to: string,
  enabled: boolean,
) {
  return useQuery({
    queryKey: ["coverage", dataset, code, from, to],
    queryFn: () => {
      const params = new URLSearchParams({ from, to });
      if (code) params.set("code", code);
      return get<CoveragePayload>(
        `/api/datasets/${encodeURIComponent(dataset ?? "")}/coverage?${params.toString()}`,
      );
    },
    enabled: enabled && Boolean(dataset) && Boolean(from) && Boolean(to),
    staleTime: 30_000,
  });
}

/** `id === null` 时不发请求：抽屉关闭状态不该占一个 query。 */
export function useRunDetail(id: number | null) {
  return useQuery({
    queryKey: ["run-detail", id],
    queryFn: () => get<RunShardDetail>(`/api/runs/${id}`),
    enabled: id !== null,
    staleTime: 2_000,
    refetchInterval: (query) =>
      query.state.data?.run.status === "running" ? 2_000 : false,
  });
}

export function useNewsSeed() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => post<NewsSeedResult>("/api/news/seed", {}),
    onSuccess: () => {
      for (const key of ["tasks", "runs", "presets", "datasets", "overview", "schedule"]) {
        void client.invalidateQueries({ queryKey: [key] });
      }
    },
  });
}

export interface ClassificationStats {
  buckets: { category: string; count: number }[];
  unclassified: number;
}

export function useClassificationStats(enabled: boolean) {
  return useQuery({
    queryKey: ["classification-stats"],
    queryFn: () => get<ClassificationStats>("/api/news/classification"),
    enabled,
    staleTime: 30_000,
  });
}

export interface ClassifyResult {
  classified: number;
  fallback: number;
  remaining: number;
  rules: number;
  invalid_rules: [number, string][];
  rule_version: string;
}

export function useClassify() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: { limit?: number; all?: boolean }) =>
      post<ClassifyResult>("/api/news/classify", input),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["classification-stats"] });
      void client.invalidateQueries({ queryKey: ["datasets"] });
    },
  });
}
