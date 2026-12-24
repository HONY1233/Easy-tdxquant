// 市场雷达：把公开的情绪、板块、涨跌停池和人气榜放在一个只读页里。
// 只在当前页签发起请求，后端短 TTL 缓存 + 同 key 请求合并 + 统一限流；
// 默认手动刷新，可选低频自动刷新且仅在页面可见时作用于当前页签。
import { useCallback, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { PageHeader, ErrorLine } from "@/components/panel";
import { Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/input";
import { TabBar } from "@/components/tabs";
import { useMarketStatus } from "@/api/market";
import { AUTO_REFRESH_OPTIONS, StatusPanel, type AutoRefreshMs } from "./market-shared";
import { EmotionTab, HotRankTab, PoolTab, SectorsTab } from "./market-overview";
import { ChangesTab, ReviewTab } from "./market-history";
import { IndicesSectorTab, StockToolTab } from "./market-tools";

type TabId =
  | "emotion"
  | "sectors"
  | "indices"
  | "limit_up"
  | "limit_down"
  | "yesterday"
  | "review"
  | "changes"
  | "hot"
  | "stock";

const TABS = [
  { id: "emotion", label: "市场情绪" },
  { id: "sectors", label: "板块热度" },
  { id: "indices", label: "指数板块" },
  { id: "limit_up", label: "涨停池" },
  { id: "limit_down", label: "跌停池" },
  { id: "yesterday", label: "昨日涨停" },
  { id: "review", label: "历史复盘" },
  { id: "changes", label: "盘口异动" },
  { id: "hot", label: "人气榜" },
  { id: "stock", label: "个股工具" },
] as const satisfies readonly { id: TabId; label: string }[];

const VIEW_PRESETS = [
  { id: "pre", label: "盘前", tab: "emotion", desc: "情绪 / 板块热度" },
  { id: "intra", label: "盘中", tab: "limit_up", desc: "涨停池 / 盘口异动" },
  { id: "post", label: "盘后", tab: "review", desc: "历史复盘 / 昨日涨停" },
] as const satisfies readonly { id: string; label: string; tab: TabId; desc: string }[];

function readMarketTabFromHash(): TabId {
  const match = /^#\/market(?:\?(.*))?$/.exec(window.location.hash);
  if (!match) return "emotion";
  const params = new URLSearchParams(match[1] ?? "");
  const requested = params.get("tab");
  return TABS.some((item) => item.id === requested) ? (requested as TabId) : "emotion";
}

export function MarketView() {
  const [tab, setTab] = useState<TabId>(readMarketTabFromHash);
  const [autoRefreshMs, setAutoRefreshMs] = useState<AutoRefreshMs>(0);
  const [lastRefreshedAt, setLastRefreshedAt] = useState<Date | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [autoRefreshing, setAutoRefreshing] = useState(false);
  const [pageVisible, setPageVisible] = useState(
    () => typeof document === "undefined" || document.visibilityState !== "hidden",
  );
  const queryClient = useQueryClient();
  const status = useMarketStatus();
  const refreshInFlight = useRef(false);
  const remainingMs = useRef<number | null>(null);
  const deadline = useRef<number | null>(null);

  useEffect(() => {
    const onHashChange = () => {
      if (window.location.hash.startsWith("#/market")) {
        setTab(readMarketTabFromHash());
      }
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  const changeTab = useCallback((next: TabId) => {
    setTab(next);
    const nextHash = `#/market?tab=${next}`;
    if (window.location.hash !== nextHash) {
      window.history.replaceState(null, "", nextHash);
    }
  }, []);

  useEffect(() => {
    const onVisibility = () => setPageVisible(document.visibilityState !== "hidden");
    document.addEventListener("visibilitychange", onVisibility);
    onVisibility();
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, []);

  const refresh = useCallback(async () => {
    if (refreshInFlight.current) return;
    refreshInFlight.current = true;
    setRefreshing(true);
    try {
      await queryClient.invalidateQueries({ queryKey: ["market"] });
      await status.refetch();
      setLastRefreshedAt(new Date());
    } finally {
      refreshInFlight.current = false;
      setRefreshing(false);
    }
  }, [queryClient, status]);

  const refreshActive = useCallback(async () => {
    if (refreshInFlight.current) return;
    refreshInFlight.current = true;
    setAutoRefreshing(true);
    try {
      await queryClient.refetchQueries({
        type: "active",
        predicate: (query) =>
          query.queryKey[0] === "market" && query.queryKey[1] !== "wencai",
      });
      setLastRefreshedAt(new Date());
    } finally {
      refreshInFlight.current = false;
      setAutoRefreshing(false);
    }
  }, [queryClient]);

  useEffect(() => {
    if (autoRefreshMs === 0) {
      remainingMs.current = null;
      deadline.current = null;
      return;
    }
    if (!pageVisible) return;
    let cancelled = false;
    let timer: number | undefined;
    const schedule = (delay: number) => {
      deadline.current = Date.now() + delay;
      timer = window.setTimeout(() => {
        deadline.current = null;
        remainingMs.current = null;
        void refreshActive().finally(() => {
          if (!cancelled) schedule(autoRefreshMs);
        });
      }, delay);
    };
    schedule(remainingMs.current ?? autoRefreshMs);
    return () => {
      cancelled = true;
      if (timer !== undefined) window.clearTimeout(timer);
      if (deadline.current !== null) {
        remainingMs.current = Math.max(0, deadline.current - Date.now());
        deadline.current = null;
      }
    };
  }, [autoRefreshMs, pageVisible, refreshActive]);

  const changeAutoRefresh = (value: AutoRefreshMs) => {
    remainingMs.current = null;
    deadline.current = null;
    setAutoRefreshMs(value);
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="02 / 市场雷达"
        title="市场雷达"
        note="只读聚合公开行情源：财联社、东方财富、开盘啦、同花顺与问财。服务端短缓存与同 key 请求合并 + 统一限流；默认手动刷新，可选低频自动刷新且仅作用于当前可见页签；问财依赖第三方 Cookie 服务，仅手动查询；数据仅供参考。"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[11px] text-faint">
              {autoRefreshing
                ? "自动刷新中…"
                : `最近刷新 ${lastRefreshedAt ? lastRefreshedAt.toLocaleTimeString("zh-CN", { hour12: false }) : "—"}`}
            </span>
            <label className="flex items-center gap-1 text-[11px] text-muted">
              自动刷新
              <Select
                aria-label="自动刷新间隔"
                className="h-7 text-[12px]"
                value={String(autoRefreshMs)}
                onChange={(event) => {
                  const next = Number(event.target.value);
                  changeAutoRefresh(
                    next === 60_000 || next === 180_000 ? next : 0,
                  );
                }}
              >
                {AUTO_REFRESH_OPTIONS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </Select>
            </label>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void refresh()}
              disabled={status.isFetching || refreshing}
            >
              {status.isFetching || refreshing ? "刷新中…" : "刷新"}
            </Button>
          </div>
        }
      />

      <div
        className="flex flex-wrap items-center gap-2"
        role="group"
        aria-label="盘前盘中盘后视图预设"
      >
        <span className="font-mono text-[10px] tracking-[0.12em] text-faint uppercase">
          时段预设
        </span>
        {VIEW_PRESETS.map((preset) => {
          const active = tab === preset.tab;
          return (
            <button
              key={preset.id}
              type="button"
              aria-pressed={active}
              title={preset.desc}
              onClick={() => changeTab(preset.tab)}
              className={
                "inline-flex items-center gap-1.5 rounded-[2px] border px-2.5 py-1 text-[11px] transition-colors " +
                (active
                  ? "border-primary/50 bg-primary/10 text-primary"
                  : "border-line text-muted hover:bg-raised hover:text-fg")
              }
            >
              <span>{preset.label}</span>
              <span className="hidden text-[10px] text-faint sm:inline">{preset.desc}</span>
            </button>
          );
        })}
        <span className="ml-auto text-[10.5px] text-faint">
          预设只切换页签，不自动请求或轮询
        </span>
      </div>

      <TabBar tabs={TABS} value={tab} onChange={changeTab} label="市场雷达视图" idPrefix="market" />

      <div
        className="flex flex-wrap items-center gap-x-3 gap-y-1.5 rounded-[4px] border border-line bg-panel px-4 py-2.5 text-[11.5px] text-muted"
        aria-label="限流与接口状态"
      >
        <div className="min-w-0 flex-1">
          <ErrorLine error={status.isError ? status.error : null} />
          {status.isLoading ? <Skeleton className="h-5 w-full" /> : <StatusPanel status={status.data} />}
        </div>
        <button
          type="button"
          onClick={() => void status.refetch()}
          className="shrink-0 font-mono text-[10px] tracking-[0.08em] text-faint uppercase transition-colors hover:text-fg"
        >
          刷新状态 · 设置 → 市场雷达
        </button>
      </div>

      <div
        role="tabpanel"
        id={`market-panel-${tab}`}
        aria-labelledby={`market-tab-${tab}`}
      >
        {tab === "emotion" && <EmotionTab />}
        {tab === "sectors" && <SectorsTab />}
        {tab === "indices" && <IndicesSectorTab />}
        {tab === "limit_up" && <PoolTab kind="limit_up" />}
        {tab === "limit_down" && <PoolTab kind="limit_down" />}
        {tab === "yesterday" && <PoolTab kind="yesterday" />}
        {tab === "review" && <ReviewTab />}
        {tab === "changes" && <ChangesTab />}
        {tab === "hot" && <HotRankTab />}
        {tab === "stock" && <StockToolTab />}
      </div>
    </div>
  );
}
