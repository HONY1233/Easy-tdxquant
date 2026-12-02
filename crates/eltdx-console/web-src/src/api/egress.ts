// 接出开关：页面只认“给谁用”，不认 REST/WS 这些词；通道与设置的映射留在后端。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, put } from "@/lib/api-client";

export interface EgressChannel {
  enabled: boolean;
  base_url?: string;
  url?: string;
  capacity?: number;
  reserved_connections?: number;
}

export interface EgressSnapshot {
  rest: EgressChannel;
  csv: EgressChannel;
  stream: EgressChannel;
  quotes: EgressChannel;
  mcp: EgressChannel;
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
