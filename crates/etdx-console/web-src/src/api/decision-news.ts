// 决策台 P2 只读新闻/电报上下文：只读取本地已落库新闻，不参与规则计算。
import { useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";

export interface DecisionNewsItem {
  id: number;
  source: string;
  scope_key: string;
  title: string;
  published_at: string | null;
  summary: string | null;
  url: string | null;
  category: string;
  news_category: string | null;
  importance: number;
  sentiment: number | null;
  kind: string;
  has_body: boolean;
}

export interface DecisionNewsPayload {
  trade_date: string;
  items: DecisionNewsItem[];
  total: number;
  returned: number;
  counts: {
    by_category: { category: string; count: number }[];
  };
  policy: {
    read_only: boolean;
    external_model: boolean;
    orders: boolean;
    note: string;
  };
  disclaimer: string;
}

export function useDecisionNews(date?: string) {
  return useQuery({
    queryKey: ["decision-news", date ?? ""],
    queryFn: () =>
      get<DecisionNewsPayload>(
        `/api/decision/news?date=${encodeURIComponent(date ?? "")}&limit=6`,
      ),
    enabled: Boolean(date),
    staleTime: 30_000,
  });
}
