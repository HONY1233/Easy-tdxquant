// 板块资金流面板：固定提示单位口径，原始值不换算；extra 原样展示。
import { useState } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { TabBar } from "@/components/tabs";
import {
  useSectorFlows,
  type SectorFlowRow,
  type SectorFlowScope,
} from "@/api/sectors";
import {
  formatRawNumber,
  formatSectorAmount,
  formatSectorRatio,
  sectorNetTone,
  sectorRatioUnitConfirmed,
} from "@/lib/sector-format";

const SCOPE_TABS: { id: SectorFlowScope; label: string }[] = [
  { id: "sector", label: "板块汇总" },
  { id: "member", label: "成员明细" },
];

function extraText(value: unknown): string {
  if (value === null || value === undefined || value === "") return "—";
  if (typeof value === "number") return formatRawNumber(value);
  if (typeof value === "string" || typeof value === "boolean") return String(value);
  try {
    return JSON.stringify(value);
  } catch {
    return "—";
  }
}

function ExtraValue({ extra }: { extra: SectorFlowRow["extra"] }) {
  if (!extra || typeof extra !== "object" || Array.isArray(extra)) {
    return <span className="text-faint">—</span>;
  }
  const entries = Object.entries(extra);
  if (entries.length === 0) return <span className="text-faint">—</span>;
  return (
    <div className="flex flex-wrap gap-x-2.5 gap-y-0.5 font-mono text-[10.5px] text-muted">
      {entries.map(([key, value]) => (
        <span key={key} className="whitespace-nowrap">
          <span className="text-faint">{key}</span> {extraText(value)}
        </span>
      ))}
    </div>
  );
}

function navToTelegraphHint(scope: SectorFlowScope): string {
  return scope === "member"
    ? "本地尚无成员资金流数据；需先运行 sector.member_flow 采集任务。"
    : "本地尚无板块资金流数据；需先运行 sector.flow 采集任务。";
}

export function SectorFlowPanel({
  sectorId,
  days = 7,
}: {
  sectorId: string;
  days?: number;
}) {
  const [scope, setScope] = useState<SectorFlowScope>("sector");
  const query = useSectorFlows(sectorId, scope, days);
  const data = query.data;
  const items = data?.items ?? [];
  const idPrefix = `sector-flow-${sectorId.replace(/[^a-zA-Z0-9_-]/g, "-")}`;
  const hasBreakdown = items.some(
    (row) =>
      row.super_large_net !== null ||
      row.large_net !== null ||
      row.medium_net !== null ||
      row.small_net !== null,
  );

  return (
    <Panel
      id="sector-flow"
      title="板块资金流"
      hint={
        data
          ? `${scope === "sector" ? "板块汇总" : "成员明细"} · 来源 ${data.flow_source ?? "—"}${data.from && data.to ? ` · ${data.from} ~ ${data.to}` : ""}`
          : scope === "sector"
            ? "本地资金流（只读）"
            : "成员资金流（只读）"
      }
      bodyClassName="space-y-3"
    >
      <div className="flex flex-wrap items-center gap-2">
        <TabBar
          tabs={SCOPE_TABS}
          value={scope}
          onChange={(next) => setScope(next)}
          label="资金流口径"
          idPrefix={idPrefix}
        />
        <Badge tone={sectorRatioUnitConfirmed(items[0]?.ratio_unit) ? "ok" : "warn"}>
          金额/占比单位未确认时按原始值展示
        </Badge>
      </div>

      <p className="rounded-[3px] border border-line bg-bg/40 px-3 py-2 text-[11.5px] leading-relaxed text-muted">
        {data?.unit_note ?? "金额单位未确认，按原始值展示，不换算为元"}
      </p>

      <ErrorLine error={query.isError ? query.error : null} />

      {data?.degraded && (
        <div className="rounded-[3px] border border-warn/35 bg-warn/10 px-3 py-2 text-[11.5px] text-warn">
          数据源降级：沿用本地已有结果，上游刷新失败或未完成。
        </div>
      )}
      {data && data.warnings.length > 0 && (
        <ul className="space-y-0.5 text-[11.5px] text-warn">
          {data.warnings.map((warning) => (
            <li key={warning}>{warning}</li>
          ))}
        </ul>
      )}

      {query.isLoading && (
        <div className="space-y-2">
          <Skeleton className="h-7 w-full" />
          <Skeleton className="h-7 w-full" />
          <Skeleton className="h-7 w-full" />
        </div>
      )}

      {!query.isLoading && items.length === 0 && !query.isError && (
        <EmptyState title={navToTelegraphHint(scope)} hint="单位未确认时仅展示原始值，不做汇总换算。" />
      )}

      {items.length > 0 && (
        <div className="overflow-x-auto">
          <table className="w-full min-w-[760px] border-collapse text-[12px]">
            <thead>
              <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                <th className="py-1.5 pr-3 font-normal">交易日</th>
                <th className="py-1.5 pr-3 font-normal">来源</th>
                {scope === "member" && (
                  <th className="py-1.5 pr-3 font-normal">股票</th>
                )}
                <th className="py-1.5 pr-3 font-normal">主力净额</th>
                <th className="py-1.5 pr-3 font-normal">主力净占比</th>
                {hasBreakdown && (
                  <th className="py-1.5 pr-3 font-normal">分档净额（原始）</th>
                )}
                <th className="py-1.5 pr-3 font-normal">extra 原始分档字段</th>
                <th className="py-1.5 font-normal">采集时间</th>
              </tr>
            </thead>
            <tbody>
              {items.map((row, index) => {
                const ratioText = formatSectorRatio(row.main_net_ratio, row.ratio_unit);
                const ratioConfirmed = sectorRatioUnitConfirmed(row.ratio_unit);
                return (
                  <tr
                    key={`${row.trade_date}-${row.source}-${row.stock_code}-${index}`}
                    className="border-b border-line-soft/60 align-top last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono whitespace-nowrap text-fg">
                      {row.trade_date}
                    </td>
                    <td className="py-1.5 pr-3">
                      <Badge>{row.source}</Badge>
                    </td>
                    {scope === "member" && (
                      <td className="py-1.5 pr-3 font-mono text-fg">
                        {row.stock_code || "—"}
                      </td>
                    )}
                    <td
                      className={`py-1.5 pr-3 font-mono whitespace-nowrap ${sectorNetTone(row.main_net)}`}
                      title={
                        row.amount_unit === "unknown"
                          ? "金额单位未确认，按原始值展示"
                          : `单位：${row.amount_unit}`
                      }
                    >
                      {formatSectorAmount(row.main_net, row.amount_unit)}
                    </td>
                    <td
                      className="py-1.5 pr-3 font-mono whitespace-nowrap"
                      title={
                        ratioConfirmed
                          ? "单位：百分点（%）"
                          : "占比单位未确认，按原始值展示"
                      }
                    >
                      <span className={ratioConfirmed ? "text-fg" : "text-muted"}>
                        {ratioText}
                      </span>
                      {!ratioConfirmed && row.main_net_ratio !== null && (
                        <span className="ml-1.5 text-[10px] text-faint">单位未确认</span>
                      )}
                    </td>
                    {hasBreakdown && (
                      <td className="py-1.5 pr-3">
                        <div className="flex flex-col gap-0.5 font-mono text-[10.5px]">
                          {[
                            ["超大", row.super_large_net],
                            ["大", row.large_net],
                            ["中", row.medium_net],
                            ["小", row.small_net],
                          ].map(([label, value]) => (
                            <span key={label as string} className={sectorNetTone(value as number | null)}>
                              <span className="text-faint">{label as string} </span>
                              {formatSectorAmount(value as number | null, row.amount_unit)}
                            </span>
                          ))}
                        </div>
                      </td>
                    )}
                    <td className="py-1.5 pr-3">
                      <div className="mb-0.5 text-[10px] text-faint">
                        原始分档字段（语义/单位未确认）
                      </div>
                      <ExtraValue extra={row.extra} />
                    </td>
                    <td className="py-1.5 font-mono whitespace-nowrap text-[11px] text-faint">
                      {row.fetched_at || "—"}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}
