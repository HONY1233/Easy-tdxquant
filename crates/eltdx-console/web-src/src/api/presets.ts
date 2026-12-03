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

export interface Preset {
  id: string;
  name: string;
  task_count: number;
  enabled_count: number;
  enabled: boolean;
  task_ids: number[];
  facets: PresetFacet[];
}

export function usePresets() {
  return useQuery({
    queryKey: ["presets"],
    queryFn: async () => (await get<{ presets: Preset[] }>("/api/presets")).presets,
    staleTime: 10_000,
  });
}

export function usePresetToggle() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) =>
      put<{ id: string; enabled: boolean; changed: number }>(`/api/presets/${id}`, { enabled }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["presets"] });
      void client.invalidateQueries({ queryKey: ["tasks"] });
    },
  });
}
