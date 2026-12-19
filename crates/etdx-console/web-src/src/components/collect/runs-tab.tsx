import { useEffect, useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { ProgressBar, StatusDot } from "@/components/status";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/input";
import { PipelineRail } from "@/components/pipeline-rail";
import { RunDetailDrawer, runPhase } from "@/components/run-detail";
import { notify } from "@/components/toast";
import { statusLabel, useRunList, useRuns, useTaskActions } from "@/api/collect";
import { canResume, triggerLabel } from "@/lib/collect";
import { errorText } from "@/lib/errors";
import { formatBytes, formatClock, formatCount, formatDateTime, formatDuration } from "@/lib/format";
import { humanizeError } from "@/lib/humanize";
import type { RunStatus, Task } from "@/lib/types";

const STATUS_OPTIONS: { value: RunStatus | ""; label: string }[] = [
  { value: "", label: "全部状态" },
  { value: "running", label: "运行中" },
  { value: "success", label: "正常" },
  { value: "failed", label: "失败" },
  { value: "paused", label: "已暂停" },
  { value: "cancelled", label: "已取消" },
];

const TRIGGER_OPTIONS = [
  { value: "", label: "全部触发方式" },
  { value: "console", label: "手动" },
  { value: "schedule", label: "调度" },
  { value: "resume", label: "续跑" },
];

type TimeRange = "all" | "today" | "7d" | "30d" | "custom";

function localDateInput(offsetDays = 0): string {
  const date = new Date();
  date.setDate(date.getDate() + offsetDays);
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${date.getFullYear()}-${month}-${day}`;
}

/** Local date input → UTC ISO boundary, so comparisons match stored UTC timestamps. */
function localDayBoundary(date: string, end: boolean): string {
  const time = end ? "23:59:59.999" : "00:00:00.000";
  return new Date(`${date}T${time}`).toISOString();
}

function statusTone(status: RunStatus): "default" | "ok" | "err" | "run" {
  if (status === "failed") return "err";
  if (status === "running" || status === "paused") return "run";
  if (status === "success") return "ok";
  return "default";
}

export function RunsTab({
  tasks,
  taskFilter,
  onTaskFilterChange,
  detailRunId,
  onOpenRun,
  onCloseRun,
  onEditTask,
  onOpenHealth,
  onOpenData,
}: {
  tasks: Task[];
  taskFilter: number | "";
  onTaskFilterChange: (taskId: number | "") => void;
  detailRunId: number | null;
  onOpenRun: (runId: number) => void;
  onCloseRun: () => void;
  onEditTask: (task: Task) => void;
  onOpenHealth: () => void;
  onOpenData: () => void;
}) {
  const actions = useTaskActions();
  const [status, setStatus] = useState<RunStatus | "">("");
  const [trigger, setTrigger] = useState("");
  const [timeRange, setTimeRange] = useState<TimeRange>("all");
  const [fromDate, setFromDate] = useState(() => localDateInput(-7));
  const [toDate, setToDate] = useState(() => localDateInput(0));
  const [limit, setLimit] = useState(50);
  const [offset, setOffset] = useState(0);
  const recent = useRuns(true);

  let rangeFrom: string | undefined;
  let rangeTo: string | undefined;
  if (timeRange === "today") {
    rangeFrom = localDayBoundary(localDateInput(0), false);
    rangeTo = localDayBoundary(localDateInput(0), true);
  } else if (timeRange === "7d") {
    rangeFrom = localDayBoundary(localDateInput(-6), false);
    rangeTo = localDayBoundary(localDateInput(0), true);
  } else if (timeRange === "30d") {
    rangeFrom = localDayBoundary(localDateInput(-29), false);
    rangeTo = localDayBoundary(localDateInput(0), true);
  } else if (timeRange === "custom") {
    if (fromDate) rangeFrom = localDayBoundary(fromDate, false);
    if (toDate) rangeTo = localDayBoundary(toDate, true);
  }

  useEffect(() => {
    setOffset(0);
  }, [taskFilter, status, trigger, timeRange, rangeFrom, rangeTo, limit]);

  const runs = useRunList(true, {
    task_id: taskFilter === "" ? undefined : taskFilter,
    status,
    trigger: trigger || undefined,
    from: rangeFrom,
    to: rangeTo,
    limit,
    offset,
  });
  const list = runs.data?.runs ?? [];
  const total = runs.data?.total ?? list.length;
  const taskName = (id: number) => tasks.find((task) => task.id === id)?.name ?? `任务 ${id}`;

  const pause = (id: number) => {
    actions.pauseRun.mutate(id, {
      onSuccess: () => notify(`已请求暂停运行 #${id}，当前批次结束后生效`, "ok"),
      onError: (error) => notify(errorText(error), "err"),
    });
  };
  const cancel = (id: number) => {
    actions.cancelRun.mutate(id, {
      onSuccess: () => notify(`已请求取消运行 #${id}`, "ok"),
      onError: (error) => notify(errorText(error), "err"),
    });
  };
  const resume = (id: number) => {
    actions.resumeRun.mutate(id, {
      onSuccess: (result) => {
        notify(`已续跑：新运行 #${result.run_id}`, "ok");
        onOpenRun(result.run_id);
      },
      onError: (error) => notify(errorText(error), "err"),
    });
  };

  return (
    <div className="space-y-4">
      <PipelineRail runs={recent.data ?? []} tasks={tasks} />

      <Panel
        title="运行记录"
        hint={runs.data ? `${formatCount(total)} 条 · 有运行中任务时 2 秒刷新` : undefined}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Select
              aria-label="按任务筛选运行"
              value={taskFilter}
              onChange={(event) =>
                onTaskFilterChange(event.target.value ? Number(event.target.value) : "")
              }
              className="h-7 text-[12px]"
            >
              <option value="">全部任务</option>
              {tasks.map((task) => (
                <option key={task.id} value={task.id}>
                  #{task.id} {task.name}
                </option>
              ))}
            </Select>
            <Select
              aria-label="按状态筛选运行"
              value={status}
              onChange={(event) => setStatus(event.target.value as RunStatus | "")}
              className="h-7 text-[12px]"
            >
              {STATUS_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </Select>
            <Select
              aria-label="按触发方式筛选运行"
              value={trigger}
              onChange={(event) => setTrigger(event.target.value)}
              className="h-7 text-[12px]"
            >
              {TRIGGER_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </Select>
            <Select
              aria-label="按时间范围筛选运行"
              value={timeRange}
              onChange={(event) => setTimeRange(event.target.value as TimeRange)}
              className="h-7 text-[12px]"
            >
              <option value="all">全部时间</option>
              <option value="today">今天</option>
              <option value="7d">近 7 天</option>
              <option value="30d">近 30 天</option>
              <option value="custom">自定义时间</option>
            </Select>
            {timeRange === "custom" && (
              <>
                <input
                  type="date"
                  aria-label="运行开始日期"
                  value={fromDate}
                  onChange={(event) => setFromDate(event.target.value)}
                  className="h-7 rounded-[3px] border border-input bg-raised px-2 text-[12px] text-fg"
                />
                <span className="text-[11px] text-faint">至</span>
                <input
                  type="date"
                  aria-label="运行结束日期"
                  value={toDate}
                  onChange={(event) => setToDate(event.target.value)}
                  className="h-7 rounded-[3px] border border-input bg-raised px-2 text-[12px] text-fg"
                />
              </>
            )}
            <Select
              aria-label="每页运行条数"
              value={limit}
              onChange={(event) => setLimit(Number(event.target.value))}
              className="h-7 text-[12px]"
            >
              <option value={50}>50 条</option>
              <option value={100}>100 条</option>
              <option value={200}>200 条</option>
            </Select>
          </div>
        }
        bodyClassName="p-0"
      >
        <ErrorLine error={runs.isError ? runs.error : null} />
        <div className="overflow-x-auto">
          <table className="w-full min-w-[860px] border-collapse text-[12.5px]">
            <thead>
              <tr className="border-b border-line text-[11px] text-faint">
                {["运行 / 任务", "状态", "触发", "进度 / 行数", "耗时", "开始时间", "操作"].map(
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
              {runs.isLoading &&
                Array.from({ length: 3 }).map((_, index) => (
                  <tr key={index} className="border-b border-line-soft/60">
                    <td colSpan={7} className="px-2.5 py-2">
                      <Skeleton className="h-5 w-full" />
                    </td>
                  </tr>
                ))}
              {!runs.isLoading && list.length === 0 && (
                <tr>
                  <td colSpan={7} className="px-3.5 py-8 text-center text-[12.5px] text-muted">
                    没有符合条件的运行记录。
                  </td>
                </tr>
              )}
              {list.map((run) => {
                const statusValue = run.status as RunStatus;
                const totalShards = run.total_shards ?? 0;
                const task = tasks.find((item) => item.id === run.task_id);
                const live = statusValue === "running";
                return (
                  <tr key={run.id} className="border-b border-line-soft/60 align-top">
                    <td className="px-2.5 py-2">
                      <button
                        type="button"
                        className="text-left hover:underline"
                        onClick={() => onOpenRun(run.id)}
                      >
                        <span className="flex items-center gap-2">
                          <StatusDot phase={runPhase(run)} />
                          <span className="font-mono text-[11px] text-faint">#{run.id}</span>
                          <span className="text-fg">{taskName(run.task_id)}</span>
                        </span>
                        <span className="mt-0.5 block font-mono text-[11px] text-faint">
                          任务 {run.task_id}
                          {task ? ` · ${task.dataset}` : ""}
                        </span>
                      </button>
                    </td>
                    <td className="px-2.5 py-2">
                      <Badge tone={statusTone(statusValue)}>{statusLabel(statusValue)}</Badge>
                      {run.error && (
                        <p
                          className="mt-1 max-w-[220px] truncate text-[11px] text-up"
                          title={run.error}
                        >
                          {humanizeError(run.error).summary}
                        </p>
                      )}
                    </td>
                    <td className="px-2.5 py-2 font-mono text-[11.5px] text-muted">
                      {triggerLabel(run.trigger)}
                    </td>
                    <td className="px-2.5 py-2">
                      <p className="font-mono text-[11.5px] text-fg">
                        {formatCount(run.rows)} 行 · {formatBytes(run.bytes)}
                      </p>
                      <p className="font-mono text-[11px] text-faint">
                        {totalShards > 0 ? `${formatCount(run.pages)} / ${formatCount(totalShards)} 分片` : `${formatCount(run.pages)} 页`}
                      </p>
                      {(live || statusValue === "paused") && (
                        <div className="mt-1 w-36">
                          <ProgressBar value={run.pages} max={totalShards > 0 ? totalShards : null} />
                        </div>
                      )}
                    </td>
                    <td className="px-2.5 py-2 font-mono text-[11.5px] text-muted">
                      {live
                        ? formatDuration(Date.now() - new Date(run.started_at).getTime())
                        : formatDuration(run.duration_ms)}
                    </td>
                    <td className="px-2.5 py-2 font-mono text-[11px] text-muted">
                      <span title={formatDateTime(run.started_at)}>
                        {formatClock(run.started_at)}
                      </span>
                      {run.finished_at && (
                        <span className="mt-0.5 block text-[10.5px] text-faint">
                          结束 {formatClock(run.finished_at)}
                        </span>
                      )}
                    </td>
                    <td className="px-2.5 py-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Button variant="ghost" size="sm" onClick={() => onOpenRun(run.id)}>
                          详情
                        </Button>
                        {statusValue === "running" && (
                          <>
                            <Button
                              variant="outline"
                              size="sm"
                              disabled={actions.pauseRun.isPending}
                              onClick={() => pause(run.id)}
                            >
                              {actions.pauseRun.isPending ? "请求中…" : "暂停"}
                            </Button>
                            <Button
                              variant="ghost"
                              size="sm"
                              className="text-up"
                              disabled={actions.cancelRun.isPending}
                              onClick={() => cancel(run.id)}
                            >
                              {actions.cancelRun.isPending ? "请求中…" : "取消"}
                            </Button>
                          </>
                        )}
                        {canResume(statusValue) && (
                          <Button
                            size="sm"
                            disabled={actions.resumeRun.isPending || !task?.enabled}
                            title={task && !task.enabled ? "任务已停用，启用后才能续跑" : "跳过已完成分片续跑"}
                            onClick={() => resume(run.id)}
                          >
                            续跑
                          </Button>
                        )}
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        {total > limit && (
          <div className="flex items-center justify-between gap-2 border-t border-line-soft px-3 py-2 text-[11.5px] text-muted">
            <span>
              第 {offset + 1}–{Math.min(offset + list.length, total)} 条，共 {total} 条
            </span>
            <div className="flex items-center gap-1.5">
              <Button
                variant="ghost"
                size="sm"
                disabled={offset === 0}
                onClick={() => setOffset(Math.max(0, offset - limit))}
              >
                上一页
              </Button>
              <Button
                variant="ghost"
                size="sm"
                disabled={offset + limit >= total}
                onClick={() => setOffset(offset + limit)}
              >
                下一页
              </Button>
            </div>
          </div>
        )}
      </Panel>

      {detailRunId !== null && (
        <RunDetailDrawer
          runId={detailRunId}
          tasks={tasks}
          onClose={onCloseRun}
          onOpenRun={onOpenRun}
          onEditTask={onEditTask}
          onOpenHealth={onOpenHealth}
          onOpenData={onOpenData}
        />
      )}
    </div>
  );
}
