// 「我的数据」：先按代码/名称找到一只票，再看它有哪些数据。
import { useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";

export interface StockHit {
  code: string;
  name: string | null;
}

export interface StockSearchResult {
  items: StockHit[];
  /** index = 有名称索引；code_only = 网关不可达，只能按代码。 */
  source: "index" | "code_only" | "empty";
}

export function useStockSearch(query: string) {
  const q = query.trim();
  return useQuery({
    queryKey: ["stock-search", q],
    queryFn: () =>
      get<StockSearchResult>(`/api/stocks/search?q=${encodeURIComponent(q)}&limit=8`),
    enabled: q.length >= 2,
    staleTime: 60_000,
  });
}

export interface SymbolDataset {
  key: string;
  label: string;
  rows: number;
  from: string | null;
  to: string | null;
}

export function useStockSummary(code: string | null) {
  return useQuery({
    queryKey: ["stock-summary", code],
    queryFn: () =>
      get<{ code: string; name: string | null; datasets: SymbolDataset[] }>(`/api/stocks/${code}`),
    enabled: Boolean(code),
    staleTime: 10_000,
  });
}

export interface RelatedNewsItem {
  id: number;
  title: string;
  published_at: string | null;
  source: string;
  category: string | null;
  url: string | null;
  summary: string | null;
}

export function useRelatedNews(keyword: string | null, limit = 5) {
  const q = keyword?.trim() ?? "";
  return useQuery({
    queryKey: ["related-news", q, limit],
    queryFn: async () =>
      (
        await get<{ items: RelatedNewsItem[] }>(
          `/api/data/news?keyword=${encodeURIComponent(q)}&limit=${limit}`,
        )
      ).items,
    enabled: q.length > 0,
    staleTime: 60_000,
  });
}

export interface CoverageBar {
  key: string;
  label: string;
  present: number;
  total: number;
}

export function useMarketCoverage() {
  return useQuery({
    queryKey: ["coverage"],
    queryFn: async () => (await get<{ items: CoverageBar[] }>("/api/coverage")).items,
    staleTime: 60_000,
  });
}
