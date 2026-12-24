// 板块中心：只读本地目录/7 日快照/资金流；默认不请求上游。
// 手动刷新与采集任务受后端共享 5 秒串行限流；单位未确认时按原始值展示。
import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Star } from "lucide-react";
import { EmptyState, ErrorLine, PageHeader, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { notify } from "@/components/toast";
import { SectorDetailPanel } from "@/components/sector-detail-panel";
import { SectorSevenDayChart } from "@/components/sector-seven-day-chart";
import {
  useAddSectorWatch,
  useRemoveSectorWatch,
  useSectorDetail,
  useSectorOverview,
  useSectorRefresh,
  useSectorStatus,
  type SectorOverviewItem,
  type SectorSort,
  type SectorStatusResponse,
} from "@/api/sectors";
import { errorText } from "@/lib/errors";
import { formatDateTime } from "@/lib/format";
import { useDebouncedValue } from "@/lib/use-debounced";
import {
  formatSectorAmount,
  sectorCategoryLabel,
  sectorNetTone,
  sectorStatusLabel,
} from "@/lib/sector-format";

const CATEGORY_OPTIONS = [
  { value: "", label: "全部类别" },
  { value: "industry", label: "行业" },
  { value: "concept", label: "概念" },
  { value: "region", label: "地域" },
  { value: "style", label: "风格" },
  { value: "other", label: "其他" },
];

const DAY_OPTIONS = [
  { value: 1, label: "1 日" },
  { value: 5, label: "5 日" },
  { value: 7, label: "7 日" },
];

const SORT_OPTIONS: { value: SectorSort; label: string }[] = [
  { value: "watched", label: "观察优先" },
  { value: "name", label: "名称" },
  { value: "date", label: "最新日期" },
  { value: "change_pct", label: "涨跌幅" },
  { value: "main_net", label: "主力净额" },
];

const PAGE_SIZE = 50;

interface SectorHashState {
  sector: string;
  category: string;
  watched: boolean;
  q: string;
}

function readSectorHash(): SectorHashState {
  const raw = window.location.hash.startsWith("#")
    ? window.location.hash.slice(1)
    : window.location.hash;
  const queryIndex = raw.indexOf("?");
  const params = new URLSearchParams(queryIndex >= 0 ? raw.slice(queryIndex + 1) : "");
  return {
    sector: params.get("sector") ?? "",
    category: params.get("category") ?? "",
    watched: params.get("watched") === "1" || params.get("watched") === "true",
    q: params.get("q") ?? "",
  };
}

function writeSectorHash(state: SectorHashState) {
  const params = new URLSearchParams();
  if (state.sector) params.set("sector", state.sector);
  if (state.category) params.set("category", state.category);
  if (state.watched) params.set("watched", "1");
  if (state.q) params.set("q", state.q);
  const query = params.toString();
  const target = `#/sectors${query ? `?${query}` : ""}`;
  if (window.location.hash === target) return;
  const url = `${window.location.pathname}${window.location.search}${target}`;
  window.history.replaceState(null, "", url);
}

function formatUnix(seconds: number | null | undefined): string {
  if (!seconds) return "—";
  return formatDateTime(new Date(seconds * 1000).toISOString());
}

function statusTone(status: string): "ok" | "warn" | "default" {
  if (status === "ok") return "ok";
  if (status === "stale") return "warn";
  return "default";
}

function SectorStatusLine({
  data,
  loading,
  error,
  onRefetch,
}: {
  data: SectorStatusResponse | undefined;
  loading: boolean;
  error: unknown;
  onRefetch: () => void;
}) {
  const cooldown = data?.cooldown_remaining_ms ?? 0;
  return (
    <div
      className="rounded-[4px] border border-line bg-panel px-4 py-2.5"
      aria-label="板块限流与本地状态"
      data-testid="sector-status-line"
    >
      <ErrorLine error={error} />
      {loading && !data ? (
        <Skeleton className="h-6 w-full" />
      ) : data ? (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[11.5px] text-muted">
          <Badge tone={cooldown > 0 ? "err" : data.last_error ? "warn" : "ok"}>
            {cooldown > 0
              ? `冷却中 ${Math.ceil(cooldown / 1000)}s`
              : data.last_error
                ? "最近有错误"
                : "正常"}
          </Badge>
          {cooldown > 0 && (
            <span className="text-up">上游冷却中，请等待结束后再手动刷新；不会自动重试。</span>
          )}
          <span>串行间隔 {data.min_interval_ms} ms</span>
          <span>抖动 {data.jitter_percent}%</span>
          <span>重试上限 {data.max_retries}</span>
          <span>冷却 {Math.round(data.cooldown_ms / 1000)}s</span>
          <span>单次超时 {Math.round(data.timeout_ms / 1000)}s</span>
          <span>操作预算 {Math.round(data.operation_budget_ms / 1000)}s</span>
          <span>
            请求 {data.requests_started} / 完成 {data.completed_requests} / 重试 {data.retries}
          </span>
          <span>连续失败 {data.consecutive_failures}</span>
          <span>最近成功 {formatUnix(data.last_success_at)}</span>
          <span>
            本地计数：目录 {data.counts.catalog} · 成员 {data.counts.members} · 快照{" "}
            {data.counts.snapshots} · 资金流 {data.counts.flows} · 观察 {data.counts.watchlist} ·
            别名 {data.counts.aliases}
          </span>
          <span>
            缓存 {data.cache_entries} 条 · 命中 {data.cache_hits} · 未命中 {data.cache_misses} · 合并{" "}
            {data.cache_coalesced}
          </span>
          <span>
            来源：
            {Object.entries(data.sources)
              .map(([key, value]) => `${key}=${value}`)
              .join(" · ")}
          </span>
          {data.last_error && (
            <span className="text-up">
              最近错误：{data.last_error}
              {data.last_error_at ? `（${formatUnix(data.last_error_at)}）` : ""}
            </span>
          )}
          <button
            type="button"
            onClick={onRefetch}
            className="ml-auto font-mono text-[10px] tracking-[0.08em] text-faint uppercase transition-colors hover:text-fg"
          >
            刷新状态 · 设置 → 板块中心
          </button>
        </div>
      ) : null}
    </div>
  );
}

function compactPoints(item: SectorOverviewItem) {
  return item.seven_day.map((point) => ({
    trade_date: point.trade_date,
    value: item.chart_metric === "change_pct" ? point.change_pct : point.index_value,
    source: point.source,
    index_value: point.index_value,
    change_pct: point.change_pct,
    change_pct_unit: point.change_pct_unit,
    turnover_amount: point.turnover_amount,
    amount_unit: point.amount_unit,
  }));
}

export function SectorsView() {
  const initial = useState(readSectorHash)[0];
  const [selectedId, setSelectedId] = useState(initial.sector);
  const [category, setCategory] = useState(initial.category);
  const [watchedOnly, setWatchedOnly] = useState(initial.watched);
  const [qInput, setQInput] = useState(initial.q);
  const [days, setDays] = useState(7);
  const [sort, setSort] = useState<SectorSort>("watched");
  const [offset, setOffset] = useState(0);
  const debouncedQ = useDebouncedValue(qInput.trim(), 250);
  const queryClient = useQueryClient();
  const refreshGuard = useRef(false);

  // 深链同步：#/sectors?sector=...&category=&watched=1&q=，与 URLSearchParams 双向同步。
  useEffect(() => {
    writeSectorHash({
      sector: selectedId,
      category,
      watched: watchedOnly,
      q: qInput.trim(),
    });
  }, [selectedId, category, watchedOnly, qInput]);

  useEffect(() => {
    const onHash = () => {
      if (!window.location.hash.startsWith("#/sectors")) return;
      const next = readSectorHash();
      setSelectedId(next.sector);
      setCategory(next.category);
      setWatchedOnly(next.watched);
      setQInput(next.q);
    };
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  useEffect(() => {
    setOffset(0);
  }, [category, watchedOnly, debouncedQ, days, sort]);

  const overview = useSectorOverview({
    days,
    category: category || undefined,
    q: debouncedQ || undefined,
    watched: watchedOnly || undefined,
    sort,
    limit: PAGE_SIZE,
    offset,
  });
  const status = useSectorStatus();
  const detail = useSectorDetail(selectedId || null, days);
  const refresh = useSectorRefresh();
  const addWatch = useAddSectorWatch();
  const removeWatch = useRemoveSectorWatch();

  const items = overview.data?.items ?? [];
  const total = overview.data?.total ?? 0;
  const cooldownMs = status.data?.cooldown_remaining_ms ?? 0;

  const selectSector = (sectorId: string) => {
    setSelectedId(sectorId);
  };

  const toggleWatch = (item: SectorOverviewItem) => {
    if (item.watched) {
      removeWatch.mutate(item.sector_id, {
        onSuccess: () => notify(`已取消观察「${item.sector_name}」`, "ok"),
        onError: (error) => notify(errorText(error), "err"),
      });
    } else {
      addWatch.mutate(
        { sector_id: item.sector_id },
        {
          onSuccess: () => notify(`已加入观察「${item.sector_name}」`, "ok"),
          onError: (error) => notify(errorText(error), "err"),
        },
      );
    }
  };

  const refreshLocal = () => {
    void queryClient.invalidateQueries({ queryKey: ["sectors"] });
    void status.refetch();
    notify("已重新读取本地数据（未访问上游）", "ok");
  };

  const refreshSelected = () => {
    if (!selectedId || refresh.isPending || refreshGuard.current) return;
    refreshGuard.current = true;
    const source = detail.data?.series_source ?? undefined;
    refresh.mutate(
      { kind: "snapshot", sector_id: selectedId, source },
      {
        onSuccess: (result) => {
          const upserted = result.upserted;
          notify(
            `刷新完成：${result.kind} · 快照 ${upserted.snapshots} · 成员 ${upserted.members} · 资金流 ${upserted.flows}`,
            "ok",
          );
          void status.refetch();
        },
        onError: (error) => {
          notify(errorText(error), "err");
          void status.refetch();
        },
        onSettled: () => {
          refreshGuard.current = false;
        },
      },
    );
  };

  const hasPrev = offset > 0;
  const hasNext = offset + PAGE_SIZE < total;

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="02b / 板块中心"
        title="板块中心"
        note="只读本地板块目录、7 日快照与资金流；默认不请求上游；手动刷新与采集任务受 5 秒串行限流。金额与涨跌幅单位未确认时按原始值展示，不换算为元，不构成投资建议。"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <a href="#/collect" className="text-[11.5px] text-primary hover:underline">
              去采集任务
            </a>
            <Button size="sm" variant="ghost" onClick={refreshLocal}>
              刷新本地
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={!selectedId || refresh.isPending}
              onClick={refreshSelected}
            >
              {refresh.isPending ? "刷新中…" : "刷新选中板块"}
            </Button>
          </div>
        }
      />

      <Panel bodyClassName="space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <label className="flex items-center gap-1.5 text-[11.5px] text-muted">
            类别
            <Select
              aria-label="板块类别"
              value={category}
              onChange={(event) => setCategory(event.target.value)}
              className="h-8 w-[112px]"
            >
              {CATEGORY_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </Select>
          </label>
          <Input
            value={qInput}
            onChange={(event) => setQInput(event.target.value)}
            placeholder="搜索名称 / 代码 / 别名"
            aria-label="搜索板块"
            className="w-[220px]"
          />
          <Button
            size="sm"
            variant={watchedOnly ? "primary" : "outline"}
            aria-pressed={watchedOnly}
            onClick={() => setWatchedOnly((value) => !value)}
          >
            仅看观察
          </Button>
          <div className="flex items-center gap-1" role="group" aria-label="统计天数">
            {DAY_OPTIONS.map((option) => (
              <Button
                key={option.value}
                size="sm"
                variant={days === option.value ? "primary" : "outline"}
                aria-pressed={days === option.value}
                onClick={() => setDays(option.value)}
              >
                {option.label}
              </Button>
            ))}
          </div>
          <label className="flex items-center gap-1.5 text-[11.5px] text-muted">
            排序
            <Select
              aria-label="排序方式"
              value={sort}
              onChange={(event) => setSort(event.target.value as SectorSort)}
              className="h-8 w-[120px]"
            >
              {SORT_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </Select>
          </label>
          {cooldownMs > 0 && (
            <Badge tone="err">上游冷却中 {Math.ceil(cooldownMs / 1000)}s</Badge>
          )}
          {selectedId && (
            <span className="ml-auto font-mono text-[11px] text-faint">
              已选 {selectedId}
            </span>
          )}
        </div>
        <ErrorLine error={refresh.isError ? refresh.error : null} />
        {selectedId && (
          <p className="text-[11px] text-faint">
            手动刷新只针对当前选中板块的一个数据集（{detail.data?.series_source ?? "默认来源"}），
            pending 时禁用，不自动重试。
          </p>
        )}
      </Panel>

      <SectorStatusLine
        data={status.data}
        loading={status.isLoading}
        error={status.isError ? status.error : null}
        onRefetch={() => void status.refetch()}
      />

      {overview.isError && <ErrorLine error={overview.error} />}
      {overview.data && (overview.data.degraded || overview.data.warnings.length > 0) && (
        <div className="rounded-[4px] border border-warn/35 bg-warn/10 px-4 py-2.5 text-[11.5px] text-warn">
          {overview.data.degraded && <p>部分数据源降级：仍展示本地已有结果。</p>}
          {overview.data.warnings.length > 0 && (
            <ul className="space-y-0.5">
              {overview.data.warnings.map((warning) => (
                <li key={warning}>{warning}</li>
              ))}
            </ul>
          )}
        </div>
      )}

      <Panel
        id="sector-overview"
        title="七日总览"
        hint={
          overview.data
            ? `as_of ${overview.data.as_of} · 共 ${overview.data.total} 个板块 · 第 ${overview.data.offset + 1}–${Math.min(overview.data.offset + overview.data.items.length, overview.data.total)} 个 · 只读本地`
            : "只读本地"
        }
        bodyClassName="p-0"
      >
        {overview.isLoading && (
          <div className="space-y-2 p-4">
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-full" />
          </div>
        )}
        {!overview.isLoading && items.length === 0 && !overview.isError && (
          <EmptyState
            title="本地尚无板块数据"
            hint={
              overview.data?.warnings[0] ??
              "请先在「采集」运行板块采集任务，或选中板块后手动刷新（受 5 秒串行限流）。"
            }
          />
        )}
        {!overview.isLoading && items.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[1180px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line text-left text-[11px] text-faint">
                  <th className="w-9 py-2 pr-2 pl-4 font-normal">观察</th>
                  <th className="py-2 pr-3 font-normal">板块</th>
                  <th className="py-2 pr-3 font-normal">类别</th>
                  <th className="py-2 pr-3 font-normal">最新交易日</th>
                  <th className="py-2 pr-3 font-normal">最新点位</th>
                  <th className="py-2 pr-3 font-normal">涨跌幅</th>
                  <th className="py-2 pr-3 font-normal">涨 / 跌</th>
                  <th className="py-2 pr-3 font-normal">主力净额</th>
                  <th className="py-2 pr-3 font-normal">7 日</th>
                  <th className="py-2 pr-3 font-normal">来源</th>
                  <th className="py-2 pr-3 font-normal">状态</th>
                  <th className="py-2 pr-4 font-normal">入库时间</th>
                </tr>
              </thead>
              <tbody>
                {items.map((item) => {
                  const selected = item.sector_id === selectedId;
                  const latest = item.latest;
                  const watchPending = addWatch.isPending || removeWatch.isPending;
                  return (
                    <tr
                      key={item.sector_id}
                      aria-selected={selected}
                      onClick={() => selectSector(item.sector_id)}
                      className={`cursor-pointer border-b border-line-soft/60 transition-colors last:border-b-0 ${
                        selected ? "bg-raised" : "hover:bg-raised/60"
                      }`}
                    >
                      <td className="py-2 pr-2 pl-4">
                        <button
                          type="button"
                          aria-label={
                            item.watched
                              ? `取消观察 ${item.sector_name}`
                              : `加入观察 ${item.sector_name}`
                          }
                          aria-pressed={item.watched}
                          disabled={watchPending}
                          onClick={(event) => {
                            event.stopPropagation();
                            toggleWatch(item);
                          }}
                          className={`inline-grid h-6 w-6 place-items-center rounded-[2px] transition-colors disabled:opacity-45 ${
                            item.watched ? "text-primary" : "text-faint hover:text-primary"
                          }`}
                        >
                          <Star
                            size={14}
                            strokeWidth={1.7}
                            fill={item.watched ? "currentColor" : "none"}
                          />
                        </button>
                      </td>
                      <td className="py-2 pr-3">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span className="font-medium text-fg">{item.sector_name}</span>
                          <span className="font-mono text-[10.5px] text-faint">
                            {item.sector_code}
                          </span>
                        </div>
                        <div className="flex flex-wrap items-center gap-1">
                          <span className="font-mono text-[10px] text-faint">
                            {item.sector_id}
                          </span>
                          {item.aliases.map((alias) => (
                            <Badge key={alias}>{alias}</Badge>
                          ))}
                        </div>
                        {item.warnings.length > 0 && (
                          <div className="mt-0.5 text-[10px] leading-snug text-warn">
                            {item.warnings[0]}
                          </div>
                        )}
                      </td>
                      <td className="py-2 pr-3 text-muted">
                        {sectorCategoryLabel(item.category)}
                      </td>
                      <td className="py-2 pr-3 font-mono text-muted">
                        {latest?.trade_date ?? "—"}
                      </td>
                      <td className="py-2 pr-3 font-mono text-fg tabular-nums">
                        {latest?.index_value === null || latest?.index_value === undefined
                          ? "—"
                          : latest.index_value.toFixed(2)}
                      </td>
                      <td className="py-2 pr-3 font-mono tabular-nums">
                        {latest?.change_pct === null || latest?.change_pct === undefined ? (
                          <span className="text-faint">—</span>
                        ) : (
                          <span
                            className="text-muted"
                            title="涨跌幅单位未确认，仅详情中按原始值展示"
                          >
                            {latest.change_pct.toFixed(2)}
                            <span className="ml-1 text-[10px] text-faint">原始</span>
                          </span>
                        )}
                      </td>
                      <td className="py-2 pr-3 font-mono text-muted tabular-nums">
                        {latest?.up_count ?? "—"} / {latest?.down_count ?? "—"}
                      </td>
                      <td className="py-2 pr-3 font-mono whitespace-nowrap tabular-nums">
                        {item.flow_latest?.main_net === null ||
                        item.flow_latest?.main_net === undefined ? (
                          <span className="text-faint">—</span>
                        ) : (
                          <span
                            className={sectorNetTone(item.flow_latest.main_net)}
                            title={
                              item.flow_latest.amount_unit === "unknown"
                                ? "金额单位未确认，按原始值展示"
                                : `单位：${item.flow_latest.amount_unit}`
                            }
                          >
                            {formatSectorAmount(
                              item.flow_latest.main_net,
                              item.flow_latest.amount_unit,
                            )}
                          </span>
                        )}
                      </td>
                      <td className="py-1.5 pr-3 align-middle">
                        {item.chart_metric === null || item.seven_day.length === 0 ? (
                          <span className="text-[11px] text-faint">—</span>
                        ) : (
                          <div className="w-[130px]">
                            <SectorSevenDayChart
                              points={compactPoints(item)}
                              metric={
                                item.chart_metric === "change_pct"
                                  ? "change_pct"
                                  : "index_value"
                              }
                              title={`${item.sector_name} 七日`}
                              compact
                            />
                          </div>
                        )}
                      </td>
                      <td className="py-2 pr-3">
                        <div className="flex flex-wrap gap-1">
                          {item.series_source && (
                            <Badge tone="run">序列 {item.series_source}</Badge>
                          )}
                          {item.flow_source && <Badge>资金 {item.flow_source}</Badge>}
                          {item.mixed_source && <Badge tone="warn">多源</Badge>}
                          {item.chart_metric === null && <Badge tone="warn">无指标线</Badge>}
                        </div>
                      </td>
                      <td className="py-2 pr-3">
                        <div className="flex flex-wrap items-center gap-1">
                          <Badge tone={statusTone(item.status)}>
                            {sectorStatusLabel(item.status)}
                          </Badge>
                          {item.stale && <Badge tone="warn">过期</Badge>}
                          {item.warnings.length > 0 && (
                            <span
                              className="text-[10.5px] text-warn"
                              title={item.warnings.join("；")}
                            >
                              {item.warnings.length} 提示
                            </span>
                          )}
                        </div>
                      </td>
                      <td className="py-2 pr-4 font-mono text-[11px] whitespace-nowrap text-faint">
                        {item.fetched_at ? formatDateTime(item.fetched_at) : "—"}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
        {total > PAGE_SIZE && (
          <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-2.5 text-[11.5px] text-muted">
            <span className="font-mono">
              {offset + 1}–{Math.min(offset + PAGE_SIZE, total)} / {total}
            </span>
            <Button
              size="sm"
              variant="ghost"
              disabled={!hasPrev}
              onClick={() => setOffset(Math.max(0, offset - PAGE_SIZE))}
            >
              上一页
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={!hasNext}
              onClick={() => setOffset(offset + PAGE_SIZE)}
            >
              下一页
            </Button>
          </div>
        )}
      </Panel>

      {selectedId ? (
        <SectorDetailPanel sectorId={selectedId} days={days} />
      ) : (
        <Panel title="板块详情" hint="从上方列表选择一个板块，或使用 #/sectors?sector= 深链">
          <EmptyState
            title="尚未选择板块"
            hint="点击总览中的任意板块，查看 7 日走势、资金流、成员与相关新闻。"
          />
        </Panel>
      )}
    </div>
  );
}
