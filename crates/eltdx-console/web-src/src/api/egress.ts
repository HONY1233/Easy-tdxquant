// 接出开关：页面只认“给谁用”，不认 REST/WS 这些词；通道与设置的映射留在后端。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, put } from "@/lib/api-client";

export interface EgressChannel {
  enabled: boolean;
  base_url?: string;
  url?: string;
  ticket_url?: string;
  capacity?: number;
  reserved_connections?: number;
  /** 近 7 天调用次数；MCP 走 stdio，控制台看不到，返回 null。 */
  calls_7d?: number | null;
}

export interface EgressSnapshot {
  rest: EgressChannel;
  csv: EgressChannel;
  stream: EgressChannel;
  quotes: EgressChannel;
  mcp: EgressChannel;
  /** 每分钟每个 IP 的接出预算；旧后端不返回时按 60 显示。 */
  rate_limit?: { per_minute: number; scope: string };
}

export type EgressChannelName = "rest" | "csv" | "stream" | "quotes" | "mcp";

export function useEgress() {
  return useQuery({
    queryKey: ["egress"],
    queryFn: () => get<EgressSnapshot>("/api/egress"),
    staleTime: 10_000,
  });
}

export function useEgressToggle() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ channel, enabled }: { channel: EgressChannelName; enabled: boolean }) =>
      put<{ channel: string; enabled: boolean }>(`/api/egress/${channel}`, { enabled }),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["egress"] }),
  });
}

export function useEgressRateLimit() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (perMinute: number) =>
      put<{ applied: string[]; restart_required: string[] }>("/api/settings", {
        items: { "egress.rate_limit": perMinute },
      }),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["egress"] }),
  });
}
