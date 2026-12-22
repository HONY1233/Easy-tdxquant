// 我的数据：先搜一只票，再看它有什么、缺什么，直接导出或补齐。
//
// 不做数据集浏览器：按数据集翻页、写 SQL、调 RPC 都留在高级页。
// 日常问题只有一个——"这只票的数据全不全"。
import { useMemo, useState } from "react";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { notify } from "@/components/toast";
import { useTaskActions, useTasks } from "@/api/collect";
import {
  useMarketCoverage,
  useRelatedNews,
  useStockSearch,
  useStockSummary,
  type StockHit,
  type SymbolDataset,
} from "@/api/stocks";
import { formatCount } from "@/lib/format";

/** 数据集 key → 导出端点里的名字（只有 reports 不同）。 */
const EXPORT_NAME: Record<string, string> = { reports: "financial-reports" };

/** 「导出全部」一次性打包所有与个股有关的数据集。 */
const ALL_EXPORT = "klines,quotes,minutes,ticks,f10,financials,financial-reports";

/** 数据集 key → 采集任务 dataset 前缀；补齐就是立刻跑这个任务。 */
const TASK_PREFIX: Record<string, string> = {
  klines: "kline",
  quotes: "quote",
  minutes: "minute",
  ticks: "tick",
  f10: "f10",
  financials: "financ",
  reports: "financ",
};

function dayOf(value: string | null): string | null {
  return value ? value.slice(0, 10) : null;
}

function staleDays(to: string | null): number | null {
  const day = dayOf(to);
  if (!day) return null;
  const then = new Date(`${day}T00:00:00`).getTime();
  if (Number.isNaN(then)) return null;
  return Math.floor((Date.now() - then) / 86_400_000);
}

function statusOf(dataset: SymbolDataset): { label: string; tone: "default" | "ok" | "warn" } {
  if (dataset.rows === 0) return { label: "未采集", tone: "default" };
  const days = staleDays(dataset.to);
  if (days !== null && days > 7) return { label: "较旧", tone: "warn" };
  return { label: "正常", tone: "ok" };
}

export function DataView() {
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [selected, setSelected] = useState<StockHit | null>(null);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [exportFrom, setExportFrom] = useState("");
  const [exportTo, setExportTo] = useState("");

  const search = useStockSearch(query);
  const summary = useStockSummary(selected?.code ?? null);
  const coverage = useMarketCoverage();
  const tasks = useTasks(true);
  const actions = useTaskActions();
  const relatedKeyword = selected ? (selected.name ?? summary.data?.name ?? selected.code) : null;
  const relatedNews = useRelatedNews(relatedKeyword);

  const hits = useMemo(() => {
    if (!open || query.trim().length < 2) return [];
    return search.data?.items ?? [];
  }, [open, query, search.data]);

  const pick = (hit: StockHit) => {
    setSelected(hit);
    setQuery(hit.name ?? hit.code);
    setOpen(false);
  };

  const datasets = summary.data?.datasets ?? [];
  const exportQuery = (extra?: Record<string, string>) => {
    const params = new URLSearchParams({ code: selected?.code ?? "" });
    if (exportFrom) params.set("from", exportFrom);
    if (exportTo) params.set("to", exportTo);
    for (const [key, value] of Object.entries(extra ?? {})) params.set(key, value);
    return params.toString();
  };
  const reversed = Boolean(exportFrom && exportTo && exportFrom > exportTo);
  const have = datasets.filter((dataset) => dataset.rows > 0).length;
  const latest = datasets
    .map((dataset) => dayOf(dataset.to))
    .filter((day): day is string => Boolean(day))
    .sort()
    .at(-1);

  const refill = (dataset: SymbolDataset) => {
    if (!selected) return;
    const prefix = TASK_PREFIX[dataset.key];
    const task = tasks.data?.find((item) => item.dataset.startsWith(prefix));
    if (!task) {
      notify(`还没有「${dataset.label}」的采集任务，去「采集」打开对应套餐`, "err");
      return;
    }
    if (!task.enabled) {
      notify(`任务「${task.name}」已停用，去「采集」恢复后再补齐`, "err");
      return;
    }
    setBusyKey(dataset.key);
    actions.runNow.mutate(task.id, {
      onSuccess: (result) => notify(`已触发「${task.name}」补齐（运行 #${result.run_id}）`, "ok"),
      onError: (error) => notify(String(error), "err"),
      onSettled: () => setBusyKey(null),
    });
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="04 / 我的数据"
        title="我的数据"
        note="搜一只票，看它有哪些数据、缺什么；能补的直接补，能导的直接导。"
      />

      <Panel bodyClassName="p-3">
        <div className="relative">
          <div className="flex flex-wrap items-center gap-2">
            <Input
              value={query}
              placeholder="输入代码或名称，例如 sh600519、600519、贵州茅台"
              className="max-w-md flex-1"
              onChange={(event) => {
                setQuery(event.target.value);
                setOpen(true);
              }}
              onFocus={() => setOpen(true)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && hits.length > 0) pick(hits[0]);
                if (event.key === "Escape") setOpen(false);
              }}
            />
            <Button size="sm" disabled={query.trim().length < 2} onClick={() => setOpen(true)}>
              搜索
            </Button>
            {selected && (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => {
                  setSelected(null);
                  setQuery("");
                  setOpen(false);
                }}
              >
                换一只
              </Button>
            )}
          </div>

          {hits.length > 0 && (
            <div className="absolute z-20 mt-1 max-h-72 w-full max-w-md overflow-auto rounded-[3px] border border-line bg-panel shadow-lg">
              {hits.map((hit) => (
                <button
                  key={hit.code}
                  type="button"
                  onClick={() => pick(hit)}
                  className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[12.5px] hover:bg-raised"
                >
                  <span className="font-mono text-[11.5px] text-muted">{hit.code}</span>
                  <span className="min-w-0 flex-1 truncate text-fg">{hit.name ?? "（名称未知）"}</span>
                </button>
              ))}
            </div>
          )}
        </div>
        <p className="mt-2 text-[11.5px] text-faint">
          {search.data?.source === "code_only"
            ? "名称索引还在建立（首次启动要等一会儿），现在可以直接输入 6 位代码查询。"
            : "支持 sh600519、600519 和中文名称；名称索引每 10 分钟刷新一次。"}
        </p>
      </Panel>

      <ErrorLine error={search.isError ? search.error : null} />

      {!selected && (
        <>
          <Panel
            title="全市场完整度"
            hint="每张表有多少只票有数据；分母是已入库的 K 线标的"
          >
            <ErrorLine error={coverage.isError ? coverage.error : null} />
            <div className="space-y-2.5">
              {(coverage.data ?? []).map((bar) => {
                const percent = bar.total > 0 ? Math.round((bar.present / bar.total) * 100) : 0;
                return (
                  <div key={bar.key}>
                    <div className="flex items-baseline gap-2 text-[12px]">
                      <span className="w-20 shrink-0 text-fg">{bar.label}</span>
                      <span className="font-mono text-[11.5px] text-muted">
                        {formatCount(bar.present)} / {formatCount(bar.total)}
                      </span>
                      <span
                        className={
                          "ml-auto font-mono text-[11.5px] " +
                          (percent < 90 ? "text-up" : "text-muted")
                        }
                      >
                        {percent}%
                      </span>
                    </div>
                    <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-raised">
                      <div
                        className={"h-full rounded-full " + (percent < 90 ? "bg-up" : "bg-down")}
                        style={{ width: `${Math.min(100, percent)}%` }}
                      />
                    </div>
                  </div>
                );
              })}
              {coverage.isLoading && <p className="text-[12px] text-muted">正在统计…</p>}
              {!coverage.isLoading && (coverage.data ?? []).length === 0 && (
                <p className="text-[12.5px] text-muted">
                  还没有任何 K 线数据。去「采集」打开行情套餐，跑完一次后再回来。
                </p>
              )}
            </div>
          </Panel>
          <p className="text-[11.5px] text-faint">
            需要按数据集浏览、跑 SQL 或直调行情方法？在「高级」分组里。
          </p>
        </>
      )}

      {selected && (
        <>
          <Panel bodyClassName="p-4">
            <div className="flex flex-wrap items-start gap-4">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <h2 className="text-[17px] font-semibold text-fg">
                    {selected.name ?? summary.data?.name ?? "名称未知"}
                  </h2>
                  <span className="font-mono text-[12px] text-muted">{selected.code}</span>
                </div>
                <p className="mt-1 text-[12px] text-muted">
                  {summary.data
                    ? `${have}/${datasets.length} 类数据有记录 · 最近更新 ${latest ?? "—"}`
                    : "正在读取这只票的数据…"}
                </p>
              </div>
              <div className="flex flex-wrap items-end gap-2">
                <label className="text-[11.5px] text-muted">
                  导出开始日期
                  <Input
                    type="date"
                    aria-label="导出开始日期"
                    className="mt-1 h-7 w-36 text-[12px]"
                    value={exportFrom}
                    max={exportTo || undefined}
                    onChange={(event) => setExportFrom(event.target.value)}
                  />
                </label>
                <label className="text-[11.5px] text-muted">
                  导出结束日期
                  <Input
                    type="date"
                    aria-label="导出结束日期"
                    className="mt-1 h-7 w-36 text-[12px]"
                    value={exportTo}
                    min={exportFrom || undefined}
                    onChange={(event) => setExportTo(event.target.value)}
                  />
                </label>
                <a
                  href={
                    reversed
                      ? undefined
                      : `/api/export/${ALL_EXPORT}?${exportQuery({ format: "zip" })}`
                  }
                  download
                  aria-disabled={reversed}
                  className={reversed ? "pointer-events-none opacity-50" : undefined}
                >
                  <Button size="sm" variant="outline" disabled={reversed}>
                    导出全部
                  </Button>
                </a>
              </div>
            </div>
            <p className="mt-2 text-[11.5px] text-faint">
              日期留空则不按日期筛选；只填一端则从该日期起或到该日期止，起止日期均包含当天。
              导出仍沿用原有的 limit/offset 行数限制。F10 按抓取日期、行情快照按时间筛选；新闻优先用完整发布日期，缺日期或只有月日时按首次发现日期。
            </p>
            {reversed && <p className="mt-1 text-[11.5px] text-down">开始日期不能晚于结束日期。</p>}
          </Panel>

          <ErrorLine error={summary.isError ? summary.error : null} />

          <Panel title="数据明细" hint="缺什么、旧不旧，一眼能看到" bodyClassName="p-0">
            <div className="divide-y divide-line-soft/60">
              {datasets.map((dataset) => {
                const status = statusOf(dataset);
                const fixable = dataset.rows === 0 || status.tone === "warn";
                return (
                  <div
                    key={dataset.key}
                    className="flex flex-wrap items-center gap-2 px-3.5 py-2.5 text-[12.5px]"
                  >
                    <span className="w-24 shrink-0 text-fg">{dataset.label}</span>
                    <span className="w-24 shrink-0 font-mono text-[11.5px] text-muted">
                      {dataset.rows > 0 ? `${formatCount(dataset.rows)} 行` : "—"}
                    </span>
                    <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-faint">
                      {dataset.from && dataset.to
                        ? `${dayOf(dataset.from)} ~ ${dayOf(dataset.to)}`
                        : dataset.to
                          ? `到 ${dayOf(dataset.to)}`
                          : "—"}
                    </span>
                    <Badge tone={status.tone}>{status.label}</Badge>
                    <div className="flex shrink-0 items-center gap-1">
                      <a
                        href={
                          reversed || dataset.rows === 0
                            ? undefined
                            : `/api/export/${EXPORT_NAME[dataset.key] ?? dataset.key}?${exportQuery()}`
                        }
                        download
                        aria-disabled={reversed || dataset.rows === 0}
                        className={
                          reversed || dataset.rows === 0
                            ? "pointer-events-none opacity-50"
                            : undefined
                        }
                      >
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={dataset.rows === 0 || reversed}
                        >
                          导出
                        </Button>
                      </a>
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={!fixable || busyKey === dataset.key}
                        onClick={() => refill(dataset)}
                      >
                        {busyKey === dataset.key ? "已触发" : "补齐"}
                      </Button>
                    </div>
                  </div>
                );
              })}
              {summary.isLoading && (
                <p className="px-3.5 py-6 text-center text-[12.5px] text-muted">读取中…</p>
              )}
            </div>
          </Panel>

          <Panel
            title="相关快讯与电报"
            hint={
              relatedKeyword
                ? `已入库新闻中搜索「${relatedKeyword}」最近 ${formatCount(relatedNews.data?.length ?? 0)} 条`
                : undefined
            }
            bodyClassName="p-0"
          >
            <ErrorLine error={relatedNews.isError ? relatedNews.error : null} />
            {relatedNews.isLoading && (
              <p className="px-3.5 py-4 text-[12px] text-muted">正在检索已入库新闻…</p>
            )}
            {!relatedNews.isLoading && !relatedNews.isError && relatedNews.data?.length === 0 && (
              <p className="px-3.5 py-4 text-[12px] text-muted">
                没有找到相关快讯；可先到「采集」启用新闻/财联社任务。
              </p>
            )}
            <div className="divide-y divide-line-soft/60">
              {(relatedNews.data ?? []).map((item) => (
                <div key={item.id} className="px-3.5 py-2">
                  <div className="flex flex-wrap items-center gap-2 font-mono text-[11px] text-faint">
                    <span>{item.published_at ?? "—"}</span>
                    <Badge>{item.source === "cls" ? "财联社" : item.source}</Badge>
                    {item.category && <Badge tone="run">{item.category}</Badge>}
                    {item.url && (
                      <a
                        href={item.url}
                        target="_blank"
                        rel="noreferrer"
                        className="ml-auto hover:text-primary"
                      >
                        原文 ↗
                      </a>
                    )}
                  </div>
                  <p className="mt-1 text-[12.5px] font-medium text-fg">{item.title}</p>
                  {item.summary && (
                    <p className="mt-0.5 line-clamp-2 text-[11.5px] text-muted">{item.summary}</p>
                  )}
                </div>
              ))}
            </div>
          </Panel>

          <p className="text-[11.5px] text-faint">
            「补齐」会立即运行包含这只票的采集任务；任务缺失或被停用时，先去「采集」打开对应套餐。
          </p>
        </>
      )}
    </div>
  );
}
