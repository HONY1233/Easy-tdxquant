// 选中板块详情：基本信息、观察/别名管理、7 日图、资金流、成员、新闻与导出。
import { useEffect, useMemo, useState } from "react";
import { Star, Trash2 } from "lucide-react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { SectorSevenDayChart } from "@/components/sector-seven-day-chart";
import { SectorFlowPanel } from "@/components/sector-flow-panel";
import { SectorMemberTable } from "@/components/sector-member-table";
import { SectorNewsPanel } from "@/components/sector-news-panel";
import { ProvenanceTag } from "@/components/provenance-tag";
import { notify } from "@/components/toast";
import {
  sectorExportUrl,
  useAddSectorAlias,
  useAddSectorWatch,
  useRemoveSectorAlias,
  useRemoveSectorWatch,
  useSectorDetail,
  useSectorFlows,
} from "@/api/sectors";
import { errorText } from "@/lib/errors";
import {
  formatSectorAmount,
  sectorCategoryLabel,
  sectorNetTone,
} from "@/lib/sector-format";

function aliasValidation(raw: string): string | null {
  const trimmed = raw.trim();
  if (trimmed.length === 0) return "别名不能为空";
  if (Array.from(trimmed).length > 64) return "别名最多 64 个字符";
  if (/[\u0000-\u001f\u007f]/.test(trimmed)) return "别名不能包含控制字符";
  return null;
}

export function SectorDetailPanel({
  sectorId,
  days = 7,
}: {
  sectorId: string;
  days?: number;
}) {
  const detail = useSectorDetail(sectorId, days);
  const sectorFlows = useSectorFlows(sectorId, "sector", days);
  const addWatch = useAddSectorWatch();
  const removeWatch = useRemoveSectorWatch();
  const addAlias = useAddSectorAlias();
  const removeAlias = useRemoveSectorAlias();

  const [noteInput, setNoteInput] = useState("");
  const [noteError, setNoteError] = useState<string | null>(null);
  const [aliasInput, setAliasInput] = useState("");
  const [aliasNote, setAliasNote] = useState("");
  const [aliasError, setAliasError] = useState<string | null>(null);
  const [exportFrom, setExportFrom] = useState("");
  const [exportTo, setExportTo] = useState("");

  const data = detail.data;
  const sevenDay = data?.seven_day ?? [];

  useEffect(() => {
    setNoteInput(data?.watch?.note ?? "");
    setNoteError(null);
    setAliasInput("");
    setAliasNote("");
    setAliasError(null);
  }, [sectorId, data?.watch?.note]);

  const sevenDayDates = useMemo(
    () => sevenDay.map((point) => point.trade_date).sort((a, b) => a.localeCompare(b)),
    [sevenDay],
  );
  useEffect(() => {
    setExportFrom(sevenDayDates[0] ?? "");
    setExportTo(sevenDayDates[sevenDayDates.length - 1] ?? "");
  }, [sectorId, sevenDayDates]);

  const chartPoints = useMemo(
    () =>
      sevenDay.map((point) => ({
        trade_date: point.trade_date,
        value: data?.chart_metric === "change_pct" ? point.change_pct : point.index_value,
        source: point.source,
        index_value: point.index_value,
        change_pct: point.change_pct,
        change_pct_unit: point.change_pct_unit,
        turnover_amount: point.turnover_amount,
        amount_unit: point.amount_unit,
      })),
    [sevenDay, data?.chart_metric],
  );
  const flowPoints = useMemo(
    () =>
      (sectorFlows.data?.items ?? [])
        .filter((row) => row.stock_code === "")
        .map((row) => ({
          trade_date: row.trade_date,
          source: row.source,
          main_net: row.main_net,
          amount_unit: row.amount_unit,
        })),
    [sectorFlows.data],
  );

  if (detail.isLoading) {
    return (
      <Panel title="板块详情" hint={sectorId}>
        <div className="space-y-2">
          <Skeleton className="h-8 w-full" />
          <Skeleton className="h-24 w-full" />
          <Skeleton className="h-24 w-full" />
        </div>
      </Panel>
    );
  }
  if (detail.isError) {
    return (
      <Panel title="板块详情" hint={sectorId}>
        <ErrorLine error={detail.error} />
      </Panel>
    );
  }
  if (!data) {
    return (
      <Panel title="板块详情" hint={sectorId}>
        <EmptyState title="未找到该板块" hint="目录中不存在该 sector_id，请从上方列表重新选择。" />
      </Panel>
    );
  }

  const sector = data.sector;
  const watched = data.watch?.watched ?? sector.watched;
  const latest = data.latest;
  const flowLatest = data.flow_latest;

  const toggleWatch = () => {
    if (watched) {
      removeWatch.mutate(sectorId, {
        onSuccess: () => notify("已移出观察列表", "ok"),
        onError: (error) => notify(errorText(error), "err"),
      });
    } else {
      addWatch.mutate(
        { sector_id: sectorId, note: noteInput.trim() || undefined },
        {
          onSuccess: () => notify("已加入观察列表", "ok"),
          onError: (error) => notify(errorText(error), "err"),
        },
      );
    }
  };

  const saveNote = () => {
    const trimmed = noteInput.trim();
    if (Array.from(trimmed).length > 200) {
      setNoteError("备注最多 200 个字符");
      return;
    }
    setNoteError(null);
    addWatch.mutate(
      { sector_id: sectorId, note: trimmed || undefined },
      {
        onSuccess: () => notify("已保存观察备注", "ok"),
        onError: (error) => setNoteError(errorText(error)),
      },
    );
  };

  const submitAlias = () => {
    const problem = aliasValidation(aliasInput);
    if (problem) {
      setAliasError(problem);
      return;
    }
    setAliasError(null);
    addAlias.mutate(
      {
        sectorId,
        alias: aliasInput.trim(),
        note: aliasNote.trim() || undefined,
      },
      {
        onSuccess: () => {
          setAliasInput("");
          setAliasNote("");
          notify("已添加别名", "ok");
        },
        onError: (error) => setAliasError(errorText(error)),
      },
    );
  };

  const removeAliasByValue = (alias: string) => {
    setAliasError(null);
    removeAlias.mutate(
      { sectorId, alias },
      {
        onSuccess: () => notify(`已删除别名「${alias}」`, "ok"),
        onError: (error) => setAliasError(errorText(error)),
      },
    );
  };

  const exports: { label: string; href: string }[] = [
    { label: "导出目录 CSV", href: sectorExportUrl("sector-catalog", { sector_id: sectorId }) },
    { label: "导出成员 CSV", href: sectorExportUrl("sector-members", { sector_id: sectorId }) },
    {
      label: "导出快照 CSV",
      href: sectorExportUrl("sector-snapshots", {
        sector_id: sectorId,
        source: data.series_source ?? undefined,
        from: exportFrom,
        to: exportTo,
      }),
    },
    {
      label: "导出资金流 CSV",
      href: sectorExportUrl("sector-flows", {
        sector_id: sectorId,
        scope: "sector",
        source: data.flow_source ?? undefined,
        from: exportFrom,
        to: exportTo,
      }),
    },
    { label: "导出别名 CSV", href: sectorExportUrl("sector-aliases", { sector_id: sectorId }) },
    {
      label: "导出观察列表 CSV",
      href: sectorExportUrl("sector-watchlist", { sector_id: sectorId }),
    },
  ];

  return (
    <div className="space-y-4" data-testid="sector-detail">
      <Panel
        id="sector-detail-panel"
        title={`${sector.sector_name} · 板块详情`}
        hint={sector.sector_id}
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <a href="#/market?tab=sectors" className="text-[11px] text-primary hover:underline">
              去市场雷达：板块热度
            </a>
            <span className="text-faint">·</span>
            <a href="#/market?tab=indices" className="text-[11px] text-primary hover:underline">
              指数板块
            </a>
            <Button
              size="sm"
              variant={watched ? "outline" : "primary"}
              disabled={addWatch.isPending || removeWatch.isPending}
              onClick={toggleWatch}
            >
              <Star size={13} fill={watched ? "currentColor" : "none"} />
              {watched ? "取消观察" : "加入观察"}
            </Button>
          </div>
        }
        bodyClassName="space-y-4"
      >
        <div className="flex flex-wrap items-center gap-2">
          <Badge tone="run">{sectorCategoryLabel(sector.category)}</Badge>
          <Badge>{sector.namespace}</Badge>
          <Badge>代码 {sector.sector_code}</Badge>
          {sector.member_count !== null && <Badge>{sector.member_count} 只成员</Badge>}
          {sector.watched && <Badge tone="ok">已观察</Badge>}
          {data.meta.stale && <Badge tone="warn">数据可能过期</Badge>}
          {data.meta.mixed_source && <Badge tone="warn">mixed_source 多源</Badge>}
          {data.series_source && <Badge>序列来源 {data.series_source}</Badge>}
          {data.flow_source && <Badge>资金来源 {data.flow_source}</Badge>}
        </div>

        <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 xl:grid-cols-5">
          <div className="rounded-[4px] border border-line bg-bg/40 px-3 py-2.5">
            <p className="text-[10.5px] text-faint">最新交易日</p>
            <p className="mt-1 font-mono text-[13px] text-fg">{latest?.trade_date ?? sector.latest_trade_date ?? "—"}</p>
          </div>
          <div className="rounded-[4px] border border-line bg-bg/40 px-3 py-2.5">
            <p className="text-[10.5px] text-faint">最新点位（原始）</p>
            <p className="mt-1 font-mono text-[13px] text-fg tabular-nums">
              {latest?.index_value === null || latest?.index_value === undefined
                ? "—"
                : latest.index_value.toFixed(2)}
            </p>
          </div>
          <div className="rounded-[4px] border border-line bg-bg/40 px-3 py-2.5">
            <p className="text-[10.5px] text-faint">最新涨跌幅</p>
            <p className="mt-1 font-mono text-[13px] text-fg tabular-nums">
              {latest?.change_pct === null || latest?.change_pct === undefined
                ? "—"
                : `${latest.change_pct.toFixed(2)}（原始）`}
            </p>
            {latest && <p className="text-[10px] text-faint">涨跌幅单位未确认</p>}
          </div>
          <div className="rounded-[4px] border border-line bg-bg/40 px-3 py-2.5">
            <p className="text-[10.5px] text-faint">涨 / 跌家数</p>
            <p className="mt-1 font-mono text-[13px] text-fg tabular-nums">
              {latest?.up_count ?? "—"} / {latest?.down_count ?? "—"}
            </p>
          </div>
          <div className="rounded-[4px] border border-line bg-bg/40 px-3 py-2.5">
            <p className="text-[10.5px] text-faint">最新主力净额（原始）</p>
            <p
              className={`mt-1 font-mono text-[13px] tabular-nums ${sectorNetTone(flowLatest?.main_net)}`}
            >
              {formatSectorAmount(flowLatest?.main_net, flowLatest?.amount_unit)}
            </p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[11.5px] text-muted">
          <span>入库时间：{sector.fetched_at ?? "—"}</span>
          <ProvenanceTag
            source={data.series_source ?? data.flow_source ?? "local"}
            fetchedAt={sector.fetched_at}
            stale={data.meta.stale}
          />
          {data.flow_source && data.series_source && data.flow_source !== data.series_source && (
            <ProvenanceTag
              source={data.flow_source}
              fetchedAt={sector.fetched_at}
              stale={data.meta.stale}
            />
          )}
          <span>别名：{sector.aliases.length > 0 ? sector.aliases.join("、") : "无"}</span>
          <span>提示：备注与别名可在下方编辑</span>
        </div>

        {data.meta.warnings.length > 0 && (
          <ul className="space-y-0.5 rounded-[3px] border border-line bg-bg/40 px-3 py-2 text-[11.5px] text-warn">
            {data.meta.warnings.map((warning) => (
              <li key={warning}>{warning}</li>
            ))}
          </ul>
        )}

        <div className="grid gap-3 lg:grid-cols-2">
          <div className="rounded-[4px] border border-line bg-bg/30 p-3">
            <h3 className="text-[12px] font-semibold text-fg">观察备注</h3>
            <p className="mt-0.5 text-[11px] text-faint">
              保存备注会加入（或更新）观察列表；不会访问上游。
            </p>
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <Input
                value={noteInput}
                onChange={(event) => setNoteInput(event.target.value)}
                placeholder="例如：主线观察"
                aria-label="观察备注"
                maxLength={200}
                className="min-w-[180px] flex-1"
              />
              <Button
                size="sm"
                variant="outline"
                disabled={addWatch.isPending}
                onClick={saveNote}
              >
                保存备注
              </Button>
            </div>
            <ErrorLine error={noteError} />
          </div>

          <div className="rounded-[4px] border border-line bg-bg/30 p-3">
            <h3 className="text-[12px] font-semibold text-fg">别名管理</h3>
            <p className="mt-0.5 text-[11px] text-faint">
              别名用于搜索与新闻匹配；删除时通过请求体发送，不把别名放进 URL。
            </p>
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <Input
                value={aliasInput}
                onChange={(event) => setAliasInput(event.target.value)}
                placeholder="新增别名，例如 券商"
                aria-label="新别名"
                className="w-[140px]"
              />
              <Input
                value={aliasNote}
                onChange={(event) => setAliasNote(event.target.value)}
                placeholder="备注（可选）"
                aria-label="别名备注"
                className="w-[130px]"
              />
              <Button
                size="sm"
                variant="outline"
                disabled={addAlias.isPending}
                onClick={submitAlias}
              >
                添加别名
              </Button>
            </div>
            <ErrorLine error={aliasError ?? (addAlias.isError ? addAlias.error : null)} />
            {data.aliases.length === 0 ? (
              <p className="mt-2 text-[11.5px] text-faint">暂无别名。</p>
            ) : (
              <ul className="mt-2 flex flex-wrap gap-1.5">
                {data.aliases.map((alias) => (
                  <li
                    key={alias.alias_key}
                    className="inline-flex items-center gap-1 rounded-full border border-line bg-panel px-2 py-0.5 text-[11.5px] text-fg"
                  >
                    <span>{alias.alias}</span>
                    {alias.note && <span className="text-[10px] text-faint">（{alias.note}）</span>}
                    <button
                      type="button"
                      aria-label={`删除别名 ${alias.alias}`}
                      disabled={removeAlias.isPending}
                      onClick={() => removeAliasByValue(alias.alias)}
                      className="ml-0.5 inline-grid h-4 w-4 place-items-center rounded-full text-faint transition-colors hover:bg-raised hover:text-up disabled:opacity-45"
                    >
                      <Trash2 size={11} strokeWidth={1.7} />
                    </button>
                  </li>
                ))}
              </ul>
            )}
            {removeAlias.isError && <ErrorLine error={removeAlias.error} />}
          </div>
        </div>
      </Panel>

      <Panel
        id="sector-seven-day-panel"
        title="七日走势"
        hint={
          data.series_source
            ? `单一序列来源 ${data.series_source} · 不补 0、不插值 · 缺失日期断点`
            : "本地尚无 7 日序列"
        }
        actions={
          data.chart_metric === null ? (
            <Badge tone="warn">序列不足两条，图为原始点</Badge>
          ) : (
            <Badge>chart_metric: {data.chart_metric}</Badge>
          )
        }
      >
        <SectorSevenDayChart
          points={chartPoints}
          flowPoints={flowPoints}
          metric="composite"
          title={`${sector.sector_name} 七日走势`}
          unitNote={
            data.meta.warnings.find((warning) => warning.includes("单位未确认")) ??
            "单位未确认时按原始值展示"
          }
        />
      </Panel>

      <SectorFlowPanel sectorId={sectorId} days={days} />

      <SectorMemberTable sectorId={sectorId} />

      <SectorNewsPanel sectorId={sectorId} sectorName={sector.sector_name} />

      <Panel
        id="sector-exports"
        title="导出"
        hint="CSV 直读本地库；带当前板块与日期范围"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <label className="flex items-center gap-1 text-[11px] text-faint">
              从
              <Input
                type="date"
                aria-label="导出开始日期"
                value={exportFrom}
                onChange={(event) => setExportFrom(event.target.value)}
                className="h-7 w-[126px] text-[11.5px]"
              />
            </label>
            <label className="flex items-center gap-1 text-[11px] text-faint">
              到
              <Input
                type="date"
                aria-label="导出结束日期"
                value={exportTo}
                onChange={(event) => setExportTo(event.target.value)}
                className="h-7 w-[126px] text-[11.5px]"
              />
            </label>
          </div>
        }
      >
        <div className="flex flex-wrap gap-2">
          {exports.map((entry) => (
            <a key={entry.label} href={entry.href} download>
              <Button size="sm" variant="ghost">
                {entry.label}
              </Button>
            </a>
          ))}
        </div>
      </Panel>
    </div>
  );
}
