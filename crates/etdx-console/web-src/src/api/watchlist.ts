// 自选池域：实时行情面板要订阅的代码，也是逐笔数据保留更久的依据。
//
// 代码在后端已归一化为 `{exchange}{code}`（与 trade_ticks.code 同一形式），
// 所以这里不做任何格式处理——两处各转一次，迟早会转出两种形式。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { del, get, post } from "@/lib/api-client";

export interface WatchEntry {
  code: string;
  note: string | null;
}

export interface WatchlistPayload {
  codes: WatchEntry[];
  /** 实时通道能容纳的代码数；未挂载行情端点时为 null */
  capacity: number | null;
  /** 启动时是否预留了行情连接（--stream-conns > 0） */
  mounted: boolean;
}

export function useWatchlist() {
  return useQuery({
    queryKey: ["watchlist"],
    queryFn: () => get<WatchlistPayload>("/api/watchlist"),
    staleTime: 30_000,
  });
}

export function useAddWatchCode() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: { code: string; note?: string }) =>
      post<{ code: string; created: boolean }>("/api/watchlist", input),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["watchlist"] });
    },
  });
}

export function useRemoveWatchCode() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (code: string) => del<{ code: string; removed: boolean }>(`/api/watchlist/${code}`),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: ["watchlist"] });
    },
  });
}
