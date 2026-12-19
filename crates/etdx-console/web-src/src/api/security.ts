// 局域网访问与持久令牌。令牌只在创建/重置时返回一次，之后只有哈希。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, put } from "@/lib/api-client";

export interface SecuritySnapshot {
  remote: boolean;
  active_remote: boolean;
  token_set: boolean;
  port: number;
  requires_restart: boolean;
}

export function useSecurity() {
  return useQuery({
    queryKey: ["security"],
    queryFn: () => get<SecuritySnapshot>("/api/security"),
    staleTime: 10_000,
  });
}

export function useSetRemote() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (remote: boolean) =>
      put<{ remote: boolean; token?: string | null; requires_restart: boolean }>(
        "/api/security/remote",
        { remote },
      ),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["security"] }),
  });
}

export function useRotateToken() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => post<{ token: string; requires_restart: boolean }>("/api/security/token"),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["security"] }),
  });
}
