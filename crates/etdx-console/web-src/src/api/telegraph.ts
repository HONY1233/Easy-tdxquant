// 财联社 7×24 电报：走控制台 REST 代理到内嵌网关 news.cls_telegraph。
// 分页游标是上一页最旧一条的 Unix 秒 next_last_time，向后翻更早的电报。
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";

export interface TelegraphStock {
  code: string;
  name: string;
  change_percent: number | null;
}

export interface TelegraphItem {
  id: string;
  title: string;
  brief: string;
  content: string;
  published_at: string;
  timestamp: number;
  level: string;
  category: string;
  type: number | null;
  share_url: string;
  url: string;
  is_top: boolean;
  is_ad: boolean;
  is_important: boolean;
  reading_num: number | null;
  share_num: number | null;
  stocks: TelegraphStock[];
  subjects: string[];
  images: string[];
}

export interface TelegraphPage {
  category: string;
  rn: number;
  next_last_time: number | null;
  items: TelegraphItem[];
}

export const TELEGRAPH_CATEGORIES = [
  { value: "", label: "全部" },
  { value: "red", label: "加红" },
  { value: "announcement", label: "公司" },
  { value: "watch", label: "看盘" },
  { value: "hk_us", label: "港美股" },
  { value: "fund", label: "基金" },
  { value: "remind", label: "提醒" },
] as const;

export function telegraphCategoryLabel(value: string): string {
  return TELEGRAPH_CATEGORIES.find((item) => item.value === value)?.label ?? value;
}

export function useTelegraph(category: string, rn = 20) {
  return useInfiniteQuery({
    queryKey: ["telegraph", category, rn],
    queryFn: ({ pageParam }) => {
      const params = new URLSearchParams({ category, rn: String(rn) });
      if (pageParam !== null) params.set("last_time", String(pageParam));
      return get<TelegraphPage>(`/api/news/telegraph?${params.toString()}`);
    },
    initialPageParam: null as number | null,
    getNextPageParam: (lastPage) =>
      lastPage.items.length > 0 && lastPage.next_last_time
        ? lastPage.next_last_time
        : undefined,
    staleTime: 15_000,
  });
}

export interface TelegraphStatus {
  min_interval_ms: number;
  jitter_percent: number;
  max_retries: number;
  retry_base_delay_ms: number;
  cooldown_ms: number;
  completed_requests: number;
  retries: number;
  consecutive_failures: number;
  cooldown_remaining_ms: number;
  last_success_at: number | null;
  last_error_at: number | null;
  last_error: string | null;
}

export function useTelegraphStatus(enabled = true) {
  return useQuery({
    queryKey: ["telegraph-status"],
    queryFn: () => get<TelegraphStatus>("/api/news/telegraph/status"),
    enabled,
    staleTime: 10_000,
    refetchInterval: 15_000,
  });
}

export interface SinaLiveItem {
  id: string;
  title: string;
  brief: string;
  content: string;
  published_at: string;
  url: string;
  stocks: TelegraphStock[];
  tags: string[];
}

export interface SinaLivePage {
  page: number;
  rn: number;
  next_page: number | null;
  items: SinaLiveItem[];
}

export function useSinaLive(rn = 20, enabled = true) {
  return useInfiniteQuery({
    queryKey: ["sina-live", rn],
    queryFn: ({ pageParam }) =>
      get<SinaLivePage>(`/api/news/sina?page=${pageParam}&rn=${rn}`),
    initialPageParam: 1,
    getNextPageParam: (lastPage) => lastPage.next_page ?? undefined,
    enabled,
    staleTime: 15_000,
  });
}

export function useSinaStatus(enabled = true) {
  return useQuery({
    queryKey: ["sina-status"],
    queryFn: () => get<TelegraphStatus>("/api/news/sina/status"),
    enabled,
    staleTime: 10_000,
    refetchInterval: 15_000,
  });
}

export interface TelegraphHistoryFilters {
  source: string;
  category: string;
  news_category: string;
  keyword: string;
  from: string;
  to: string;
  limit?: number;
  offset?: number;
}

export interface NewsCategoryOption {
  code: string;
  parent: string | null;
  name: string;
  level: number;
  applies_to: string;
}

export function useNewsCategories(enabled = true) {
  return useQuery({
    queryKey: ["news-categories"],
    queryFn: async () =>
      (await get<{ items: NewsCategoryOption[] }>("/api/news/categories")).items,
    enabled,
    staleTime: 5 * 60_000,
  });
}

export interface TelegraphHistoryItem {
  id: number;
  rec_id: string;
  source: string;
  category: string;
  news_category: string | null;
  importance: number;
  title: string;
  published_at: string | null;
  summary: string | null;
  url: string | null;
  first_seen_at: string;
  last_seen_at: string;
  has_body: boolean;
  stocks?: TelegraphStock[];
}

export interface TelegraphHistoryPage {
  items: TelegraphHistoryItem[];
  total: number;
  limit: number;
  offset: number;
}

export function useTelegraphHistory(filters: TelegraphHistoryFilters, enabled = true) {
  return useQuery({
    queryKey: ["telegraph-history", filters],
    queryFn: () => {
      const params = new URLSearchParams();
      if (filters.source) params.set("source", filters.source);
      if (filters.category) params.set("category", filters.category);
      if (filters.news_category) params.set("news_category", filters.news_category);
      if (filters.keyword) params.set("keyword", filters.keyword);
      if (filters.from) params.set("from", filters.from);
      if (filters.to) params.set("to", filters.to);
      params.set("limit", String(filters.limit ?? 50));
      params.set("offset", String(filters.offset ?? 0));
      return get<TelegraphHistoryPage>(`/api/news/telegraph/history?${params.toString()}`);
    },
    enabled,
    staleTime: 10_000,
  });
}

export interface TelegraphDetail {
  id: number;
  rec_id: string;
  source: string;
  category: string;
  news_category: string | null;
  importance: number;
  title: string;
  published_at: string | null;
  summary: string | null;
  content: string | null;
  url: string | null;
  first_seen_at: string;
  last_seen_at: string;
  body_fetched_at: string | null;
  stocks?: TelegraphStock[];
}

export function useTelegraphDetail(id: number | null) {
  return useQuery({
    queryKey: ["telegraph-detail", id],
    queryFn: () => get<TelegraphDetail>(`/api/news/telegraph/${id}`),
    enabled: id !== null,
    staleTime: 30_000,
  });
}
