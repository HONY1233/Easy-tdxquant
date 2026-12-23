// 运行设置：页面只按 key 读写声明过的项，未知 key 由后端拒绝。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, put } from "@/lib/api-client";

export interface SettingItem {
  key: string;
  value: unknown;
  type: "bool" | "int" | "enum" | string;
  restart_required: boolean;
}

export interface SettingsSnapshot {
  items: SettingItem[];
  restart_pending: boolean;
}

export function useSettings() {
  return useQuery({
    queryKey: ["settings"],
    queryFn: () => get<SettingsSnapshot>("/api/settings"),
    staleTime: 10_000,
  });
}

export function useUpdateSettings() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (items: Record<string, unknown>) =>
      put<{ applied: string[]; restart_required: string[] }>("/api/settings", { items }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["settings"] });
      void client.invalidateQueries({ queryKey: ["decision", "llm", "status"] });
    },
  });
}

export function settingValue(snapshot: SettingsSnapshot | undefined, key: string): unknown {
  return snapshot?.items.find((item) => item.key === key)?.value;
}

export interface RestartResult {
  status: string;
  // 重启后实际会使用的端口：端口改动就是靠这一步生效的。
  port: number;
}

export function useRestartConsole() {
  return useMutation({
    mutationFn: () => post<RestartResult>("/api/console/restart"),
  });
}
