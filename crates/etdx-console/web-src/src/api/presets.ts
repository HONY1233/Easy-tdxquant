// 采集套餐：一个开关控制一类任务；高级编辑器仍是任务的唯一真源。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, put } from "@/lib/api-client";

export interface PresetFacet {
  id: string;
  name: string;
  task_count: number;
  enabled_count: number;
  enabled: boolean;
}

export interface PresetCoverage {
  symbols: number | null;
  /** 标的全集未知，暂为 null。 */
  percent: number | null;
  freshness_at: string | null;
  rows_today: number;
  datasets: { total: number; fresh: number; stale: number; dead: number; unknown: number };
}

export type PresetSpeed = "steady" | "fast" | "safe";

export interface Preset {
  id: string;
  name: string;
  task_count: number;
  enabled_count: number;
  enabled: boolean;
  task_ids: number[];
  facets: PresetFacet[];
  coverage?: PresetCoverage;
  speed?: PresetSpeed;
}

export function usePresets() {
  return useQuery({
    queryKey: ["presets"],
    queryFn: async () => (await get<{ presets: Preset[] }>("/api/presets")).presets,
    staleTime: 10_000,
  });
}

function invalidatePreset(client: ReturnType<typeof useQueryClient>) {
  for (const key of ["presets", "tasks", "runs", "datasets", "overview", "schedule"]) {
    void client.invalidateQueries({ queryKey: [key] });
  }
}

export function usePresetToggle() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) =>
      put<{ id: string; enabled: boolean; changed: number }>(`/api/presets/${id}`, { enabled }),
    onSuccess: () => invalidatePreset(client),
  });
}

export function usePresetSpeed() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, speed }: { id: string; speed: PresetSpeed }) =>
      put<{ id: string; speed: PresetSpeed; shard_size: number; concurrency: number; changed: number }>(
        `/api/presets/${id}`,
        { speed },
      ),
    onSuccess: () => invalidatePreset(client),
  });
}
