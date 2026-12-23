import { useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { PageHeader, Panel, EmptyState, ErrorLine } from "@/components/panel";
import { TabBar } from "@/components/tabs";
import { StatusSwitch } from "@/components/status";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { cn } from "@/components/ui/utils";
import { useNewsSeed } from "@/api/monitor";
import { statusLabel, useTaskActions, useTasks } from "@/api/collect";
import {
  TELEGRAPH_CATEGORIES,
  telegraphCategoryLabel,
  useNewsCategories,
  useSinaLive,
  useSinaStatus,
  useTelegraph,
  useTelegraphDetail,
  useTelegraphHistory,
  useTelegraphStatus,
  type SinaLiveItem,
  type TelegraphHistoryFilters,
  type TelegraphItem,
} from "@/api/telegraph";
import type { Task } from "@/lib/types";
import { formatCount, formatDateTime } from "@/lib/format";

type TabId = "live" | "history";

const TABS = [
  { id: "live", label: "实时电报" },
  { id: "history", label: "已采集" },
] as const;

const EMPTY_FILTERS: TelegraphHistoryFilters = {
  source: "",
  category: "",
  news_category: "",
  keyword: "",
  from: "",
  to: "",
  limit: 50,
  offset: 0,
};

type LiveSource = "cls" | "sina";

interface LiveQueryState {
  isLoading: boolean;
  isError: boolean;
  error: unknown;
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  fetchNextPage: () => Promise<unknown>;
  refetch: () => Promise<unknown>;
}

function isClsAllTask(task: Task): boolean {
  if (task.method !== "news.cls_telegraph") return false;
  const scope = task.params?.news_scope as
    | { kind?: string; category?: string }
    | undefined;
  if (scope?.kind === "telegraph" || scope?.kind === "cls_telegraph") {
    return !scope.category;
  }
  return !task.params?.category;
}

function isSinaTask(task: Task): boolean {
  if (task.method === "news.sina_7x24") return true;
  const scope = task.params?.news_scope as { kind?: string } | undefined;
  return scope?.kind === "sina" || scope?.kind === "sina_live" || scope?.kind === "sina_7x24";
}

function sinaTimestamp(value: string): number {
  const ms = Date.parse(`${value.replace(" ", "T")}+08:00`);
  return Number.isFinite(ms) ? Math.floor(ms / 1000) : 0;
}

function sinaToTelegraph(item: SinaLiveItem): TelegraphItem {
  return {
    id: `sina:${item.id}`,
    title: item.title,
    brief: item.brief,
    content: item.content,
    published_at: item.published_at,
    timestamp: sinaTimestamp(item.published_at),
    level: "",
    category: "",
    type: null,
    share_url: "",
    url: item.url,
    is_top: false,
    is_ad: false,
    is_important: false,
    reading_num: null,
    share_num: null,
    stocks: item.stocks,
    subjects: item.tags,
    images: [],
  };
}

function absoluteClsMediaUrl(src: string): string {
  if (src.startsWith("http://") || src.startsWith("https://")) return src;
  return `https://www.cls.cn${src.startsWith("/") ? "" : "/"}${src}`;
}

function cachedMediaUrl(src: string): string {
  const absolute = absoluteClsMediaUrl(src);
  try {
    const url = new URL(absolute);
    const host = url.hostname.toLowerCase();
    if (url.protocol === "https:" && (host === "cls.cn" || host.endsWith(".cls.cn"))) {
      return `/api/news/media?url=${encodeURIComponent(url.toString())}`;
    }
  } catch {
    // 非法地址按原样交给浏览器处理。
  }
  return absolute;
}

function formatUnix(seconds: number | null): string {
  if (!seconds) return "—";
  return formatDateTime(new Date(seconds * 1000).toISOString());
}

interface TelegraphUiState {
  tab: TabId;
  liveSource: LiveSource;
  category: string;
  keyword: string;
  importantOnly: boolean;
  autoRefresh?: boolean;
}

/** 把电报的页签/来源/筛选放进 Hash 查询串，从个股详情返回时恢复现场。 */
function readTelegraphUi(): Partial<TelegraphUiState> {
  const hash = window.location.hash;
  if (!hash.startsWith("#/telegraph")) return {};
  const index = hash.indexOf("?");
  if (index < 0) return {};
  const params = new URLSearchParams(hash.slice(index + 1));
  const tab = params.get("tab") === "history" ? "history" : params.get("tab") === "live" ? "live" : undefined;
  const source = params.get("source") === "sina" ? "sina" : params.get("source") === "cls" ? "cls" : undefined;
  return {
    ...(tab ? { tab } : {}),
    ...(source ? { liveSource: source } : {}),
    ...(params.has("category") ? { category: params.get("category") ?? "" } : {}),
    ...(params.has("keyword") ? { keyword: params.get("keyword") ?? "" } : {}),
    ...(params.has("important") ? { importantOnly: params.get("important") === "1" } : {}),
    ...(params.has("auto") ? { autoRefresh: params.get("auto") === "1" } : {}),
  };
}

export function TelegraphView() {
  const [initialUi] = useState(readTelegraphUi);
  const [tab, setTab] = useState<TabId>(initialUi.tab ?? "live");
  const [liveSource, setLiveSource] = useState<LiveSource>(initialUi.liveSource ?? "cls");
  const [category, setCategory] = useState(initialUi.category ?? "");
  const [keyword, setKeyword] = useState(initialUi.keyword ?? "");
  const [importantOnly, setImportantOnly] = useState(initialUi.importantOnly ?? false);
  const [newIds, setNewIds] = useState<Set<string>>(new Set());
  const seenRef = useRef<{ key: string; ids: Set<string>; maxTimestamp: number } | null>(null);
  const [autoRefresh, setAutoRefresh] = useState(() => {
    if (initialUi.autoRefresh !== undefined) return initialUi.autoRefresh;
    try {
      return window.localStorage.getItem("etdx.telegraph.autoRefresh") === "1";
    } catch {
      return false;
    }
  });
  const query = useTelegraph(category);
  const sinaQuery = useSinaLive(20, liveSource === "sina");
  const status = useTelegraphStatus(liveSource === "cls");
  const sinaStatus = useSinaStatus(liveSource === "sina");
  const activeStatus = liveSource === "cls" ? status : sinaStatus;
  const activeQuery: LiveQueryState = liveSource === "cls" ? query : sinaQuery;
  const tasks = useTasks(true);
  const actions = useTaskActions();
  const seed = useNewsSeed();
  const queryClient = useQueryClient();
  const clsTask = (tasks.data ?? []).find(isClsAllTask);
  const sinaTask = (tasks.data ?? []).find(isSinaTask);
  const activeTask = liveSource === "cls" ? clsTask : sinaTask;

  useEffect(() => {
    try {
      window.localStorage.setItem("etdx.telegraph.autoRefresh", autoRefresh ? "1" : "0");
    } catch {
      // 本地存储不可用时只影响偏好记忆，不影响功能。
    }
  }, [autoRefresh]);

  useEffect(() => {
    if (!window.location.hash.startsWith("#/telegraph")) return;
    const params = new URLSearchParams();
    if (tab !== "live") params.set("tab", tab);
    if (liveSource !== "cls") params.set("source", liveSource);
    if (category) params.set("category", category);
    if (keyword) params.set("keyword", keyword);
    if (importantOnly) params.set("important", "1");
    if (autoRefresh) params.set("auto", "1");
    const query = params.toString();
    const next = `#/telegraph${query ? `?${query}` : ""}`;
    if (window.location.hash !== next) {
      window.history.replaceState(null, "", next);
    }
  }, [tab, liveSource, category, keyword, importantOnly, autoRefresh]);

  // 自动刷新只重取第一页，避免把已经翻出的历史页全部重新请求一遍。
  useEffect(() => {
    if (!autoRefresh) return;
    const timer = window.setInterval(() => {
      if (liveSource === "cls") {
        void queryClient.resetQueries({ queryKey: ["telegraph", category] });
      } else {
        void queryClient.resetQueries({ queryKey: ["sina-live"] });
      }
    }, 60_000);
    return () => window.clearInterval(timer);
  }, [autoRefresh, category, liveSource, queryClient]);

  const items = useMemo(() => {
    const seen = new Set<string>();
    const output: TelegraphItem[] = [];
    const pages: TelegraphItem[][] =
      liveSource === "cls"
        ? (query.data?.pages ?? []).map((page) => page.items)
        : (sinaQuery.data?.pages ?? []).map((page) => page.items.map(sinaToTelegraph));
    for (const pageItems of pages) {
      for (const item of pageItems) {
        if (seen.has(item.id)) continue;
        seen.add(item.id);
        output.push(item);
      }
    }
    return output;
  }, [liveSource, query.data, sinaQuery.data]);

  // 刷新后只把时间不早于上次最新电报、且此前未出现过的条目标成「新」；
  // 加载更早历史页不会把旧电报误标成新。
  useEffect(() => {
    if (items.length === 0) return;
    const key = `${liveSource}:${category}`;
    const maxTimestamp = Math.max(...items.map((item) => item.timestamp || 0));
    const seen = seenRef.current;
    if (!seen || seen.key !== key) {
      seenRef.current = {
        key,
        ids: new Set(items.map((item) => item.id)),
        maxTimestamp,
      };
      setNewIds(new Set());
      return;
    }
    const fresh = items.filter(
      (item) => !seen.ids.has(item.id) && (item.timestamp || 0) >= seen.maxTimestamp,
    );
    for (const item of items) seen.ids.add(item.id);
    if (fresh.length > 0) {
      seen.maxTimestamp = Math.max(
        seen.maxTimestamp,
        ...fresh.map((item) => item.timestamp || 0),
      );
    }
    setNewIds(new Set(fresh.map((item) => item.id)));
  }, [items, liveSource, category]);

  const visibleItems = useMemo(() => {
    const needle = keyword.trim().toLowerCase();
    return items.filter((item) => {
      const important = item.is_important || item.category === "red";
      if (importantOnly && !important) return false;
      if (!needle) return true;
      const haystack = [
        item.title,
        item.brief,
        item.content,
        ...item.subjects,
        ...item.stocks.flatMap((stock) => [stock.code, stock.name]),
      ]
        .join("\n")
        .toLowerCase();
      return haystack.includes(needle);
    });
  }, [items, keyword, importantOnly]);

  const updatedAt = activeQuery.isLoading
    ? "…"
    : liveSource === "cls"
      ? query.dataUpdatedAt
        ? new Date(query.dataUpdatedAt).toLocaleTimeString("zh-CN", { hour12: false })
        : "…"
      : sinaQuery.dataUpdatedAt
        ? new Date(sinaQuery.dataUpdatedAt).toLocaleTimeString("zh-CN", { hour12: false })
        : "…";

  const toggleTask = (task: Task, enabled: boolean) => {
    actions.toggle.mutate(
      { id: task.id, enabled },
      {
        onSuccess: () => {
          void queryClient.invalidateQueries({ queryKey: ["telegraph-status"] });
          void queryClient.invalidateQueries({ queryKey: ["sina-status"] });
        },
      },
    );
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="04 / 7×24 快讯"
        title="电报快讯"
        note="公网 HTTPS 直连财联社电报与新浪财经 7×24；内置请求间隔、重试与冷却限流。仅作个人研究参考，请以原文为准。"
        actions={
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              void activeQuery.refetch();
              void activeStatus.refetch();
            }}
            disabled={activeQuery.isLoading}
          >
            {activeQuery.isLoading ? "刷新中…" : "刷新"}
          </Button>
        }
      />

      <TabBar
        tabs={TABS}
        value={tab}
        onChange={setTab}
        label="电报视图"
        idPrefix="telegraph"
      />

      <div className="grid grid-cols-2 items-start gap-4 max-xl:grid-cols-1">
      <Panel
        title="限流与接口状态"
        hint={`${liveSource === "cls" ? "财联社" : "新浪"}使用独立限流设置；修改请到「设置 → ${liveSource === "cls" ? "财联社 7×24" : "新浪财经 7×24"}」，重启控制台后生效`}
        actions={
          <Button size="sm" variant="ghost" onClick={() => void activeStatus.refetch()}>
            刷新状态
          </Button>
        }
      >
        <ErrorLine error={activeStatus.isError ? activeStatus.error : null} />
        {activeStatus.isLoading && <Skeleton className="h-5 w-full" />}
        {activeStatus.data && (
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[11.5px] text-muted">
            <Badge
              tone={
                activeStatus.data.cooldown_remaining_ms > 0
                  ? "err"
                  : activeStatus.data.last_error
                    ? "warn"
                    : "ok"
              }
            >
              {activeStatus.data.cooldown_remaining_ms > 0
                ? `冷却中 ${Math.ceil(activeStatus.data.cooldown_remaining_ms / 1000)}s`
                : activeStatus.data.last_error
                  ? "最近有错误"
                  : "正常"}
            </Badge>
            <span>间隔 {activeStatus.data.min_interval_ms} ms</span>
            <span>抖动 {activeStatus.data.jitter_percent}%</span>
            <span>重试 {activeStatus.data.max_retries} 次</span>
            <span>退避基数 {activeStatus.data.retry_base_delay_ms} ms</span>
            <span>冷却 {Math.round(activeStatus.data.cooldown_ms / 1000)}s</span>
            <span>成功 {formatCount(activeStatus.data.completed_requests)} 次</span>
            <span>重试 {formatCount(activeStatus.data.retries)} 次</span>
            {activeStatus.data.last_success_at && (
              <span>最近成功 {formatUnix(activeStatus.data.last_success_at)}</span>
            )}
            {activeStatus.data.last_error && (
              <span className="text-up">最近错误：{activeStatus.data.last_error}</span>
            )}
          </div>
        )}
      </Panel>

      <Panel
        title="自动采集"
        hint={
          activeTask
            ? "定时任务默认停用；启用后每 5 分钟增量拉取最新页"
            : liveSource === "cls"
              ? "尚未播种财联社采集任务"
              : "尚未播种新浪 7×24 采集任务"
        }
        actions={
          activeTask ? (
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="ghost"
                disabled={actions.runNow.isPending || activeTask.running}
                onClick={() => actions.runNow.mutate(activeTask.id)}
              >
                {activeTask.running ? "采集中…" : "立即采集"}
              </Button>
              <Button
                size="sm"
                variant={activeTask.enabled ? "outline" : "primary"}
                disabled={actions.toggle.isPending}
                onClick={() => toggleTask(activeTask, !activeTask.enabled)}
              >
                {activeTask.enabled ? "暂停自动采集" : "启用自动采集"}
              </Button>
            </div>
          ) : (
            <Button
              size="sm"
              variant="outline"
              disabled={seed.isPending}
              onClick={() => seed.mutate()}
            >
              {seed.isPending ? "播种中…" : "播种新闻任务"}
            </Button>
          )
        }
      >
        <ErrorLine
          error={
            tasks.isError
              ? tasks.error
              : actions.toggle.isError
                ? actions.toggle.error
                : actions.runNow.isError
                  ? actions.runNow.error
                  : seed.isError
                    ? seed.error
                    : null
          }
        />
        {activeTask ? (
          <div className="flex flex-wrap items-center gap-2 text-[12px]">
            <Badge tone={activeTask.enabled ? "ok" : "default"}>
              {activeTask.enabled ? "定时采集已开启" : "定时采集未开启"}
            </Badge>
            <span className="text-muted">
              每轮最多 {activeTask.max_pages ?? 5} 页 · 每页 50 条
            </span>
            {activeTask.last_run && (
              <span className="text-muted">
                最近运行：{statusLabel(activeTask.last_run.status)}
                {activeTask.last_run.finished_at ? ` · ${formatDateTime(activeTask.last_run.finished_at)}` : ""}
                {activeTask.last_run.error ? ` · ${activeTask.last_run.error}` : ""}
              </span>
            )}
            {activeTask.next_run_at && activeTask.enabled && (
              <span className="text-faint">下次：{formatDateTime(activeTask.next_run_at)}</span>
            )}
          </div>
        ) : (
          <p className="text-[12px] text-muted">
            {liveSource === "cls"
              ? "播种后会出现一个默认停用的「财联社 7×24 全部分类」任务，再点「启用自动采集」即可。"
              : "播种后会出现一个默认停用的「新浪 7×24」任务，再点「启用自动采集」即可。"}
          </p>
        )}
      </Panel>
      </div>

      {tab === "live" ? (
        <LivePanel
          liveSource={liveSource}
          onLiveSource={setLiveSource}
          category={category}
          onCategory={setCategory}
          keyword={keyword}
          onKeyword={setKeyword}
          importantOnly={importantOnly}
          onImportantOnly={setImportantOnly}
          autoRefresh={autoRefresh}
          onAutoRefresh={setAutoRefresh}
          query={activeQuery}
          visibleItems={visibleItems}
          totalItems={items.length}
          newIds={newIds}
          updatedAt={updatedAt}
        />
      ) : (
        <HistoryPanel />
      )}
    </div>
  );
}

function LivePanel({
  liveSource,
  onLiveSource,
  category,
  onCategory,
  keyword,
  onKeyword,
  importantOnly,
  onImportantOnly,
  autoRefresh,
  onAutoRefresh,
  query,
  visibleItems,
  totalItems,
  newIds,
  updatedAt,
}: {
  liveSource: LiveSource;
  onLiveSource: (next: LiveSource) => void;
  category: string;
  onCategory: (next: string) => void;
  keyword: string;
  onKeyword: (next: string) => void;
  importantOnly: boolean;
  onImportantOnly: (next: boolean) => void;
  autoRefresh: boolean;
  onAutoRefresh: (next: boolean) => void;
  query: LiveQueryState;
  visibleItems: TelegraphItem[];
  totalItems: number;
  newIds: Set<string>;
  updatedAt: string;
}) {
  return (
    <div className="space-y-4">
      <Panel bodyClassName="p-3">
        <div className="flex flex-wrap items-center gap-2">
          <div className="flex items-center gap-1 rounded-[3px] border border-line-soft p-0.5">
            <Button
              size="sm"
              variant={liveSource === "cls" ? "primary" : "ghost"}
              onClick={() => onLiveSource("cls")}
            >
              财联社
            </Button>
            <Button
              size="sm"
              variant={liveSource === "sina" ? "primary" : "ghost"}
              onClick={() => onLiveSource("sina")}
            >
              新浪 7×24
            </Button>
          </div>
          {liveSource === "cls" &&
            TELEGRAPH_CATEGORIES.map((item) => (
              <Button
                key={item.value || "all"}
                size="sm"
                variant={category === item.value ? "primary" : "outline"}
                onClick={() => onCategory(item.value)}
              >
                {item.label}
              </Button>
            ))}
          {liveSource === "cls" && (
            <Button
              size="sm"
              variant={importantOnly ? "primary" : "outline"}
              onClick={() => onImportantOnly(!importantOnly)}
            >
              仅看加红
            </Button>
          )}
          <Input
            value={keyword}
            onChange={(event) => onKeyword(event.target.value)}
            placeholder="过滤标题、正文、股票"
            className="h-7 w-52 text-[12px]"
          />
          <label className="ml-auto flex items-center gap-2 text-[11.5px] text-muted">
            自动刷新(60s)
            <StatusSwitch
              checked={autoRefresh}
              aria-label="自动刷新电报"
              onCheckedChange={onAutoRefresh}
            />
          </label>
          <span className="font-mono text-[11px] text-faint">
            已加载 {formatCount(totalItems)} 条
            {newIds.size > 0 ? ` · 新 ${newIds.size} 条` : ""}
            {visibleItems.length !== totalItems ? ` · 筛选 ${visibleItems.length} 条` : ""} · 更新于{" "}
            {updatedAt}
          </span>
        </div>
      </Panel>

      <ErrorLine error={query.isError ? query.error : null} />

      {query.isLoading && (
        <Panel bodyClassName="space-y-3 p-3.5">
          {Array.from({ length: 5 }).map((_, index) => (
            <div key={index} className="space-y-1.5 border-b border-line-soft pb-3 last:border-0">
              <Skeleton className="h-3 w-32" />
              <Skeleton className="h-4 w-3/4" />
              <Skeleton className="h-3 w-full" />
            </div>
          ))}
        </Panel>
      )}

      {!query.isLoading && !query.isError && visibleItems.length === 0 && (
        <Panel>
          <EmptyState
            title={
              totalItems === 0
                ? liveSource === "cls"
                  ? "当前分类暂无电报"
                  : "新浪 7×24 暂无快讯"
                : "没有匹配的电报"
            }
            hint={
              totalItems === 0
                ? "换一个来源或分类，或点击右上角刷新重新拉取最新电报。"
                : "清空关键词或关闭「仅看加红」再试。"
            }
          />
        </Panel>
      )}

      <div className="space-y-2">
        {visibleItems.map((item) => (
          <TelegraphCard key={item.id} item={item} isNew={newIds.has(item.id)} />
        ))}
      </div>

      {query.hasNextPage && (
        <div className="flex items-center justify-center gap-2 pb-2">
          <Button
            variant="outline"
            onClick={() => void query.fetchNextPage()}
            disabled={query.isFetchingNextPage}
          >
            {query.isFetchingNextPage
              ? "加载中…"
              : liveSource === "cls"
                ? "加载更早电报"
                : "加载下一页"}
          </Button>
        </div>
      )}
    </div>
  );
}

function HistoryPanel() {
  const [draft, setDraft] = useState<TelegraphHistoryFilters>(EMPTY_FILTERS);
  const [applied, setApplied] = useState<TelegraphHistoryFilters>(EMPTY_FILTERS);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const history = useTelegraphHistory(applied);
  const categories = useNewsCategories();
  const newsCategories = (categories.data ?? []).filter(
    (item) => item.level === 1 && item.applies_to === "news",
  );
  const total = history.data?.total ?? 0;
  const limit = applied.limit ?? 50;
  const offset = applied.offset ?? 0;
  const exportParams = new URLSearchParams();
  if (applied.source) exportParams.set("source", applied.source);
  if (applied.category) exportParams.set("cls_category", applied.category);
  if (applied.news_category) exportParams.set("category", applied.news_category);
  if (applied.keyword) exportParams.set("keyword", applied.keyword);
  if (applied.from) exportParams.set("from", applied.from);
  if (applied.to) exportParams.set("to", applied.to);
  exportParams.set("limit", "1000");
  const exportHref = `/api/export/news?${exportParams.toString()}`;

  const search = () => {
    setSelectedId(null);
    setApplied({ ...draft, limit: 50, offset: 0 });
  };

  return (
    <div className="space-y-4">
      <Panel bodyClassName="p-3">
        <div className="flex flex-wrap items-center gap-2">
          <Select
            value={draft.source}
            aria-label="历史来源"
            className="h-7 text-[12px]"
            onChange={(event) =>
              setDraft({
                ...draft,
                source: event.target.value,
                category: event.target.value === "sina" ? "" : draft.category,
              })
            }
          >
            <option value="">全部来源</option>
            <option value="cls">财联社</option>
            <option value="sina">新浪 7×24</option>
          </Select>
          <Select
            value={draft.category}
            aria-label="历史分类"
            className="h-7 text-[12px]"
            disabled={draft.source === "sina"}
            onChange={(event) => setDraft({ ...draft, category: event.target.value })}
          >
            {TELEGRAPH_CATEGORIES.map((item) => (
              <option key={item.value || "all"} value={item.value}>
                {item.label}
              </option>
            ))}
          </Select>
          <Select
            value={draft.news_category}
            aria-label="历史资讯分类"
            className="h-7 text-[12px]"
            onChange={(event) =>
              setDraft({ ...draft, news_category: event.target.value })
            }
          >
            <option value="">全部资讯分类</option>
            {newsCategories.map((item) => (
              <option key={item.code} value={item.code}>
                {item.name}
              </option>
            ))}
          </Select>
          <Input
            value={draft.keyword}
            onChange={(event) => setDraft({ ...draft, keyword: event.target.value })}
            placeholder="搜索标题、摘要、正文"
            className="h-7 w-60 text-[12px]"
          />
          <Input
            type="date"
            value={draft.from}
            aria-label="开始日期"
            className="h-7 w-36 text-[12px]"
            onChange={(event) => setDraft({ ...draft, from: event.target.value })}
          />
          <span className="text-[11px] text-faint">至</span>
          <Input
            type="date"
            value={draft.to}
            aria-label="结束日期"
            className="h-7 w-36 text-[12px]"
            onChange={(event) => setDraft({ ...draft, to: event.target.value })}
          />
          <Button size="sm" onClick={search}>
            查询
          </Button>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              setDraft(EMPTY_FILTERS);
              setApplied(EMPTY_FILTERS);
              setSelectedId(null);
            }}
          >
            清空
          </Button>
          <a
            href={exportHref}
            download
            className="ml-auto"
            title="按当前筛选导出最多 1000 条 CSV"
          >
            <Button size="sm" variant="ghost">
              导出 CSV
            </Button>
          </a>
          <span className="font-mono text-[11px] text-faint">
            共 {formatCount(total)} 条
          </span>
        </div>
      </Panel>

      <ErrorLine error={history.isError ? history.error : null} />

      {selectedId !== null && (
        <TelegraphDetailPanel id={selectedId} onClose={() => setSelectedId(null)} />
      )}

      <Panel title="已采集电报" bodyClassName="p-0">
        {history.isLoading && <Skeleton className="mx-3.5 my-3 h-5" />}
        {!history.isLoading && !history.isError && (history.data?.items.length ?? 0) === 0 && (
          <EmptyState
            title="没有符合条件的已采集电报"
            hint="先在实时页启用自动采集，或调整分类、关键词和日期范围。"
          />
        )}
        <div className="divide-y divide-line-soft/60">
          {history.data?.items.map((item) => (
            <div key={item.id} className="px-3.5 py-2.5 hover:bg-raised">
              <button
                type="button"
                onClick={() => setSelectedId(item.id)}
                className="block w-full text-left"
              >
                <div className="flex flex-wrap items-center gap-2 font-mono text-[11px] text-faint">
                  <span>{item.published_at ?? "—"}</span>
                  {item.source && (
                    <Badge>{item.source === "sina" ? "新浪" : item.source === "cls" ? "财联社" : item.source}</Badge>
                  )}
                  {item.category && <Badge>{telegraphCategoryLabel(item.category)}</Badge>}
                  {item.news_category && <Badge tone="run">{item.news_category}</Badge>}
                  {item.importance > 0 && <Badge tone="warn">重要度 {item.importance}</Badge>}
                  {item.has_body && <Badge tone="ok">有正文</Badge>}
                </div>
                <p className="mt-1 text-[13px] font-medium text-fg">{item.title}</p>
                {item.summary && (
                  <p className="mt-0.5 line-clamp-2 text-[11.5px] text-muted">{item.summary}</p>
                )}
              </button>
              <StockPills stocks={item.stocks ?? []} className="mt-1.5" />
            </div>
          ))}
        </div>
        {total > limit && (
          <div className="flex items-center justify-between border-t border-line-soft px-3.5 py-2 text-[11.5px] text-muted">
            <span>
              第 {Math.floor(offset / limit) + 1} / {Math.ceil(total / limit)} 页
            </span>
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="outline"
                disabled={offset === 0 || history.isFetching}
                onClick={() =>
                  setApplied({ ...applied, offset: Math.max(0, offset - limit) })
                }
              >
                上一页
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={offset + limit >= total || history.isFetching}
                onClick={() => setApplied({ ...applied, offset: offset + limit })}
              >
                下一页
              </Button>
            </div>
          </div>
        )}
      </Panel>
    </div>
  );
}

function TelegraphDetailPanel({ id, onClose }: { id: number; onClose: () => void }) {
  const detail = useTelegraphDetail(id);
  return (
    <Panel
      title="电报详情"
      actions={
        <Button size="sm" variant="ghost" onClick={onClose}>
          关闭
        </Button>
      }
    >
      <ErrorLine error={detail.isError ? detail.error : null} />
      {detail.isLoading && <Skeleton className="h-24 w-full" />}
      {detail.data && (
        <div className="space-y-2">
          <div className="flex flex-wrap items-center gap-2 font-mono text-[11px] text-faint">
            <span>{detail.data.published_at ?? "—"}</span>
            {detail.data.source && (
              <Badge>{detail.data.source === "sina" ? "新浪" : detail.data.source === "cls" ? "财联社" : detail.data.source}</Badge>
            )}
            {detail.data.category && (
              <Badge>{telegraphCategoryLabel(detail.data.category)}</Badge>
            )}
            {detail.data.news_category && (
              <Badge tone="run">{detail.data.news_category}</Badge>
            )}
            {detail.data.importance > 0 && (
              <Badge tone="warn">重要度 {detail.data.importance}</Badge>
            )}
            <span>首次采集 {formatDateTime(detail.data.first_seen_at)}</span>
            {detail.data.url && (
              <a
                href={detail.data.url}
                target="_blank"
                rel="noreferrer"
                className="ml-auto hover:text-primary"
              >
                原文 ↗
              </a>
            )}
          </div>
          <h3 className="text-[14px] font-semibold text-fg">{detail.data.title}</h3>
          <p className="text-[12.5px] leading-relaxed whitespace-pre-wrap text-muted">
            {detail.data.content ?? detail.data.summary ?? "暂无正文"}
          </p>
          <StockPills stocks={detail.data.stocks ?? []} className="pt-1" />
        </div>
      )}
    </Panel>
  );
}

/** 个股胶囊跳转数据页；A 股代码去掉交易所前缀，方便本地检索。 */
export function stockSearchCode(code: string): string {
  const trimmed = code.trim();
  const match = /^(?:sh|sz|bj)(\d{6})$/i.exec(trimmed);
  return match ? match[1] : trimmed;
}

function StockPills({
  stocks,
  className,
}: {
  stocks: { code: string; name?: string | null; change_percent?: number | null }[];
  className?: string;
}) {
  if (stocks.length === 0) return null;
  return (
    <div className={cn("flex flex-wrap items-center gap-1.5", className)}>
      {stocks.map((stock) => {
        const code = stockSearchCode(stock.code);
        const change = stock.change_percent ?? null;
        return (
          <a
            key={stock.code}
            href={`#/data?code=${encodeURIComponent(code)}&from=telegraph`}
            title={`查看 ${stock.name ?? code} 的数据明细`}
            className={cn(
              "inline-flex items-center gap-1 rounded-full border border-line px-2 py-0.5 text-[11px] transition-colors hover:border-primary hover:bg-primary/5",
              change !== null && change > 0
                ? "text-up"
                : change !== null && change < 0
                  ? "text-down"
                  : "text-muted",
            )}
          >
            <span className="font-mono">{code}</span>
            {stock.name && <span>{stock.name}</span>}
            {change !== null && (
              <span className="font-mono">
                {change > 0 ? "+" : ""}
                {change.toFixed(2)}%
              </span>
            )}
          </a>
        );
      })}
    </div>
  );
}

function TelegraphCard({ item, isNew }: { item: TelegraphItem; isNew: boolean }) {
  const body = item.brief || item.content;
  const category = item.category ? telegraphCategoryLabel(item.category) : "";
  const important = item.is_important || item.category === "red";
  const images = item.images.filter(Boolean).slice(0, 3);
  return (
    <article
      className={cn(
        "rounded-[4px] border border-line bg-panel px-4 py-3 transition-colors hover:border-line",
        important && "border-l-2 border-l-up border-up/40",
        isNew && "border-primary/60",
      )}
    >
      <div className="flex flex-wrap items-center gap-2 font-mono text-[11px] text-faint">
        <span>{item.published_at || "—"}</span>
        {isNew && <Badge tone="run">新</Badge>}
        {item.is_top && <Badge tone="warn">置顶</Badge>}
        {important && <Badge tone="err">加红</Badge>}
        {item.is_ad && <Badge tone="warn">广告</Badge>}
        {category && category !== "加红" && <Badge>{category}</Badge>}
        {item.level && <Badge>Level {item.level}</Badge>}
        {item.url && (
          <a
            href={item.url}
            target="_blank"
            rel="noreferrer"
            className="ml-auto text-faint hover:text-primary"
          >
            原文 ↗
          </a>
        )}
      </div>
      <h3
        className={cn(
          "mt-1.5 text-[14px] leading-snug font-semibold",
          important ? "text-up" : "text-fg",
        )}
      >
        {item.title}
      </h3>
      {body && (
        <p className="mt-1.5 text-[12.5px] leading-relaxed whitespace-pre-wrap text-muted">
          {body}
        </p>
      )}
      {images.length > 0 && (
        <div className="mt-2 flex flex-wrap gap-2">
          {images.map((src) => (
            <img
              key={src}
              src={cachedMediaUrl(src)}
              alt=""
              loading="lazy"
              decoding="async"
              onError={(event) => {
                const image = event.currentTarget;
                const fallback = absoluteClsMediaUrl(src);
                if (image.src !== fallback) image.src = fallback;
              }}
              className="h-24 max-w-[220px] rounded-[3px] border border-line-soft object-cover"
            />
          ))}
        </div>
      )}
      {(item.stocks.length > 0 || item.subjects.length > 0) && (
        <div className="mt-2 flex flex-wrap items-center gap-1.5">
          <StockPills stocks={item.stocks} />
          {item.subjects.map((subject) => (
            <Badge key={subject}>{subject}</Badge>
          ))}
        </div>
      )}
      {(item.reading_num !== null || item.share_num !== null) && (
        <div className="mt-2 font-mono text-[10.5px] text-faint">
          {item.reading_num !== null ? `阅读 ${formatCount(item.reading_num)}` : ""}
          {item.reading_num !== null && item.share_num !== null ? " · " : ""}
          {item.share_num !== null ? `分享 ${formatCount(item.share_num)}` : ""}
        </div>
      )}
    </article>
  );
}
