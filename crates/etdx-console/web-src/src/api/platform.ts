// 数据集查询、SQL 探索台、MCP、审计、维护、新闻渠道域。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { del, get, post, put } from "@/lib/api-client";
import { buildQuery, type DatasetDef, type DatasetQuery } from "@/lib/datasets";
import type {
  AuditEntry,
  DatasetPage,
  McpCall,
  McpTool,
  NewsChannel,
  RetentionPolicy,
  SqlResult,
  SqlTableSchema,
} from "@/lib/types";

export function useDatasetPage(dataset: DatasetDef, query: DatasetQuery, enabled: boolean) {
  return useQuery({
    queryKey: ["dataset", dataset.kind, query],
    queryFn: async () => {
      const params = buildQuery(dataset, query);
      return get<DatasetPage>(`${dataset.endpoint}?${params.toString()}`);
    },
    enabled,
    staleTime: 0,
  });
}

// CSV 导出直接开浏览器下载：后端同参数返回 text/csv，前端不重复拼列。
export function csvUrl(dataset: DatasetDef, query: DatasetQuery): string {
  const params = buildQuery(dataset, query);
  params.set("format", "csv");
  return `${dataset.endpoint}?${params.toString()}`;
}

export function useSqlSchema() {
  return useQuery({
    queryKey: ["sql-schema"],
    queryFn: async () => (await get<{ tables: SqlTableSchema[] }>("/api/sql/schema")).tables,
    staleTime: 60_000,
  });
}

export function runSql(sql: string): Promise<SqlResult> {
  return post<SqlResult>("/api/sql", { sql });
}

export function rpcCall(method: string, params: Record<string, unknown>): Promise<unknown> {
  return post<unknown>("/api/rpc", { method, params });
}

export function useMcpTools(enabled: boolean) {
  return useQuery({
    queryKey: ["mcp-tools"],
    queryFn: async () => (await get<{ tools: McpTool[] }>("/api/mcp/tools")).tools,
    enabled,
    staleTime: 30_000,
  });
}

export function useMcpCalls(enabled: boolean) {
  return useQuery({
    queryKey: ["mcp-calls"],
    queryFn: async () => (await get<{ items: McpCall[] }>("/api/mcp/calls")).items,
    enabled,
    staleTime: 5_000,
    refetchInterval: 10_000,
  });
}

export function useMcpToggle() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ name, enabled }: { name: string; enabled: boolean }) =>
      post(`/api/mcp/tools/${encodeURIComponent(name)}/toggle`, { enabled }),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["mcp-tools"] }),
  });
}

export function useAudit(filters: { actor?: string; action?: string }, enabled: boolean) {
  return useQuery({
    queryKey: ["audit", filters],
    queryFn: async () => {
      const params = new URLSearchParams();
      if (filters.actor) params.set("actor", filters.actor);
      if (filters.action) params.set("action", filters.action);
      const suffix = params.toString();
      return (await get<{ items: AuditEntry[] }>(`/api/audit${suffix ? `?${suffix}` : ""}`)).items;
    },
    enabled,
    staleTime: 15_000,
  });
}

export function useNewsChannels(enabled: boolean) {
  return useQuery({
    queryKey: ["news-channels"],
    queryFn: async () => (await get<{ items: NewsChannel[] }>("/api/news/channels")).items,
    enabled,
    staleTime: 30_000,
  });
}

export function useNewsChannelActions() {
  const client = useQueryClient();
  const invalidate = () => {
    void client.invalidateQueries({ queryKey: ["news-channels"] });
    void client.invalidateQueries({ queryKey: ["overview"] });
  };
  return {
    upsert: useMutation({
      mutationFn: (channel: Omit<NewsChannel, "key" | "updated_at">) =>
        post("/api/news/channels", channel),
      onSuccess: invalidate,
    }),
    toggle: useMutation({
      mutationFn: ({ source, channel_id, enabled }: { source: string; channel_id: number; enabled: boolean }) =>
        post(`/api/news/channels/${encodeURIComponent(source)}/${channel_id}/toggle`, { enabled }),
      onSuccess: invalidate,
    }),
    remove: useMutation({
      mutationFn: ({ source, channel_id }: { source: string; channel_id: number }) =>
        del(`/api/news/channels/${encodeURIComponent(source)}/${channel_id}`),
      onSuccess: invalidate,
    }),
  };
}

export function useRetention() {
  return useQuery({
    queryKey: ["retention"],
    queryFn: async () => (await get<{ policy: RetentionPolicy }>("/api/maintenance/policy")).policy,
    staleTime: 60_000,
  });
}

export function usePrune() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () =>
      post<{ policy: RetentionPolicy; report: import("@/lib/types").RetentionReport }>(
        "/api/maintenance/prune",
        {},
      ),
    onSuccess: () => {
      for (const key of ["overview", "retention", "datasets", "tasks", "runs"]) {
        void client.invalidateQueries({ queryKey: [key] });
      }
    },
  });
}

/// Partial retention update: only the supplied windows are written.
export function useUpdateRetention() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (update: Partial<RetentionPolicy>) =>
      put<{ policy: RetentionPolicy }>("/api/maintenance/policy", update),
    onSuccess: () => void client.invalidateQueries({ queryKey: ["retention"] }),
  });
}
