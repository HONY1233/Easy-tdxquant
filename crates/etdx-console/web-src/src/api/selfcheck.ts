// 自检：报告数据库 / 数据源 / 备份是否正常，并给出安全的一键修复动作。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "@/lib/api-client";

export type SelfCheckStatus = "ok" | "warn" | "fail";
export type SelfCheckFix = "gateway" | "clear_cache" | "backup";

export interface SelfCheckItem {
  id: string;
  label: string;
  status: SelfCheckStatus;
  detail: string;
  hint: string | null;
  fix: SelfCheckFix | null;
}

export interface SelfCheckPayload {
  ok: boolean;
  checked_at: string;
  items: SelfCheckItem[];
}

export function useSelfCheck() {
  return useQuery({
    queryKey: ["selfcheck"],
    queryFn: () => get<SelfCheckPayload>("/api/selfcheck"),
    staleTime: 30_000,
    refetchOnWindowFocus: false,
  });
}

export function useSelfCheckFix() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (action: SelfCheckFix) =>
      post<{ action: string; ok: boolean; message: string }>("/api/selfcheck/fix", { action }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["selfcheck"] });
      void client.invalidateQueries({ queryKey: ["backups"] });
    },
  });
}
