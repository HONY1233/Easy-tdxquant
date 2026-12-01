import { useState } from "react";
import { Panel, ErrorLine } from "@/components/panel";
import { useDatasets } from "@/api/monitor";
import { formatClock, formatCount } from "@/lib/format";
import { cn } from "@/components/ui/utils";
import type { DatasetHealth, Freshness } from "@/lib/types";

// 数据状态：回答"数据还在更新吗"。
//
// 关键取舍：`status=success` 只说上次跑成功了，不说数据新鲜到哪天。一个日线任务
// 三天没跑，status 仍然是 success。所以这一屏判的是 lag + 连续失败次数，而不是 status。
// unknown 单独成一档——"从没试过"既不是健康也不是中断，折进 fresh 就是撒谎。

const FRESHNESS: Record<Freshness, { dot: string; label: string; text: string }> = {
  fresh: { dot: "bg-down", label: "正常", text: "text-muted" },
  stale: { dot: "bg-primary", label: "滞后", text: "text-primary" },
  dead: { dot: "bg-up", label: "中断", text: "text-up" },
  unknown: { dot: "bg-faint", label: "未运行", text: "text-faint" },
};

const REASON: Record<string, string> = {
  within_window: "窗口内",
  lag_exceeded: "超过窗口",
  consecutive_failures: "连续失败",
  never_attempted: "从未尝试",
  never_succeeded: "从未成功",
  no_expectation: "无预期配置",
};

/** 延迟用小时表述；超过两天换成天，避免"57.3h"这种要心算的数字。 */
function formatLag(hours: number | null): string {
  if (hours === null) return "—";
  if (hours < 1) return "<1h";
  if (hours < 48) return `${Math.round(hours)}h`;
  return `${(hours / 24).toFixed(1)}d`;
}

function DatasetRow({ row }: { row: DatasetHealth }) {
  const [open, setOpen] = useState(row.health === "dead");
  const style = FRESHNESS[row.health];
  const hasError = Boolean(row.last_error);

  return (
    <>
      <tr
        className={cn(
          "border-b border-line-soft/60 align-top",
          hasError && "cursor-pointer hover:bg-raised/40",
        )}
        onClick={() => hasError && setOpen((value) => !value)}
      >
        <td className="px-2.5 py-2">
          <span className="inline-flex items-center gap-2">
            <span className={cn("inline-block h-2.5 w-2.5 shrink-0 rounded-full", style.dot)} />
            <span className={cn("text-[11.5px]", style.text)}>{style.label}</span>
          </span>
        </td>
        <td className="px-2.5 py-2">
          <p className="font-mono text-[12px] text-fg">{row.dataset}</p>
          <p className="font-mono text-[11px] text-faint">{row.scope_key}</p>
        </td>
        <td className="px-2.5 py-2 font-mono text-[11.5px] text-muted">
          {row.watermark ?? "—"}
        </td>
        <td className="px-2.5 py-2 font-mono text-[11.5px] text-muted">
          {formatClock(row.last_success_at)}
        </td>
        <td
          className={cn("px-2.5 py-2 font-mono text-[11.5px]", style.text)}
          title={row.reason ? REASON[row.reason] ?? row.reason : undefined}
        >
          {formatLag(row.lag_hours)}
        </td>
        <td
          className={cn(
            "px-2.5 py-2 font-mono text-[11.5px]",
            row.consecutive_failures > 0 ? "text-up" : "text-faint",
          )}
        >
          {row.consecutive_failures > 0 ? row.consecutive_failures : "—"}
        </td>
        <td className="px-2.5 py-2 font-mono text-[11px] text-faint">
          {formatCount(row.rows)}
        </td>
      </tr>
      {hasError && open && (
        <tr className="border-b border-line-soft/60 bg-raised/30">
          <td />
          <td colSpan={6} className="px-2.5 py-2">
            <p className="font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-up/90">
              {row.last_error}
            </p>
          </td>
        </tr>
      )}
    </>
  );
}

export function DatasetHealthPanel() {
  const datasets = useDatasets(true);
  const summary = datasets.data?.summary;

  return (
    <>
      <ErrorLine error={datasets.isError ? datasets.error : null} />
      <Panel
        title="数据状态"
        hint={
          datasets.data
            ? `测量于 ${formatClock(datasets.data.measured_at)}`
            : datasets.isLoading
              ? "读取中"
              : undefined
        }
        bodyClassName="p-0"
      >
        {summary && summary.total > 0 && (
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-b border-line-soft/60 px-3 py-2 text-[11.5px]">
            <span className="text-muted">{summary.total} 个数据集</span>
            <span className="text-down">{summary.fresh} 正常</span>
            {summary.stale > 0 && <span className="text-primary">{summary.stale} 滞后</span>}
            {summary.dead > 0 && <span className="text-up">{summary.dead} 中断</span>}
            {summary.unknown > 0 && (
              <span className="text-faint">{summary.unknown} 未运行</span>
            )}
          </div>
        )}
        {summary?.total === 0 ? (
          <p className="px-3 py-4 text-[12px] text-faint">
            还没有任何数据集记录。跑一个任务后这里会出现每个数据集的水位与新鲜度。
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-[12.5px]">
              <thead>
                <tr className="border-b border-line text-[11px] text-faint">
                  {["状态", "数据集 / 范围", "水位", "最后成功", "延迟", "连续失败", "行数"].map(
                    (label) => (
                      <th
                        key={label}
                        className="px-2.5 py-1.5 text-left font-medium whitespace-nowrap"
                      >
                        {label}
                      </th>
                    ),
                  )}
                </tr>
              </thead>
              <tbody>
                {(datasets.data?.datasets ?? []).map((row) => (
                  <DatasetRow key={`${row.dataset}/${row.scope_key}`} row={row} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </>
  );
}
