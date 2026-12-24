// 巨潮资讯公告：控制台代理公开披露接口，本地缓存元数据并按需缓存 PDF。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "@/lib/api-client";

export interface CninfoCompany {
  code: string;
  name: string;
  pinyin: string;
  category: string;
  org_id: string;
  exchange: string;
  delisted: boolean;
  updated_at?: string;
}

export interface CninfoAnnouncement {
  announcement_id: string;
  code: string;
  sec_name: string;
  org_id: string;
  title: string;
  published_at: string;
  timestamp_ms: number;
  category: string | null;
  column_id: string | null;
  page_column: string | null;
  announcement_type: string | null;
  pdf_url: string | null;
  detail_url: string;
  adjunct_size: number | null;
  adjunct_type: string | null;
  content_hash: string | null;
  first_seen_at: string;
  last_seen_at: string;
  run_id: number | null;
}

export interface CninfoAnnouncementsResponse {
  source: "cache" | "remote";
  code: string;
  company: CninfoCompany | null;
  items: CninfoAnnouncement[];
  total: number;
  page: number;
  page_size: number;
  has_more: boolean;
  stats?: {
    inserted: number;
    updated: number;
    unchanged: number;
  };
}

export interface CninfoStatus {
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
  pdf_timeout_ms: number;
  daily_request_budget: number;
  max_pages_per_query: number;
  cache_entries: number;
  cache_bytes: number;
  company_count: number;
  announcement_count: number;
  irm_question_count: number;
  profile_count: number;
  datacenter_record_count: number;
}

export interface CninfoAnnouncementParams {
  code: string;
  q?: string;
  category?: string;
  announcement_type?: string;
  from?: string;
  to?: string;
  page?: number;
  page_size?: number;
  source?: "auto" | "cache" | "remote";
}

export interface CninfoSyncRequest {
  code: string;
  org_id?: string;
  column?: string;
  from?: string;
  to?: string;
  category?: string;
  keyword?: string;
  page_size?: number;
  max_pages?: number;
}

export interface CninfoSyncResponse {
  source: "remote";
  company: CninfoCompany;
  pages: number;
  fetched: number;
  stats: {
    inserted: number;
    updated: number;
    unchanged: number;
  };
}

function announcementParams(params: CninfoAnnouncementParams): string {
  const search = new URLSearchParams();
  search.set("code", params.code.trim());
  if (params.q?.trim()) search.set("q", params.q.trim());
  if (params.category?.trim()) search.set("category", params.category.trim());
  if (params.announcement_type?.trim()) {
    search.set("announcement_type", params.announcement_type.trim());
  }
  if (params.from?.trim()) search.set("from", params.from.trim());
  if (params.to?.trim()) search.set("to", params.to.trim());
  if (params.page && params.page > 0) search.set("page", String(params.page));
  if (params.page_size) search.set("page_size", String(params.page_size));
  search.set("source", params.source ?? "auto");
  return search.toString();
}

export function useCninfoCompanies(q: string, enabled = true) {
  return useQuery({
    queryKey: ["cninfo", "companies", q],
    queryFn: async () =>
      (
        await get<{ source: string; items: CninfoCompany[] }>(
          `/api/cninfo/companies?q=${encodeURIComponent(q.trim())}&limit=10`,
        )
      ).items,
    enabled: enabled && q.trim().length >= 2,
    staleTime: 60_000,
  });
}

export function useCninfoAnnouncements(params: CninfoAnnouncementParams, enabled = true) {
  return useQuery({
    queryKey: [
      "cninfo",
      "announcements",
      params.code,
      params.q ?? "",
      params.category ?? "",
      params.announcement_type ?? "",
      params.from ?? "",
      params.to ?? "",
      params.page ?? 1,
      params.page_size ?? 20,
      params.source ?? "auto",
    ],
    queryFn: () =>
      get<CninfoAnnouncementsResponse>(
        `/api/cninfo/announcements?${announcementParams(params)}`,
      ),
    enabled: enabled && params.code.trim().length > 0,
    staleTime: 15_000,
  });
}

export function useCninfoStatus(enabled = true) {
  return useQuery({
    queryKey: ["cninfo", "status"],
    queryFn: () => get<CninfoStatus>("/api/cninfo/status"),
    enabled,
    staleTime: 10_000,
    refetchInterval: 15_000,
  });
}

export function useSyncCninfoAnnouncements() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: CninfoSyncRequest) =>
      post<CninfoSyncResponse>("/api/cninfo/announcements/sync", request),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["cninfo"] });
    },
  });
}

export interface CninfoTaskResponse {
  created: boolean;
  id: number;
  enabled?: boolean;
  message?: string;
  task?: unknown;
}

export function useCreateCninfoTask() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: {
      code: string;
      dataset?: "announcements" | "irm" | "profile" | "datacenter";
      datacenter_dataset?: string;
      from?: string;
      to?: string;
      keyword?: string;
      page_size?: number;
      schedule_kind?: string;
      schedule_expr?: string;
      enabled?: boolean;
      max_pages?: number;
    }) => post<CninfoTaskResponse>("/api/cninfo/tasks", request),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["tasks"] });
      void queryClient.invalidateQueries({ queryKey: ["overview"] });
      void queryClient.invalidateQueries({ queryKey: ["cninfo"] });
    },
  });
}

export interface CninfoIrmQuestion {
  question_id: string;
  code: string;
  sec_name: string;
  question: string;
  answer: string;
  answered: boolean;
  asked_at: string;
  answered_at: string;
  asked_ms: number;
  answered_ms: number;
  source_url: string;
  first_seen_at: string;
  last_seen_at: string;
  run_id: number | null;
}

export interface CninfoIrmQuestionsResponse {
  source: "cache" | "remote";
  code: string;
  company: CninfoCompany | null;
  items: CninfoIrmQuestion[];
  total: number;
  page: number;
  page_size: number;
  has_more: boolean;
  stats?: {
    inserted: number;
    updated: number;
    unchanged: number;
  };
}

export interface CninfoIrmParams {
  code: string;
  q?: string;
  answered?: boolean;
  from?: string;
  to?: string;
  page?: number;
  page_size?: number;
  source?: "auto" | "cache" | "remote";
}

export interface CninfoIrmSyncRequest {
  code: string;
  org_id?: string;
  from?: string;
  to?: string;
  keyword?: string;
  page_size?: number;
  max_pages?: number;
}

export interface CninfoProfile {
  code: string;
  name: string;
  short_name: string;
  full_name: string;
  org_id: string;
  stock_type: string;
  industry: string;
  market: string;
  website: string;
  email: string;
  phone: string;
  address: string;
  office_address: string;
  business_scope: string;
  company_intro: string;
  main_business: string;
  registered_capital: string;
  founded_at: string;
  listed_at: string;
  legal_representative: string;
  chairman: string;
  controller: string;
  concepts: string;
  region: string;
  updated_at?: string;
}

export interface CninfoProfileResponse {
  source: "cache" | "remote";
  code: string;
  company: CninfoCompany | null;
  profile: CninfoProfile;
}

export interface CninfoDataCenterItem {
  record_key: string;
  period: string;
  payload: Record<string, unknown>;
  updated_at: string;
}

export interface CninfoDataCenterResponse {
  source: "cache" | "remote";
  code: string;
  dataset: string;
  label: string;
  items: CninfoDataCenterItem[];
  total?: number;
  sync: {
    code: string;
    dataset: string;
    fetched_at: string;
    record_count: number;
  } | null;
}

export const CNINFO_DATACENTER_DATASETS: { key: string; label: string }[] = [
  { key: "company_info", label: "公司概况" },
  { key: "introduction", label: "公司介绍" },
  { key: "main_indicators", label: "主要指标" },
  { key: "dividend", label: "历史分红" },
  { key: "top10" + "_stockholders", label: "十大股东" },
  { key: "top10" + "_circulating_stockholders", label: "十大流通股东" },
  { key: "stock_structure", label: "股本结构" },
  { key: "stockholder_num", label: "股东户数" },
  { key: "fund_holdings", label: "基金持仓" },
  { key: "lift_ban", label: "限售解禁" },
  { key: "equity_pledge", label: "股权质押" },
  { key: "financing", label: "再融资" },
  { key: "integrity", label: "诚信情况" },
  { key: "sector_plate", label: "所属板块" },
];

function irmParams(params: CninfoIrmParams): string {
  const search = new URLSearchParams();
  search.set("code", params.code.trim());
  if (params.q?.trim()) search.set("q", params.q.trim());
  if (params.answered !== undefined) search.set("answered", String(params.answered));
  if (params.from?.trim()) search.set("from", params.from.trim());
  if (params.to?.trim()) search.set("to", params.to.trim());
  if (params.page && params.page > 0) search.set("page", String(params.page));
  if (params.page_size) search.set("page_size", String(params.page_size));
  search.set("source", params.source ?? "auto");
  return search.toString();
}

export function useCninfoIrmQuestions(params: CninfoIrmParams, enabled = true) {
  return useQuery({
    queryKey: [
      "cninfo",
      "irm",
      params.code,
      params.q ?? "",
      params.answered ?? "",
      params.from ?? "",
      params.to ?? "",
      params.page ?? 1,
      params.page_size ?? 20,
      params.source ?? "auto",
    ],
    queryFn: () =>
      get<CninfoIrmQuestionsResponse>(`/api/cninfo/irm/questions?${irmParams(params)}`),
    enabled: enabled && params.code.trim().length > 0,
    staleTime: 15_000,
  });
}

export function useSyncCninfoIrm() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: CninfoIrmSyncRequest) =>
      post<CninfoIrmQuestionsResponse>("/api/cninfo/irm/sync", request),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["cninfo"] });
    },
  });
}

export function useCninfoProfile(code: string, refresh = false, enabled = true) {
  return useQuery({
    queryKey: ["cninfo", "profile", code, refresh],
    queryFn: () =>
      get<CninfoProfileResponse>(
        `/api/cninfo/profile?code=${encodeURIComponent(code.trim())}${refresh ? "&refresh=true" : ""}`,
      ),
    enabled: enabled && code.trim().length > 0,
    staleTime: 60_000,
  });
}

export function useRefreshCninfoProfile() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (code: string) =>
      get<CninfoProfileResponse>(
        `/api/cninfo/profile?code=${encodeURIComponent(code.trim())}&refresh=true`,
      ),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["cninfo"] });
    },
  });
}

export function useCninfoDataCenter(
  code: string,
  dataset: string,
  refresh = false,
  enabled = true,
) {
  return useQuery({
    queryKey: ["cninfo", "datacenter", code, dataset, refresh],
    queryFn: () =>
      get<CninfoDataCenterResponse>(
        `/api/cninfo/datacenter?code=${encodeURIComponent(code.trim())}&dataset=${encodeURIComponent(dataset)}${refresh ? "&refresh=true" : ""}`,
      ),
    enabled: enabled && code.trim().length > 0,
    staleTime: 30_000,
  });
}

export function useSyncCninfoDataCenter() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (request: { code: string; dataset: string }) =>
      post<CninfoDataCenterResponse>("/api/cninfo/datacenter/sync", request),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["cninfo"] });
    },
  });
}

export function cninfoIrmExportUrl(params: {
  code?: string;
  q?: string;
  answered?: boolean;
  from?: string;
  to?: string;
}): string {
  const search = new URLSearchParams();
  if (params.code?.trim()) search.set("code", params.code.trim());
  if (params.q?.trim()) search.set("q", params.q.trim());
  if (params.answered !== undefined) search.set("answered", String(params.answered));
  if (params.from?.trim()) search.set("from", params.from.trim());
  if (params.to?.trim()) search.set("to", params.to.trim());
  return `/api/export/cninfo-irm?${search.toString()}`;
}

export function cninfoPdfUrl(announcementId: string): string {
  return `/api/cninfo/announcements/${encodeURIComponent(announcementId)}/pdf`;
}

export function cninfoExportUrl(params: {
  code?: string;
  q?: string;
  category?: string;
  announcement_type?: string;
  from?: string;
  to?: string;
}): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value?.trim()) search.set(key, value.trim());
  }
  return `/api/export/cninfo-announcements?${search.toString()}`;
}
