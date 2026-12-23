// 我的数据：先搜一只票，再看它有什么、缺什么，直接导出或补齐。
//
// 不做数据集浏览器：按数据集翻页、写 SQL、调 RPC 都留在高级页。
// 日常问题只有一个——"这只票的数据全不全"。
import { useEffect, useMemo, useRef, useState } from "react";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { notify } from "@/components/toast";
import { useTaskActions, useTasks } from "@/api/collect";
import {
  useMarketCoverage,
  useRebuildStockProjection,
  useRelatedNews,
  useStockBusinessComposition,
  useStockBuybacks,
  useStockCapitalChanges,
  useStockDividends,
  useStockFinancials,
  useStockOverview,
  useStockSearch,
  useStockRestrictedDetails,
  useStockRestrictedListings,
  useStockShareCapital,
  useStockShareholderCounts,
  useStockStatements,
  useStockSummary,
  useStockValuation,
  type StockFinancialMetric,
  type StockFinancialStatement,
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

/** 从 HashRouter 地址读取个股深链（#/data?code=...），不依赖 Router 上下文。 */
function fromTelegraphHash(): boolean {
  return /[?&]from=telegraph(?:&|$)/.test(window.location.hash);
}

function stockCodeFromHash(): string {
  const match = /[?&]code=([^&#]+)/.exec(window.location.hash);
  if (!match) return "";
  try {
    return decodeURIComponent(match[1]).trim();
  } catch {
    return "";
  }
}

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

const METRIC_LABELS: Record<string, string> = {
  eps: "每股收益",
  bvps: "每股净资产",
  total_assets: "总资产",
  net_assets: "净资产",
  revenue: "营业收入",
  net_profit: "净利润",
  operating_profit: "营业利润",
  total_shares: "总股本",
  float_shares: "流通股本",
  shareholders: "股东户数",
};

const PROFILE_FIELD_LABELS: Record<string, string> = {
  name: "名称",
  market: "市场",
  industry_code: "行业代码",
  province_code: "地区代码",
  ipo_date: "上市日期",
  total_shares: "总股本",
  float_shares: "流通股本",
  shareholders: "股东户数",
  stock_type: "证券类别",
  themes_json: "主题概念",
};

function formatBig(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return "—";
  const abs = Math.abs(value);
  if (abs >= 100_000_000) return `${(value / 100_000_000).toFixed(2)} 亿`;
  if (abs >= 10_000) return `${(value / 10_000).toFixed(2)} 万`;
  return value.toLocaleString("zh-CN", { maximumFractionDigits: 2 });
}

function formatShare(value: number | null): string {
  return value === null ? "—" : `${formatBig(value)}股`;
}

function formatListingShares(row: {
  unlock_shares: number | null;
  unlock_shares_wan: number | null;
}): string {
  if (row.unlock_shares !== null) return formatShare(row.unlock_shares);
  if (row.unlock_shares_wan !== null) return `${row.unlock_shares_wan.toFixed(2)} 万股`;
  return "—";
}

function formatMetric(metric: StockFinancialMetric): string {
  if (metric.value_num === null) return metric.value_text ?? "—";
  const unit = metric.unit ?? "";
  if (metric.metric_key === "eps" || metric.metric_key === "bvps") {
    return `${metric.value_num.toFixed(2)}${unit}`;
  }
  if (metric.metric_key === "shareholders") {
    return `${Math.round(metric.value_num).toLocaleString("zh-CN")}${unit}`;
  }
  return `${formatBig(metric.value_num)}${unit}`;
}

function formatRatio(value: number | null, suffix = ""): string {
  if (value === null || !Number.isFinite(value)) return "—";
  return `${value.toFixed(2)}${suffix}`;
}

function fieldText(value: string | number | null | undefined): string {
  if (value === null || value === undefined || value === "") return "—";
  return String(value);
}

const STATEMENT_TYPES = [
  { key: "zcfzb", label: "资产负债表" },
  { key: "lyb", label: "利润表" },
  { key: "xjllb", label: "现金流量表" },
] as const;
type StatementType = (typeof STATEMENT_TYPES)[number]["key"];

function statementTypeLabel(type: string): string {
  return STATEMENT_TYPES.find((item) => item.key === type)?.label ?? type;
}

function formatStatementValue(row: StockFinancialStatement): string {
  if (row.value_num !== null) {
    return row.value_num.toLocaleString("zh-CN", { maximumFractionDigits: 2 });
  }
  return row.value_text ?? "—";
}

function dataStatusLabel(status: string): { label: string; tone: "default" | "ok" | "warn" | "err" } {
  if (status === "complete") return { label: "核心数据完整", tone: "ok" };
  if (status === "partial") return { label: "部分数据缺失", tone: "warn" };
  return { label: "暂无核心数据", tone: "default" };
}

export function DataView() {
  const [initialCode] = useState(stockCodeFromHash);
  const [query, setQuery] = useState(initialCode);
  const [open, setOpen] = useState(false);
  const [selected, setSelected] = useState<StockHit | null>(null);
  const [pendingCode, setPendingCode] = useState(initialCode);
  const [fromTelegraph, setFromTelegraph] = useState(fromTelegraphHash);
  const lastHashCode = useRef(initialCode);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [exportFrom, setExportFrom] = useState("");
  const [exportTo, setExportTo] = useState("");

  const search = useStockSearch(query);
  const summary = useStockSummary(selected?.code ?? null);
  const overview = useStockOverview(selected?.code ?? null);
  const financials = useStockFinancials(selected?.code ?? null);
  const valuation = useStockValuation(selected?.code ?? null);
  const statements = useStockStatements(selected?.code ?? null);
  const shareCapital = useStockShareCapital(selected?.code ?? null, 20);
  const shareholderCounts = useStockShareholderCounts(selected?.code ?? null, 20);
  const dividends = useStockDividends(selected?.code ?? null, 20);
  const business = useStockBusinessComposition(selected?.code ?? null);
  const capitalChanges = useStockCapitalChanges(selected?.code ?? null, 200);
  const buybacks = useStockBuybacks(selected?.code ?? null, 200);
  const restrictedListings = useStockRestrictedListings(selected?.code ?? null, 200);
  const restrictedDetails = useStockRestrictedDetails(selected?.code ?? null, 500);
  const rebuildProjection = useRebuildStockProjection(selected?.code ?? null);
  const [statementType, setStatementType] = useState<StatementType | null>(null);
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
    setPendingCode("");
    setOpen(false);
  };

  // 同一路由内从电报再次跳到另一只票时，深链参数会变化；重新按代码定位。
  useEffect(() => {
    const sync = () => {
      setFromTelegraph(fromTelegraphHash());
      const code = stockCodeFromHash();
      if (!code || code === lastHashCode.current) return;
      lastHashCode.current = code;
      setPendingCode(code);
      setQuery(code);
      setSelected(null);
      setOpen(false);
    };
    window.addEventListener("hashchange", sync);
    return () => window.removeEventListener("hashchange", sync);
  }, []);

  useEffect(() => {
    setStatementType(null);
  }, [selected?.code]);

  // 搜索命中后自动打开对应个股；找不到或请求失败就退回普通搜索态。
  useEffect(() => {
    if (!pendingCode || selected) return;
    if (search.isLoading) return;
    const hit = search.data?.items.find((item) => item.code === pendingCode);
    if (hit) {
      setSelected(hit);
      setQuery(hit.name ?? hit.code);
      setOpen(false);
    }
    setPendingCode("");
  }, [pendingCode, search.data, search.isLoading, selected]);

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
  const profile = overview.data?.profile ?? null;
  const dataStatus = overview.data?.data_status ?? null;
  const latestPeriod =
    financials.data?.periods.at(0) ?? overview.data?.financials.latest_period ?? null;
  const metricSource = financials.data
    ? financials.data.metrics
    : (overview.data?.financials.latest_metrics ?? []);
  const latestMetrics = metricSource.filter(
    (metric) =>
      !latestPeriod ||
      (metric.report_date === latestPeriod.report_date &&
        metric.period_type === latestPeriod.period_type),
  );
  const latestValuation =
    valuation.data?.items.at(0) ?? overview.data?.valuation.latest ?? null;
  const statementRows = statements.data?.items ?? [];
  const availableStatementTypes = STATEMENT_TYPES.filter((type) =>
    statementRows.some((row) => row.report_type === type.key),
  );
  const activeStatementType =
    statementType ?? availableStatementTypes[0]?.key ?? "zcfzb";
  const statementRowsForType = statementRows.filter(
    (row) => row.report_type === activeStatementType,
  );
  const activeStatementDate =
    statementRowsForType
      .map((row) => row.report_date)
      .sort()
      .at(-1) ?? null;
  const activeStatementRows = activeStatementDate
    ? statementRowsForType.filter((row) => row.report_date === activeStatementDate)
    : [];
  const latestCapital =
    shareCapital.data?.items.at(0) ?? overview.data?.share_capital.latest ?? null;
  const latestShareholder =
    shareholderCounts.data?.items.at(0) ??
    overview.data?.shareholder_counts.latest ??
    null;
  const latestDividend =
    dividends.data?.items.at(0) ?? overview.data?.dividends.latest ?? null;
  const businessRows = business.data?.items ?? [];
  const latestBusinessDate =
    businessRows[0]?.report_date ??
    overview.data?.business_composition?.latest_report_date ??
    null;
  const latestBusinessRows = latestBusinessDate
    ? businessRows.filter((row) => row.report_date === latestBusinessDate)
    : [];
  const businessGroups: Array<{ category: string; rows: typeof latestBusinessRows }> = [];
  for (const row of latestBusinessRows) {
    const category = row.category || "未分类";
    const existing = businessGroups.find((group) => group.category === category);
    if (existing) {
      existing.rows.push(row);
    } else {
      businessGroups.push({ category, rows: [row] });
    }
  }
  const capitalChangeRows = capitalChanges.data?.items ?? [];
  const buybackRows = buybacks.data?.items ?? [];
  const restrictedListingRows = restrictedListings.data?.items ?? [];
  const restrictedDetailRows = restrictedDetails.data?.items ?? [];
  const latest = datasets
    .map((dataset) => dayOf(dataset.to))
    .filter((day): day is string => Boolean(day))
    .sort()
    .at(-1);
  const completeness = datasets.length > 0 ? Math.round((have / datasets.length) * 100) : 0;
  const ringCircumference = 2 * Math.PI * 20;
  const ringDash = Math.round((completeness / 100) * ringCircumference);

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
        eyebrow="06 / 我的数据"
        title="我的数据"
        note="搜一只票，看它有哪些数据、缺什么；能补的直接补，能导的直接导。"
        actions={
          fromTelegraph ? (
            <Button size="sm" variant="ghost" onClick={() => window.history.back()}>
              返回电报
            </Button>
          ) : undefined
        }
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
                  setPendingCode("");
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
                <div className="flex flex-wrap items-baseline gap-2.5">
                  <h2 className="font-display text-[30px] leading-tight font-semibold tracking-[-0.015em] text-fg">
                    {selected.name ?? summary.data?.name ?? "名称未知"}
                  </h2>
                  <span className="font-mono text-[12px] text-faint">{selected.code}</span>
                </div>
                <p className="mt-1 text-[12px] text-muted">
                  {summary.data
                    ? `${have}/${datasets.length} 类数据有记录 · 最近更新 ${latest ?? "—"}`
                    : "正在读取这只票的数据…"}
                </p>
                {summary.data && datasets.length > 0 && (
                  <div
                    className="mt-2.5 flex items-center gap-2.5"
                    aria-label={`数据完整度 ${completeness}%`}
                  >
                    <svg width="52" height="52" viewBox="0 0 52 52" aria-hidden="true" className="flex-none">
                      <circle cx="26" cy="26" r="20" fill="none" stroke="var(--color-raised)" strokeWidth="4" />
                      <circle
                        cx="26"
                        cy="26"
                        r="20"
                        fill="none"
                        stroke="var(--color-primary)"
                        strokeWidth="4"
                        strokeLinecap="round"
                        strokeDasharray={`${ringDash} ${ringCircumference}`}
                        transform="rotate(-90 26 26)"
                      />
                      <text
                        x="26"
                        y="29.5"
                        textAnchor="middle"
                        fontSize="10.5"
                        fill="var(--color-fg)"
                        fontFamily="var(--font-mono)"
                      >
                        {completeness}%
                      </text>
                    </svg>
                    <div className="min-w-0">
                      <p className="text-[10.5px] tracking-[0.02em] text-faint">数据完整度</p>
                      <p className="font-mono text-[11.5px] text-muted">
                        {datasets.length} 类中 {have} 类有记录
                      </p>
                    </div>
                  </div>
                )}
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

          <Panel
            title="核心画像与数据完整度"
            hint={
              dataStatus
                ? `画像 ${dataStatus.stock_profile ? "已入库" : "缺失"} · 财务期间 ${formatCount(dataStatus.stock_financial_periods)} · 估值快照 ${formatCount(dataStatus.stock_valuation_snapshots)} · 报表 ${formatCount(dataStatus.stock_financial_statement_rows)}`
                : "读取本地规范化投影"
            }
            actions={
              <>
                <a
                  href={reversed ? undefined : `/api/export/stock-profile?${exportQuery()}`}
                  download
                  aria-disabled={reversed}
                  className={reversed ? "pointer-events-none opacity-50" : undefined}
                >
                  <Button size="sm" variant="ghost" disabled={reversed}>
                    导出画像
                  </Button>
                </a>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={rebuildProjection.isPending}
                  onClick={() =>
                    rebuildProjection.mutate(undefined, {
                      onSuccess: (result) =>
                        notify(
                          `已重建本地投影：画像 ${result.rebuilt.profiles} · 期间 ${result.rebuilt.periods} · 指标 ${result.rebuilt.metrics} · 报表 ${result.rebuilt.statements ?? 0} · 估值 ${result.rebuilt.valuations} · 股本 ${result.rebuilt.capital_snapshots ?? 0} · 股东 ${result.rebuilt.shareholder_counts ?? 0} · 分红 ${result.rebuilt.dividends ?? 0} · 主营 ${result.rebuilt.business_compositions ?? 0} · 变动 ${result.rebuilt.capital_changes ?? 0} · 回购 ${result.rebuilt.buybacks ?? 0} · 限售 ${result.rebuilt.restricted_listings ?? 0} · 解禁明细 ${result.rebuilt.restricted_details ?? 0}`,
                          "ok",
                        ),
                      onError: (error) => notify(String(error), "err"),
                    })
                  }
                >
                  {rebuildProjection.isPending ? "重建中…" : "重建本地投影"}
                </Button>
              </>
            }
          >
            <ErrorLine error={overview.isError ? overview.error : null} />
            {overview.isLoading ? (
              <p className="text-[12px] text-muted">正在读取核心画像…</p>
            ) : profile ? (
              <>
                <div className="grid gap-x-5 gap-y-2.5 sm:grid-cols-2 lg:grid-cols-3">
                  <div>
                    <p className="text-[10.5px] text-faint">名称</p>
                    <p className="mt-0.5 text-[12.5px] text-fg">{profile.name ?? "—"}</p>
                  </div>
                  <div>
                    <p className="text-[10.5px] text-faint">市场</p>
                    <p className="mt-0.5 font-mono text-[12px] text-fg">
                      {fieldText(profile.market)}
                    </p>
                  </div>
                  <div>
                    <p className="text-[10.5px] text-faint">证券类别</p>
                    <p className="mt-0.5 text-[12.5px] text-fg">
                      {fieldText(profile.stock_type)}
                    </p>
                  </div>
                  <div>
                    <p className="text-[10.5px] text-faint">行业</p>
                    <p className="mt-0.5 text-[12.5px] text-fg">
                      {profile.industry_name ??
                        (profile.industry_code !== null
                          ? `代码 ${profile.industry_code}`
                          : "—")}
                    </p>
                  </div>
                  <div>
                    <p className="text-[10.5px] text-faint">地区代码</p>
                    <p className="mt-0.5 font-mono text-[12px] text-fg">
                      {fieldText(profile.province_code)}
                    </p>
                  </div>
                  <div>
                    <p className="text-[10.5px] text-faint">上市日期</p>
                    <p className="mt-0.5 font-mono text-[12px] text-fg">
                      {fieldText(profile.ipo_date)}
                    </p>
                  </div>
                  <div>
                    <p className="text-[10.5px] text-faint">总股本 / 流通股本</p>
                    <p className="mt-0.5 font-mono text-[12px] text-fg">
                      {formatBig(profile.total_shares)} / {formatBig(profile.float_shares)}
                    </p>
                  </div>
                  <div>
                    <p className="text-[10.5px] text-faint">股东户数</p>
                    <p className="mt-0.5 font-mono text-[12px] text-fg">
                      {profile.shareholders === null
                        ? "—"
                        : `${profile.shareholders.toLocaleString("zh-CN")} 户`}
                    </p>
                  </div>
                  <div>
                    <p className="text-[10.5px] text-faint">来源 / 抓取时间</p>
                    <p className="mt-0.5 truncate font-mono text-[11px] text-muted">
                      {profile.source} · {profile.fetched_at}
                    </p>
                  </div>
                </div>
                {profile.themes.length > 0 && (
                  <div className="mt-3 flex flex-wrap items-center gap-1.5">
                    <span className="text-[10.5px] text-faint">主题概念</span>
                    {profile.themes.map((theme) => (
                      <Badge key={`${theme.topic_id}-${theme.topic_name}`}>
                        {theme.topic_name}
                      </Badge>
                    ))}
                  </div>
                )}
              </>
            ) : (
              <p className="text-[12.5px] text-muted">
                本地还没有这只票的画像投影。采集 F10 基本资料 / 财务快照后会自动生成，也可以点「重建本地投影」从已有本地原始数据重算。
              </p>
            )}

            {dataStatus && (
              <div className="mt-4 border-t border-line-soft pt-3">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge tone={dataStatusLabel(dataStatus.status).tone}>
                    {dataStatusLabel(dataStatus.status).label}
                  </Badge>
                  <Badge tone={dataStatus.profile_status === "present" ? "ok" : "default"}>
                    画像：{dataStatus.profile_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.financials_status === "present" ? "ok" : "default"}>
                    财务：{dataStatus.financials_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.valuation_status === "present" ? "ok" : "default"}>
                    估值：{dataStatus.valuation_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.statements_status === "present" ? "ok" : "default"}>
                    报表：{dataStatus.statements_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.capital_structure_status === "present" ? "ok" : "default"}>
                    股本：{dataStatus.capital_structure_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.shareholder_counts_status === "present" ? "ok" : "default"}>
                    股东：{dataStatus.shareholder_counts_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.dividends_status === "present" ? "ok" : "default"}>
                    分红：{dataStatus.dividends_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.business_composition_status === "present" ? "ok" : "default"}>
                    主营：{dataStatus.business_composition_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.capital_changes_status === "present" ? "ok" : "default"}>
                    变动：{dataStatus.capital_changes_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.buybacks_status === "present" ? "ok" : "default"}>
                    回购：{dataStatus.buybacks_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.restricted_listings_status === "present" ? "ok" : "default"}>
                    限售：{dataStatus.restricted_listings_status === "present" ? "有" : "缺"}
                  </Badge>
                  <Badge tone={dataStatus.restricted_details_status === "present" ? "ok" : "default"}>
                    解禁：{dataStatus.restricted_details_status === "present" ? "有" : "缺"}
                  </Badge>
                  {dataStatus.stale && <Badge tone="warn">抓取已超过 7 天</Badge>}
                  <span className="ml-auto font-mono text-[10.5px] text-faint">
                    规范化 {dataStatus.normalizer_version}
                  </span>
                </div>
                <div className="mt-2 space-y-1 text-[11.5px] text-muted">
                  {dataStatus.missing_fields.profile.length > 0 && (
                    <p>
                      画像缺失字段：
                      {dataStatus.missing_fields.profile
                        .map((field) => PROFILE_FIELD_LABELS[field] ?? field)
                        .join("、")}
                    </p>
                  )}
                  {dataStatus.missing_fields.financials.length > 0 && (
                    <p>
                      最新财务缺失指标：
                      {dataStatus.missing_fields.financials
                        .map((field) => METRIC_LABELS[field] ?? field)
                        .join("、")}
                    </p>
                  )}
                  {dataStatus.missing_fields.valuation.length > 0 && (
                    <p>最新估值缺失字段：{dataStatus.missing_fields.valuation.join("、")}</p>
                  )}
                  {(dataStatus.missing_statement_report_types ?? []).length > 0 && (
                    <p>
                      缺少报表：
                      {(dataStatus.missing_statement_report_types ?? [])
                        .map(statementTypeLabel)
                        .join("、")}
                    </p>
                  )}
                  {dataStatus.fetched_at && (
                    <p className="font-mono text-[10.5px] text-faint">
                      最近抓取 {dataStatus.fetched_at} · 读取仅查本地数据库，不访问网关
                    </p>
                  )}
                </div>
              </div>
            )}
            {rebuildProjection.isError && (
              <ErrorLine error={rebuildProjection.error} />
            )}
          </Panel>

          <Panel
            title="最新财务指标"
            hint={
              latestPeriod
                ? `${latestPeriod.report_date} · ${latestPeriod.period_type} · ${latestPeriod.source}`
                : "来自财务快照的规范化指标"
            }
            actions={
              <a
                href={reversed ? undefined : `/api/export/stock-financials?${exportQuery()}`}
                download
                aria-disabled={reversed}
                className={reversed ? "pointer-events-none opacity-50" : undefined}
              >
                <Button size="sm" variant="ghost" disabled={reversed}>
                  导出财务指标
                </Button>
              </a>
            }
          >
            <ErrorLine error={financials.isError ? financials.error : null} />
            {financials.isLoading && !overview.data ? (
              <p className="text-[12px] text-muted">正在读取财务指标…</p>
            ) : latestMetrics.length > 0 ? (
              <div className="grid gap-x-5 gap-y-3 sm:grid-cols-2 lg:grid-cols-3">
                {latestMetrics.map((metric) => (
                  <div key={`${metric.report_date}-${metric.period_type}-${metric.metric_key}-${metric.source}`}>
                    <p className="text-[10.5px] text-faint">
                      {METRIC_LABELS[metric.metric_key] ?? metric.metric_key}
                    </p>
                    <p className="mt-0.5 font-mono text-[13px] text-fg">
                      {formatMetric(metric)}
                    </p>
                  </div>
                ))}
              </div>
            ) : (
              <p className="text-[12.5px] text-muted">
                还没有财务指标投影。采集「财务快照」或对已有本地数据点「重建本地投影」后会显示。
              </p>
            )}
            {latestPeriod && (
              <p className="mt-3 font-mono text-[10.5px] text-faint">
                期间抓取 {latestPeriod.fetched_at}
                {latestPeriod.announced_at ? ` · 公告 ${latestPeriod.announced_at}` : ""}
                {latestPeriod.available_at ? ` · 可用 ${latestPeriod.available_at}` : ""}
              </p>
            )}
          </Panel>

          <Panel
            title="估值快照"
            hint={
              latestValuation
                ? `${latestValuation.as_of_date} · ${latestValuation.source}`
                : "F10 估值指标"
            }
            actions={
              <a
                href={reversed ? undefined : `/api/export/stock-valuation?${exportQuery()}`}
                download
                aria-disabled={reversed}
                className={reversed ? "pointer-events-none opacity-50" : undefined}
              >
                <Button size="sm" variant="ghost" disabled={reversed}>
                  导出估值
                </Button>
              </a>
            }
          >
            <ErrorLine error={valuation.isError ? valuation.error : null} />
            {valuation.isLoading && !overview.data ? (
              <p className="text-[12px] text-muted">正在读取估值快照…</p>
            ) : latestValuation ? (
              <div className="grid gap-x-5 gap-y-3 sm:grid-cols-2 lg:grid-cols-3">
                <div>
                  <p className="text-[10.5px] text-faint">PE (TTM)</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatRatio(latestValuation.pe_ttm)}
                  </p>
                </div>
                <div>
                  <p className="text-[10.5px] text-faint">PE 百分位</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatRatio(latestValuation.pe_percentile, "%")}
                  </p>
                </div>
                <div>
                  <p className="text-[10.5px] text-faint">PB (MRQ)</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatRatio(latestValuation.pb_mrq)}
                  </p>
                </div>
                <div>
                  <p className="text-[10.5px] text-faint">PB 百分位</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatRatio(latestValuation.pb_percentile, "%")}
                  </p>
                </div>
                <div>
                  <p className="text-[10.5px] text-faint">PCF (TTM)</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatRatio(latestValuation.pcf_ttm)}
                  </p>
                </div>
                <div>
                  <p className="text-[10.5px] text-faint">PS (TTM)</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatRatio(latestValuation.ps_ttm)}
                  </p>
                </div>
                <div>
                  <p className="text-[10.5px] text-faint">PEG</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatRatio(latestValuation.peg)}
                  </p>
                </div>
                <div>
                  <p className="text-[10.5px] text-faint">流通市值</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatBig(latestValuation.float_market_cap)}
                  </p>
                </div>
                <div>
                  <p className="text-[10.5px] text-faint">总市值</p>
                  <p className="mt-0.5 font-mono text-[13px] text-fg">
                    {formatBig(latestValuation.total_market_cap)}
                  </p>
                </div>
              </div>
            ) : (
              <p className="text-[12.5px] text-muted">
                还没有估值快照。采集 F10 估值数据或对已有本地数据点击「重建本地投影」后会显示。
              </p>
            )}
            {latestValuation && (
              <p className="mt-3 font-mono text-[10.5px] text-faint">
                抓取时间 {latestValuation.fetched_at}
              </p>
            )}
          </Panel>

          <Panel
            title="财务报表（三大表）"
            hint={
              activeStatementDate
                ? `${activeStatementDate} · ${statementTypeLabel(activeStatementType)} · ${activeStatementRows.length} 项 · ${statements.data?.items[0]?.source ?? "f10.finance_report"}`
                : "来自 F10 财务报表的按报告期投影"
            }
            actions={
              <a
                href={reversed ? undefined : `/api/export/stock-statements?${exportQuery()}`}
                download
                aria-disabled={reversed}
                className={reversed ? "pointer-events-none opacity-50" : undefined}
              >
                <Button size="sm" variant="ghost" disabled={reversed}>
                  导出财务报表
                </Button>
              </a>
            }
          >
            <ErrorLine error={statements.isError ? statements.error : null} />
            <div className="flex flex-wrap items-center gap-1.5">
              {STATEMENT_TYPES.map((type) => {
                const count = statementRows.filter(
                  (row) => row.report_type === type.key,
                ).length;
                const active = type.key === activeStatementType;
                return (
                  <Button
                    key={type.key}
                    size="sm"
                    variant={active ? "outline" : "ghost"}
                    aria-pressed={active}
                    onClick={() => setStatementType(type.key)}
                  >
                    {type.label}
                    {count > 0 ? ` · ${count}` : ""}
                  </Button>
                );
              })}
            </div>
            {statements.isLoading ? (
              <p className="mt-3 text-[12px] text-muted">正在读取财务报表…</p>
            ) : activeStatementRows.length > 0 ? (
              <div className="mt-3 grid gap-x-5 gap-y-3 sm:grid-cols-2 lg:grid-cols-3">
                {activeStatementRows.map((row) => (
                  <div
                    key={`${row.report_date}-${row.report_type}-${row.field_key}-${row.source}`}
                    title={row.field_note ?? undefined}
                  >
                    <p className="text-[10.5px] text-faint">
                      {row.field_label ?? row.field_key}
                      {!row.field_label && (
                        <span className="ml-1 text-warn">未映射字段</span>
                      )}
                    </p>
                    <p className="mt-0.5 break-all font-mono text-[12.5px] text-fg">
                      {formatStatementValue(row)}
                    </p>
                    {row.field_note && (
                      <p className="mt-0.5 line-clamp-2 text-[10px] text-faint">
                        {row.field_note}
                      </p>
                    )}
                  </div>
                ))}
              </div>
            ) : (
              <p className="mt-3 text-[12.5px] text-muted">
                还没有{statementTypeLabel(activeStatementType)}投影。采集 F10「财务报表」或对已有本地数据点击「重建本地投影」后会显示。
              </p>
            )}
            <p className="mt-3 text-[11px] text-faint">
              字段中文名仅采用已验证的 F10 字典映射（按行业模板与报表类型区分）；未映射字段保留原始键，数值单位不做猜测。
            </p>
          </Panel>

          <Panel
            title="主营业务构成"
            hint={
              latestBusinessDate
                ? `${latestBusinessDate} · ${latestBusinessRows.length} 项 · ${businessRows[0]?.source ?? "f10.business_composition"}`
                : "来自 F10 经营分析（主营构成）"
            }
            actions={
              <a
                href={
                  reversed
                    ? undefined
                    : `/api/export/stock-business-composition?${exportQuery()}`
                }
                download
                aria-disabled={reversed}
                className={reversed ? "pointer-events-none opacity-50" : undefined}
              >
                <Button size="sm" variant="ghost" disabled={reversed}>
                  导出主营构成
                </Button>
              </a>
            }
          >
            <ErrorLine error={business.isError ? business.error : null} />
            {business.isLoading ? (
              <p className="text-[12px] text-muted">正在读取主营业务构成…</p>
            ) : latestBusinessRows.length > 0 ? (
              <div className="space-y-4">
                {businessGroups.map((group) => (
                  <div key={group.category} className="overflow-x-auto">
                    <p className="mb-1.5 text-[11.5px] font-medium text-muted">
                      {group.category}
                    </p>
                    <table className="w-full min-w-[560px] border-collapse text-[12px]">
                      <thead>
                        <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                          <th className="py-1 pr-3 font-normal">构成名称</th>
                          <th className="py-1 pr-3 text-right font-normal">主营收入</th>
                          <th className="py-1 pr-3 text-right font-normal">收入占比</th>
                          <th className="py-1 pr-3 text-right font-normal">主营成本</th>
                          <th className="py-1 pr-3 text-right font-normal">毛利</th>
                          <th className="py-1 text-right font-normal">毛利率</th>
                        </tr>
                      </thead>
                      <tbody>
                        {group.rows.map((row) => (
                          <tr
                            key={`${row.report_date}-${row.category}-${row.sequence}-${row.item_name}-${row.source}`}
                            className="border-b border-line-soft/50 last:border-0"
                          >
                            <td className="py-1.5 pr-3 text-fg">{row.item_name}</td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatBig(row.revenue)}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatRatio(row.revenue_share_pct, "%")}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatBig(row.cost)}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatBig(row.gross_profit)}
                            </td>
                            <td className="py-1.5 text-right font-mono text-fg">
                              {formatRatio(row.gross_margin_pct, "%")}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ))}
              </div>
            ) : (
              <p className="text-[12.5px] text-muted">
                还没有主营业务构成投影。采集 F10「经营分析（主营构成）」或对已有本地数据点击「重建本地投影」后会显示。
              </p>
            )}
            <p className="mt-3 text-[11px] text-faint">
              仅展示最新报告期的行业/产品/地区构成；历史报告期明细可导出 CSV。
            </p>
          </Panel>

          <Panel
            title="股本、股东与分红"
            hint={`股本快照 ${formatCount(shareCapital.data?.items.length ?? overview.data?.share_capital.count ?? 0)} · 股东户数 ${formatCount(shareholderCounts.data?.items.length ?? overview.data?.shareholder_counts.count ?? 0)} · 分红方案 ${formatCount(dividends.data?.items.length ?? overview.data?.dividends.count ?? 0)}`}
            actions={
              <>
                {[
                  ["stock-share-capital", "导出股本"],
                  ["stock-shareholder-counts", "导出股东户数"],
                  ["stock-dividends", "导出分红"],
                ].map(([dataset, label]) => (
                  <a
                    key={dataset}
                    href={reversed ? undefined : `/api/export/${dataset}?${exportQuery()}`}
                    download
                    aria-disabled={reversed}
                    className={reversed ? "pointer-events-none opacity-50" : undefined}
                  >
                    <Button size="sm" variant="ghost" disabled={reversed}>
                      {label}
                    </Button>
                  </a>
                ))}
              </>
            }
          >
            <ErrorLine
              error={
                shareCapital.isError
                  ? shareCapital.error
                  : shareholderCounts.isError
                    ? shareholderCounts.error
                    : dividends.isError
                      ? dividends.error
                      : null
              }
            />
            <div className="grid gap-5 lg:grid-cols-3">
              <section>
                <div className="flex flex-wrap items-baseline gap-2">
                  <h3 className="text-[12.5px] font-semibold text-fg">股本结构</h3>
                  <span className="font-mono text-[10.5px] text-faint">
                    {latestCapital?.as_of_date ?? "未入库"}
                  </span>
                </div>
                {latestCapital ? (
                  <dl className="mt-2.5 grid grid-cols-2 gap-x-4 gap-y-2.5">
                    {[
                      ["总股本", formatShare(latestCapital.total_shares)],
                      ["已流通股份", formatShare(latestCapital.circulating_shares)],
                      ["流通股份合计", formatShare(latestCapital.circulating_total)],
                      ["无限售流通股", formatShare(latestCapital.unrestricted_circulating)],
                      ["流通 A 股", formatShare(latestCapital.a_shares)],
                      ["未流通/待流通", formatShare(latestCapital.restricted_shares)],
                    ].map(([label, value]) => (
                      <div key={label}>
                        <dt className="text-[10.5px] text-faint">{label}</dt>
                        <dd className="mt-0.5 font-mono text-[12px] text-fg">{value}</dd>
                      </div>
                    ))}
                  </dl>
                ) : (
                  <p className="mt-2.5 text-[12px] text-muted">
                    还没有股本结构投影；采集 F10「股本结构」后自动生成。
                  </p>
                )}
              </section>

              <section className="border-t border-line-soft pt-3 lg:border-t-0 lg:border-l lg:pt-0 lg:pl-5">
                <div className="flex flex-wrap items-baseline gap-2">
                  <h3 className="text-[12.5px] font-semibold text-fg">股东户数</h3>
                  <span className="font-mono text-[10.5px] text-faint">
                    {latestShareholder?.report_date ?? "未入库"}
                  </span>
                </div>
                {latestShareholder ? (
                  <dl className="mt-2.5 grid grid-cols-2 gap-x-4 gap-y-2.5">
                    {[
                      [
                        "股东户数",
                        latestShareholder.shareholder_count === null
                          ? "—"
                          : `${latestShareholder.shareholder_count.toLocaleString("zh-CN")} 户`,
                      ],
                      ["较上期", formatRatio(latestShareholder.shareholders_change_pct, "%")],
                      ["户均持股", formatBig(latestShareholder.avg_shares)],
                      ["户均持股变动", formatRatio(latestShareholder.avg_shares_change_pct, "%")],
                      [
                        "户均持股市值",
                        latestShareholder.avg_market_value_wan === null
                          ? "—"
                          : `${formatBig(latestShareholder.avg_market_value_wan * 10_000)}元`,
                      ],
                      [
                        "股东人数变动",
                        latestShareholder.shareholders_change === null
                          ? "—"
                          : `${latestShareholder.shareholders_change.toLocaleString("zh-CN")} 户`,
                      ],
                    ].map(([label, value]) => (
                      <div key={label}>
                        <dt className="text-[10.5px] text-faint">{label}</dt>
                        <dd className="mt-0.5 font-mono text-[12px] text-fg">{value}</dd>
                      </div>
                    ))}
                  </dl>
                ) : (
                  <p className="mt-2.5 text-[12px] text-muted">
                    还没有股东户数投影；采集 F10「股东研究（股东人数）」后自动生成。
                  </p>
                )}
              </section>

              <section className="border-t border-line-soft pt-3 lg:border-t-0 lg:border-l lg:pt-0 lg:pl-5">
                <div className="flex flex-wrap items-baseline gap-2">
                  <h3 className="text-[12.5px] font-semibold text-fg">分红方案</h3>
                  <span className="font-mono text-[10.5px] text-faint">
                    {latestDividend?.report_date ?? "未入库"}
                  </span>
                </div>
                {latestDividend ? (
                  <>
                    <p className="mt-2 text-[12.5px] font-medium text-fg">
                      {latestDividend.plan_text ?? "—"}
                    </p>
                    <dl className="mt-2.5 grid grid-cols-2 gap-x-4 gap-y-2.5">
                      {[
                        ["方案进度", latestDividend.progress ?? "—"],
                        ["股权登记日", latestDividend.record_date ?? "—"],
                        ["除权派息日", latestDividend.ex_dividend_date ?? "—"],
                        ["每股收益", formatRatio(latestDividend.eps)],
                        ["加权 ROE", formatRatio(latestDividend.roe_weighted, "%")],
                        ["股利支付率", formatRatio(latestDividend.payout_ratio, "%")],
                        ["派发对象", latestDividend.distribution_target ?? "—"],
                      ].map(([label, value]) => (
                        <div key={label}>
                          <dt className="text-[10.5px] text-faint">{label}</dt>
                          <dd className="mt-0.5 break-all font-mono text-[12px] text-fg">
                            {value}
                          </dd>
                        </div>
                      ))}
                    </dl>
                  </>
                ) : (
                  <p className="mt-2.5 text-[12px] text-muted">
                    还没有分红方案投影；采集 F10「分红融资（分红）」后自动生成。
                  </p>
                )}
              </section>
            </div>
            <p className="mt-3 text-[11px] text-faint">
              仅展示文档确认字段的规范化投影，缺失值保持为空；历史明细可通过上方导出获取。
            </p>
          </Panel>

          <Panel
            title="股本变动与回购"
            hint={`股本变动 ${formatCount(capitalChangeRows.length)} · 股票回购 ${formatCount(buybackRows.length)} · 仅展示最近 20 条，历史可导出 CSV`}
            actions={
              <>
                {[
                  ["stock-capital-changes", "导出股本变动"],
                  ["stock-buybacks", "导出回购"],
                ].map(([dataset, label]) => (
                  <a
                    key={dataset}
                    href={reversed ? undefined : `/api/export/${dataset}?${exportQuery()}`}
                    download
                    aria-disabled={reversed}
                    className={reversed ? "pointer-events-none opacity-50" : undefined}
                  >
                    <Button size="sm" variant="ghost" disabled={reversed}>
                      {label}
                    </Button>
                  </a>
                ))}
              </>
            }
          >
            <ErrorLine
              error={
                capitalChanges.isError
                  ? capitalChanges.error
                  : buybacks.isError
                    ? buybacks.error
                    : null
              }
            />
            <div className="grid gap-5 lg:grid-cols-2">
              <section className="min-w-0">
                <h3 className="text-[12.5px] font-semibold text-fg">股本变动</h3>
                {capitalChangeRows.length > 0 ? (
                  <div className="mt-2 overflow-x-auto">
                    <table className="w-full min-w-[520px] border-collapse text-[12px]">
                      <thead>
                        <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                          <th className="py-1 pr-3 font-normal">变动日期</th>
                          <th className="py-1 pr-3 text-right font-normal">变动前</th>
                          <th className="py-1 pr-3 text-right font-normal">变动后</th>
                          <th className="py-1 pr-3 text-right font-normal">变动数量</th>
                          <th className="py-1 pr-3 text-right font-normal">变动比例</th>
                          <th className="py-1 text-right font-normal">原因码</th>
                        </tr>
                      </thead>
                      <tbody>
                        {capitalChangeRows.slice(0, 20).map((row) => (
                          <tr
                            key={`${row.change_date}-${row.reason_code}-${row.source}`}
                            className="border-b border-line-soft/50 last:border-0"
                          >
                            <td className="py-1.5 pr-3 font-mono text-fg">{row.change_date}</td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatShare(row.total_shares_before)}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatShare(row.total_shares_after)}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatShare(row.change_shares)}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatRatio(row.change_pct, "%")}
                            </td>
                            <td className="py-1.5 text-right font-mono text-fg">
                              {fieldText(row.reason_code)}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <p className="mt-2.5 text-[12px] text-muted">
                    还没有股本变动投影；采集 F10「股本结构（股本变动）」后自动生成。
                  </p>
                )}
              </section>
              <section className="min-w-0 border-t border-line-soft pt-3 lg:border-t-0 lg:border-l lg:pt-0 lg:pl-5">
                <h3 className="text-[12.5px] font-semibold text-fg">股票回购</h3>
                {buybackRows.length > 0 ? (
                  <div className="mt-2 overflow-x-auto">
                    <table className="w-full min-w-[560px] border-collapse text-[12px]">
                      <thead>
                        <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                          <th className="py-1 pr-3 font-normal">最新公告</th>
                          <th className="py-1 pr-3 font-normal">进度</th>
                          <th className="py-1 pr-3 text-right font-normal">已回购数量</th>
                          <th className="py-1 pr-3 text-right font-normal">占总股本</th>
                          <th className="py-1 pr-3 text-right font-normal">均价</th>
                          <th className="py-1 font-normal">用途</th>
                        </tr>
                      </thead>
                      <tbody>
                        {buybackRows.slice(0, 20).map((row) => (
                          <tr
                            key={`${row.latest_announcement_date}-${row.first_announcement_date}-${row.source}`}
                            className="border-b border-line-soft/50 last:border-0"
                          >
                            <td className="py-1.5 pr-3 font-mono text-fg">
                              {row.latest_announcement_date}
                            </td>
                            <td className="py-1.5 pr-3 text-fg">{fieldText(row.progress)}</td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatShare(row.repurchased_shares)}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatRatio(row.repurchased_share_pct, "%")}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {row.avg_price === null ? "—" : `${formatRatio(row.avg_price)} 元`}
                            </td>
                            <td className="max-w-[180px] truncate py-1.5 text-fg">
                              {fieldText(row.purpose)}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <p className="mt-2.5 text-[12px] text-muted">
                    还没有股票回购投影；采集 F10「股本结构（股票回购）」后自动生成。
                  </p>
                )}
              </section>
            </div>
            <p className="mt-3 text-[11px] text-faint">
              回购金额、均价与日期均按接口文档字段投影；未提供字段保持为空，不推断。
            </p>
          </Panel>

          <Panel
            title="限售解禁"
            hint={`限售流通 ${formatCount(restrictedListingRows.length)} · 解禁明细 ${formatCount(restrictedDetailRows.length)} · 仅展示最近 20 条，历史可导出 CSV`}
            actions={
              <>
                {[
                  ["stock-restricted-listings", "导出限售流通"],
                  ["stock-restricted-details", "导出解禁明细"],
                ].map(([dataset, label]) => (
                  <a
                    key={dataset}
                    href={reversed ? undefined : `/api/export/${dataset}?${exportQuery()}`}
                    download
                    aria-disabled={reversed}
                    className={reversed ? "pointer-events-none opacity-50" : undefined}
                  >
                    <Button size="sm" variant="ghost" disabled={reversed}>
                      {label}
                    </Button>
                  </a>
                ))}
              </>
            }
          >
            <ErrorLine
              error={
                restrictedListings.isError
                  ? restrictedListings.error
                  : restrictedDetails.isError
                    ? restrictedDetails.error
                    : null
              }
            />
            <div className="grid gap-5 lg:grid-cols-2">
              <section className="min-w-0">
                <h3 className="text-[12.5px] font-semibold text-fg">限售流通</h3>
                {restrictedListingRows.length > 0 ? (
                  <div className="mt-2 overflow-x-auto">
                    <table className="w-full min-w-[520px] border-collapse text-[12px]">
                      <thead>
                        <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                          <th className="py-1 pr-3 font-normal">解禁日</th>
                          <th className="py-1 pr-3 text-right font-normal">解禁数量</th>
                          <th className="py-1 pr-3 text-right font-normal">解禁市值</th>
                          <th className="py-1 pr-3 font-normal">状态</th>
                          <th className="py-1 font-normal">股份来源</th>
                        </tr>
                      </thead>
                      <tbody>
                        {restrictedListingRows.slice(0, 20).map((row) => (
                          <tr
                            key={`${row.unlock_date}-${row.share_source}-${row.source}`}
                            className="border-b border-line-soft/50 last:border-0"
                          >
                            <td className="py-1.5 pr-3 font-mono text-fg">{row.unlock_date}</td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatListingShares(row)}
                            </td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {row.unlock_market_value_wan === null
                                ? "—"
                                : `${formatRatio(row.unlock_market_value_wan)} 万元`}
                            </td>
                            <td className="py-1.5 pr-3 text-fg">{fieldText(row.status)}</td>
                            <td className="max-w-[180px] truncate py-1.5 text-fg">
                              {fieldText(row.share_source)}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <p className="mt-2.5 text-[12px] text-muted">
                    还没有限售流通投影；采集 F10「股本结构（限售流通）」后自动生成。
                  </p>
                )}
              </section>
              <section className="min-w-0 border-t border-line-soft pt-3 lg:border-t-0 lg:border-l lg:pt-0 lg:pl-5">
                <h3 className="text-[12.5px] font-semibold text-fg">解禁明细</h3>
                {restrictedDetailRows.length > 0 ? (
                  <div className="mt-2 overflow-x-auto">
                    <table className="w-full min-w-[480px] border-collapse text-[12px]">
                      <thead>
                        <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                          <th className="py-1 pr-3 font-normal">解禁日</th>
                          <th className="py-1 pr-3 font-normal">股东名称</th>
                          <th className="py-1 pr-3 text-right font-normal">解禁数量</th>
                          <th className="py-1 pr-3 font-normal">公告日</th>
                          <th className="py-1 font-normal">解禁原因</th>
                        </tr>
                      </thead>
                      <tbody>
                        {restrictedDetailRows.slice(0, 20).map((row) => (
                          <tr
                            key={`${row.unlock_date}-${row.shareholder_name}-${row.source}`}
                            className="border-b border-line-soft/50 last:border-0"
                          >
                            <td className="py-1.5 pr-3 font-mono text-fg">{row.unlock_date}</td>
                            <td className="py-1.5 pr-3 text-fg">{row.shareholder_name}</td>
                            <td className="py-1.5 pr-3 text-right font-mono text-fg">
                              {formatRatio(row.unlock_quantity)}
                            </td>
                            <td className="py-1.5 pr-3 font-mono text-fg">
                              {fieldText(row.announcement_date)}
                            </td>
                            <td className="max-w-[180px] truncate py-1.5 text-fg">
                              {fieldText(row.reason)}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <p className="mt-2.5 text-[12px] text-muted">
                    还没有解禁明细投影；采集 F10「股本结构（限售解禁明细）」后自动生成。
                  </p>
                )}
              </section>
            </div>
            <p className="mt-3 text-[11px] text-faint">
              限售解禁明细数量按接口原始数值展示，不推断单位；未提供字段保持为空。
            </p>
          </Panel>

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
