// 自选与选股：研究分组存本机 localStorage；选股只过滤本地已落库投影。
import { useEffect, useMemo, useState } from "react";
import { useQueries } from "@tanstack/react-query";
import { useSearchParams } from "react-router";
import { Plus, Search, Trash2 } from "lucide-react";
import { EmptyState, ErrorLine, PageHeader, Panel } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { notify } from "@/components/toast";
import { get } from "@/lib/api-client";
import { useStockSearch, type StockOverview } from "@/api/stocks";
import {
  addResearchGroup,
  addResearchItem,
  loadResearchGroups,
  removeResearchGroup,
  removeResearchItem,
  saveResearchGroups,
  type ResearchWatchGroup,
  type ResearchWatchItem,
} from "@/api/research-watchlist";

type StatusFilter = "all" | "complete" | "partial" | "empty";
type SortKey = "default" | "pe" | "status";

const STATUS_FILTERS: { value: StatusFilter; label: string }[] = [
  { value: "all", label: "全部状态" },
  { value: "complete", label: "本地完整" },
  { value: "partial", label: "部分缺失" },
  { value: "empty", label: "无画像" },
];

const SORT_OPTIONS: { value: SortKey; label: string }[] = [
  { value: "default", label: "分组顺序" },
  { value: "pe", label: "PE 从低到高" },
  { value: "status", label: "完整度优先" },
];

function statusMeta(overview: StockOverview | undefined, failed: boolean): {
  label: string;
  tone: "ok" | "warn" | "default";
  rank: number;
} {
  if (failed) return { label: "无画像", tone: "default", rank: 3 };
  if (!overview?.data_status) return { label: "读取中", tone: "default", rank: 4 };
  if (overview.data_status.status === "complete") return { label: "完整", tone: "ok", rank: 0 };
  if (overview.data_status.status === "partial") return { label: "部分", tone: "warn", rank: 1 };
  return { label: "缺", tone: "default", rank: 2 };
}

function numberText(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  return value.toFixed(2);
}

interface ScreenerRow {
  item: ResearchWatchItem;
  overview: StockOverview | undefined;
  failed: boolean;
  loading: boolean;
}

function localHints(row: ScreenerRow): string[] {
  if (row.loading) return [];
  if (row.failed || !row.overview) return ["等待本地投影"];
  const hints: string[] = [];
  const profile = row.overview.profile;
  if (profile?.fetched_at) {
    const parsed = new Date(profile.fetched_at).getTime();
    if (!Number.isNaN(parsed) && (Date.now() - parsed) / 86_400_000 > 7) {
      hints.push("F10 较旧");
    }
  }
  if (!row.overview.financials?.latest_period) hints.push("缺财务");
  const valuation = row.overview.valuation.latest;
  if (!valuation) {
    hints.push("缺估值");
  } else {
    if (valuation.pe_percentile !== null && valuation.pe_percentile !== undefined) {
      if (valuation.pe_percentile <= 20) hints.push("PE 低分位");
      else if (valuation.pe_percentile >= 80) hints.push("PE 高分位");
    }
  }
  return hints;
}

function filterRows(rows: ScreenerRow[], keyword: string, status: StatusFilter, sort: SortKey): ScreenerRow[] {
  const needle = keyword.trim().toLowerCase();
  const filtered = rows.filter((row) => {
    const profile = row.overview?.profile;
    const haystack = [
      row.item.code,
      row.item.name ?? "",
      row.overview?.name ?? "",
      profile?.industry_name ?? "",
      ...(profile?.themes ?? []).map((theme) => theme.topic_name),
    ]
      .join(" ")
      .toLowerCase();
    if (needle && !haystack.includes(needle)) return false;
    if (status === "all") return true;
    const current = row.overview?.data_status?.status ?? (row.failed ? "empty" : "empty");
    return current === status;
  });
  if (sort === "pe") {
    return [...filtered].sort((a, b) => {
      const left = a.overview?.valuation.latest?.pe_ttm;
      const right = b.overview?.valuation.latest?.pe_ttm;
      if (left === null || left === undefined) return 1;
      if (right === null || right === undefined) return -1;
      return left - right;
    });
  }
  if (sort === "status") {
    return [...filtered].sort(
      (a, b) => statusMeta(a.overview, a.failed).rank - statusMeta(b.overview, b.failed).rank,
    );
  }
  return filtered;
}

export function WatchlistView() {
  const [groups, setGroups] = useState<ResearchWatchGroup[]>(() => loadResearchGroups());
  const [params, setParams] = useSearchParams();
  const [groupName, setGroupName] = useState("");
  const [deleteCandidate, setDeleteCandidate] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [keyword, setKeyword] = useState("");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [sort, setSort] = useState<SortKey>("default");

  useEffect(() => {
    saveResearchGroups(groups);
  }, [groups]);

  const activeId = groups.find((group) => group.id === params.get("group"))?.id ?? groups[0]?.id ?? "";
  const activeGroup = groups.find((group) => group.id === activeId) ?? groups[0];

  const selectGroup = (id: string) => {
    const next = new URLSearchParams(params);
    next.set("group", id);
    setParams(next, { replace: true });
    setDeleteCandidate(null);
  };

  const search = useStockSearch(query);
  const hits = useMemo(
    () => (query.trim().length >= 2 ? (search.data?.items ?? []).slice(0, 8) : []),
    [query, search.data],
  );

  const activeItems = activeGroup?.items ?? [];
  const overviewQueries = useQueries({
    queries: activeItems.map((item) => ({
      queryKey: ["stock-overview", item.code],
      queryFn: () => get<StockOverview>(`/api/stocks/${encodeURIComponent(item.code)}/overview`),
      staleTime: 60_000,
    })),
  });

  const rows: ScreenerRow[] = activeItems.map((item, index) => {
    const result = overviewQueries[index];
    return {
      item,
      overview: result?.data,
      failed: Boolean(result?.isError),
      loading: Boolean(result?.isLoading),
    };
  });
  const visibleRows = filterRows(rows, keyword, statusFilter, sort);

  const createGroup = () => {
    const next = addResearchGroup(groups, groupName);
    if (next === groups) {
      notify(groupName.trim() ? "分组已存在或名称为空" : "请输入分组名称", "err");
      return;
    }
    setGroups(next);
    setGroupName("");
    selectGroup(next[next.length - 1].id);
  };

  const deleteGroup = (id: string) => {
    if (deleteCandidate !== id) {
      setDeleteCandidate(id);
      return;
    }
    setGroups(removeResearchGroup(groups, id));
    setDeleteCandidate(null);
  };

  const addHit = (hit: { code: string; name?: string | null }) => {
    if (!activeGroup) return;
    setGroups(addResearchItem(groups, activeGroup.id, { code: hit.code, name: hit.name ?? null }));
    setQuery("");
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="02D / 研究"
        title="自选与选股"
        note="研究分组保存在此浏览器本地，不写 SQLite、不触发外部请求；选股条件只过滤本地已落库投影。行情大屏的实时自选池仍独立维护。"
      />

      <Panel
        title="自选分组"
        hint={`${groups.length} 个分组 · 本地草稿`}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Input
              aria-label="新分组名称"
              value={groupName}
              placeholder="新分组名称"
              className="h-7 w-36 text-[12px]"
              onChange={(event) => setGroupName(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") createGroup();
              }}
            />
            <Button size="sm" variant="outline" onClick={createGroup}>
              <Plus size={13} />
              新建分组
            </Button>
          </div>
        }
      >
        <div className="flex flex-wrap gap-2">
          {groups.map((group) => {
            const active = group.id === activeId;
            return (
              <div
                key={group.id}
                className={
                  "flex items-center gap-2 rounded-[3px] border px-3 py-2 " +
                  (active ? "border-primary bg-primary/10" : "border-line bg-bg/30")
                }
              >
                <button
                  type="button"
                  aria-pressed={active}
                  onClick={() => selectGroup(group.id)}
                  className="text-left"
                >
                  <span className="block text-[12.5px] font-medium text-fg">{group.name}</span>
                  <span className="font-mono text-[10.5px] text-faint">{group.items.length} 只</span>
                </button>
                <button
                  type="button"
                  aria-label={`删除分组 ${group.name}`}
                  onClick={() => deleteGroup(group.id)}
                  className={
                    "rounded-[2px] px-1.5 py-1 text-[10.5px] transition-colors " +
                    (deleteCandidate === group.id
                      ? "bg-up/15 text-up"
                      : "text-faint hover:bg-raised hover:text-up")
                  }
                >
                  {deleteCandidate === group.id ? "确认删除" : <Trash2 size={12} />}
                </button>
              </div>
            );
          })}
        </div>
      </Panel>

      <Panel
        title={`添加代码到「${activeGroup?.name ?? "未命名分组"}」`}
        hint="通过本地搜索索引选择个股"
      >
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-[240px] flex-1 max-w-md">
            <Input
              aria-label="搜索要添加的个股"
              value={query}
              placeholder="输入代码或名称，例如 600519 / 贵州茅台"
              className="w-full"
              onChange={(event) => setQuery(event.target.value)}
            />
            {hits.length > 0 && (
              <div className="absolute z-20 mt-1 max-h-64 w-full overflow-auto rounded-[3px] border border-line bg-panel shadow-lg">
                {hits.map((hit) => (
                  <button
                    key={hit.code}
                    type="button"
                    onClick={() => addHit(hit)}
                    className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[12.5px] hover:bg-raised"
                  >
                    <span className="font-mono text-[11px] text-muted">{hit.code}</span>
                    <span className="min-w-0 flex-1 truncate text-fg">{hit.name ?? "名称未知"}</span>
                  </button>
                ))}
              </div>
            )}
          </div>
          <ErrorLine error={search.isError ? search.error : null} />
        </div>
        <p className="mt-2 text-[11px] text-faint">
          搜索只查本地股票索引；没有结果时不会自动调用外部选股接口。
        </p>
      </Panel>

      <Panel
        title="条件筛选"
        hint="仅过滤当前分组 · 本地已落库字段"
        actions={
          <Select
            aria-label="数据状态筛选"
            value={statusFilter}
            onChange={(event) => setStatusFilter(event.target.value as StatusFilter)}
            className="h-7 w-28 text-[11.5px]"
          >
            {STATUS_FILTERS.map((item) => (
              <option key={item.value} value={item.value}>
                {item.label}
              </option>
            ))}
          </Select>
        }
      >
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-[220px] flex-1 max-w-sm">
            <Search size={13} className="pointer-events-none absolute top-2 left-2 text-faint" />
            <Input
              aria-label="筛选代码、名称、行业或题材"
              value={keyword}
              placeholder="筛选代码 / 名称 / 行业 / 题材"
              className="w-full pl-7"
              onChange={(event) => setKeyword(event.target.value)}
            />
          </div>
          <Select
            aria-label="排序方式"
            value={sort}
            onChange={(event) => setSort(event.target.value as SortKey)}
            className="h-7 w-32 text-[11.5px]"
          >
            {SORT_OPTIONS.map((item) => (
              <option key={item.value} value={item.value}>
                {item.label}
              </option>
            ))}
          </Select>
          <span className="ml-auto font-mono text-[10.5px] text-faint">
            {visibleRows.length} / {rows.length} 只
          </span>
        </div>

        <div className="mt-3 overflow-x-auto">
          {rows.length === 0 ? (
            <EmptyState
              title="这个分组还没有代码"
              hint="在上方搜索并选择个股；分组只保存在本机浏览器。"
            />
          ) : visibleRows.length === 0 ? (
            <EmptyState title="没有符合条件的代码" hint="放宽关键词或数据状态筛选后再看。" />
          ) : (
            <table className="w-full min-w-[860px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line text-left text-[10.5px] tracking-[0.04em] text-faint">
                  <th className="py-2 pr-3 font-normal">代码 / 名称</th>
                  <th className="py-2 pr-3 font-normal">行业</th>
                  <th className="py-2 pr-3 text-right font-normal">PE(TTM)</th>
                  <th className="py-2 pr-3 text-right font-normal">PB(MRQ)</th>
                  <th className="py-2 pr-3 font-normal">数据状态</th>
                  <th className="py-2 pr-3 font-normal">提示</th>
                  <th className="py-2 text-right font-normal">操作</th>
                </tr>
              </thead>
              <tbody>
                {visibleRows.map((row) => {
                  const profile = row.overview?.profile;
                  const valuation = row.overview?.valuation.latest;
                  const meta = statusMeta(row.overview, row.failed);
                  return (
                    <tr key={row.item.code} className="border-b border-line-soft/60 last:border-0">
                      <td className="py-2 pr-3">
                        <a
                          href={`#/stock?code=${encodeURIComponent(row.item.code)}`}
                          className="text-fg hover:text-primary hover:underline"
                        >
                          {row.overview?.name ?? row.item.name ?? "名称未知"}
                        </a>
                        <span className="ml-2 font-mono text-[10.5px] text-faint">
                          {row.item.code}
                        </span>
                      </td>
                      <td className="py-2 pr-3 text-muted">{profile?.industry_name ?? "—"}</td>
                      <td className="py-2 pr-3 text-right font-mono tabular-nums text-muted">
                        {numberText(valuation?.pe_ttm)}
                      </td>
                      <td className="py-2 pr-3 text-right font-mono tabular-nums text-muted">
                        {numberText(valuation?.pb_mrq)}
                      </td>
                      <td className="py-2 pr-3">
                        <Badge tone={meta.tone}>{meta.label}</Badge>
                      </td>
                      <td className="py-2 pr-3">
                        <div className="flex flex-wrap gap-1">
                          {localHints(row).map((hint) => (
                            <Badge key={hint} tone={hint.includes("较旧") || hint.includes("缺") ? "warn" : "default"}>
                              {hint}
                            </Badge>
                          ))}
                        </div>
                      </td>
                      <td className="py-2 text-right">
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() =>
                            setGroups(removeResearchItem(groups, activeGroup.id, row.item.code))
                          }
                        >
                          移除
                        </Button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </div>
      </Panel>
    </div>
  );
}
