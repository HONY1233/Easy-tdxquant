// 会话体系已移除：控制台只监听本机回环，无登录。
// health 仍用于版本展示与离线检测。
import { useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";
import type { Health } from "@/lib/types";

export function useHealth() {
  return useQuery({
    queryKey: ["health"],
    queryFn: () => get<Health>("/api/health"),
    staleTime: 30_000,
    refetchInterval: 30_000,
    retry: 1,
  });
}
