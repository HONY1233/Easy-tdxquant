import { useMemo, useState } from "react";
import { Panel, ErrorLine } from "@/components/panel";
import { Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { useDatasets } from "@/api/monitor";
import { formatDateTime, formatCount } from "@/lib/format";
import { cn } from "@/components/ui/utils";
import type { DatasetHealth, Freshness, Task } from "@/lib/types";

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

function DatasetRow({
  row,
  task,
  running,
  onRunTask,
  onShowCoverage,
  onOpenData,
}: {
  row: DatasetHealth;
  task?: Task;
  running: boolean;
  onRunTask?: (task: Task) => void;
  onShowCoverage?: (row: DatasetHealth) => void;
  onOpenData?: () => void;
}) {
  const [open, setOpen] = useState(row.health === "dead");
  const style = FRESHNESS[row.health];
  const hasError = Boolean(row.last_error);
  const coverable = row.dataset.startsWith("kline") || row.dataset.startsWith("news");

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
          <p className="mt-0.5 text-[10.5px] text-faint">
            {REASON[row.reason] ?? row.reason}
          </p>
        </td>
        <td className="px-2.5 py-2">
          <p className="font-mono text-[12px] text-fg">{row.dataset}</p>
          <p className="font-mono text-[11px] text-faint">{row.scope_key}</p>
          {task && (
            <p className="mt-0.5 text-[10.5px] text-faint">
              任务 #{task.id} {task.name}
            </p>
          )}
        </td>
        <td className="px-2.5 py-2 font-mono text-[11.5px] text-muted">
          {row.watermark ?? "—"}
        </td>
        <td className="px-2.5 py-2 font-mono text-[11px] text-muted">
          <span title={formatDateTime(row.last_success_at)}>
            {row.last_success_at ? formatDateTime(row.last_success_at) : "—"}
          </span>
          <span className="mt-0.5 block text-[10.5px] text-faint">
            尝试 {row.last_attempt_at ? formatDateTime(row.last_attempt_at) : "—"}
          </span>
        </td>
        <td className={cn("px-2.5 py-2 font-mono text-[11.5px]", style.text)}>
          {formatLag(row.lag_hours)}
          <span className="mt-0.5 block text-[10.5px] text-faint">
            {row.expectation
              ? `期望 ${row.expectation.max_lag_hours}h / 停更 ${row.expectation.stale_lag_hours}h`
              : "无预期"}
          </span>
        </td>
        <td
          className={cn(
            "px-2.5 py-2 font-mono text-[11.5px]",
            row.consecutive_failures > 0 ? "text-up" : "text-faint",
          )}
        >
          {row.consecutive_failures > 0 ? row.consecutive_failures : "—"}
          <span className="mt-0.5 block text-[10.5px] text-faint">
            {formatCount(row.rows)} 行
          </span>
        </td>
        <td className="px-2.5 py-2">
          <div className="flex flex-wrap items-center gap-1" onClick={(event) => event.stopPropagation()}>
            {task && onRunTask && (
              <Button
                variant="outline"
                size="sm"
                disabled={running || !task.enabled}
                title={!task.enabled ? "任务已停用" : running ? "正在运行" : "立即运行对应任务"}
                onClick={() => onRunTask(task)}
              >
                {running ? "运行中" : "运行任务"}
              </Button>
            )}
            {coverable && onShowCoverage && (
              <Button variant="ghost" size="sm" onClick={() => onShowCoverage(row)}>
                查看覆盖
              </Button>
            )}
            {onOpenData && (
              <Button variant="ghost" size="sm" onClick={onOpenData}>
                数据页
              </Button>
            )}
          </div>
          {hasError && (
            <button
              type="button"
              className="mt-1 text-[10.5px] text-up hover:underline"
              onClick={(event) => {
                event.stopPropagation();
                setOpen((value) => !value);
              }}
            >
              {open ? "收起错误" : "展开错误"}
            </button>
          )}
        </td>
      </tr>
      {hasError && open && (
        <tr className="border-b border-line-soft/60 bg-raised/30">
          <td />
          <td colSpan={7} className="px-2.5 py-2">
            <p className="font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-up/90">
              {row.last_error}
            </p>
          </td>
        </tr>
      )}
    </>
  );
}

export function DatasetHealthPanel({
  tasks = [],
  onRunTask,
  onShowCoverage,
  onOpenData,
}: {
  tasks?: Task[];
  onRunTask?: (task: Task) => void;
  onShowCoverage?: (row: DatasetHealth) => void;
  onOpenData?: () => void;
}) {
  const datasets = useDatasets(true);
  const [search, setSearch] = useState("");
  const [healthFilter, setHealthFilter] = useState<Freshness | "all">("all");
  const summary = datasets.data?.summary;
  const taskForDataset = (dataset: string) =>
    tasks.find((task) => task.dataset === dataset) ??
    tasks.find((task) => task.dataset.startsWith(dataset.split(".")[0] ?? dataset));
  const rows = useMemo(() => {
    const keyword = search.trim().toLowerCase();
    return (datasets.data?.datasets ?? []).filter((row) => {
      if (healthFilter !== "all" && row.health !== healthFilter) return false;
      if (keyword && !`${row.dataset} ${row.scope_key}`.toLowerCase().includes(keyword)) {
        return false;
      }
      return true;
    });
  }, [datasets.data, search, healthFilter]);

  return (
    <>
      <ErrorLine error={datasets.isError ? datasets.error : null} />
      <Panel
        title="数据状态"
        hint={
          datasets.data
            ? `测量于 ${formatDateTime(datasets.data.measured_at)}`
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
        {summary && summary.total > 0 && (
          <div className="flex flex-wrap items-center gap-2 border-b border-line-soft/60 px-3 py-2">
            <Input
              aria-label="搜索数据集"
              value={search}
              onChange={(event) => setSearch(event.target.value)}
              placeholder="搜索数据集或范围"
              className="h-7 w-52 text-[12px]"
            />
            <Select
              aria-label="按健康状态筛选数据集"
              value={healthFilter}
              onChange={(event) => setHealthFilter(event.target.value as Freshness | "all")}
              className="h-7 text-[12px]"
            >
              <option value="all">全部健康状态</option>
              <option value="fresh">正常</option>
              <option value="stale">滞后</option>
              <option value="dead">中断</option>
              <option value="unknown">未运行</option>
            </Select>
            <span className="text-[11px] text-faint">显示 {rows.length} 项</span>
          </div>
        )}
        {datasets.isLoading && (
          <div className="space-y-2 p-3">
            <Skeleton className="h-5 w-full" />
            <Skeleton className="h-5 w-full" />
          </div>
        )}
        {summary?.total === 0 ? (
          <p className="px-3 py-4 text-[12px] text-faint">
            还没有任何数据集记录。跑一个任务后这里会出现每个数据集的水位与新鲜度。
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[1040px] border-collapse text-[12.5px]">
              <thead>
                <tr className="border-b border-line text-[11px] text-faint">
                  {[
                    "状态 / 原因",
                    "数据集 / 范围",
                    "水位",
                    "最后成功 / 尝试",
                    "延迟 / 期望",
                    "连续失败 / 行数",
                    "操作",
                  ].map((label) => (
                    <th
                      key={label}
                      className="px-2.5 py-1.5 text-left font-medium whitespace-nowrap"
                    >
                      {label}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => {
                  const task = taskForDataset(row.dataset);
                  return (
                    <DatasetRow
                      key={`${row.dataset}/${row.scope_key}`}
                      row={row}
                      task={task}
                      running={Boolean(task?.running)}
                      onRunTask={onRunTask}
                      onShowCoverage={onShowCoverage}
                      onOpenData={onOpenData}
                    />
                  );
                })}
                {summary && summary.total > 0 && rows.length === 0 && (
                  <tr>
                    <td colSpan={7} className="px-3.5 py-6 text-center text-[12px] text-muted">
                      没有符合筛选条件的数据集。
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </>
  );
}
