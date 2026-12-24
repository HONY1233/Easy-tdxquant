// 个股工作台的本地行情读取：只用已落库的 K 线、分时与快照，不自动触网。
import { useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";

export interface LocalKline {
  code: string;
  source: string;
  period: string;
  adjust: string;
  trade_date: string;
  open: number | null;
  high: number | null;
  low: number | null;
  close: number | null;
  volume: number | null;
  amount: number | null;
}

export interface LocalMinute {
  code: string;
  trade_date: string;
  minute: string | number;
  price: number | null;
  volume: number | null;
  amount: number | null;
  avg_price: number | null;
}

export interface LocalQuote {
  code: string;
  ts: string;
  price: number | null;
  pre_close: number | null;
  open: number | null;
  high: number | null;
  low: number | null;
  volume: number | null;
  amount: number | null;
}

/** 历史 K 线按交易日升序返回，最多取 limit 根；period 为 day / week / month。 */
export function useLocalKlines(code: string | null, limit = 60, period = "day") {
  return useQuery({
    queryKey: ["stock-workbench", "klines", code, limit, period],
    queryFn: async () => {
      const payload = await get<{ items: LocalKline[] }>(
        `/api/data/klines?code=${encodeURIComponent(code ?? "")}&period=${encodeURIComponent(period)}&limit=${limit}`,
      );
      return [...(payload.items ?? [])].sort((a, b) => a.trade_date.localeCompare(b.trade_date));
    },
    enabled: Boolean(code),
    staleTime: 60_000,
  });
}

/** 取最新交易日分时并按分钟升序，避免把多日分时拼成一条线。 */
export function latestMinuteSession(items: LocalMinute[]): {
  trade_date: string | null;
  rows: LocalMinute[];
} {
  if (items.length === 0) return { trade_date: null, rows: [] };
  const latestDate = items
    .map((item) => item.trade_date)
    .filter(Boolean)
    .sort()
    .at(-1);
  if (!latestDate) return { trade_date: null, rows: [] };
  return {
    trade_date: latestDate,
    rows: items
      .filter((item) => item.trade_date === latestDate)
      .sort((a, b) => String(a.minute).localeCompare(String(b.minute), undefined, { numeric: true })),
  };
}

export function useLocalMinutes(code: string | null, limit = 500) {
  return useQuery({
    queryKey: ["stock-workbench", "minutes", code, limit],
    queryFn: async () => {
      const payload = await get<{ items: LocalMinute[] }>(
        `/api/data/minutes?code=${encodeURIComponent(code ?? "")}&limit=${limit}`,
      );
      return latestMinuteSession(payload.items ?? []);
    },
    enabled: Boolean(code),
    staleTime: 60_000,
  });
}

export function useLocalQuote(code: string | null) {
  return useQuery({
    queryKey: ["stock-workbench", "quote", code],
    queryFn: async () => {
      const payload = await get<{ items: LocalQuote[] }>(
        `/api/data/quotes?code=${encodeURIComponent(code ?? "")}&limit=1`,
      );
      return payload.items?.[0] ?? null;
    },
    enabled: Boolean(code),
    staleTime: 30_000,
  });
}

export function staleDays(value: string | null | undefined): number | null {
  if (!value) return null;
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return null;
  return Math.floor((Date.now() - parsed.getTime()) / 86_400_000);
}
