import { useEffect, useRef } from "react";
import { ErrorLine } from "@/components/panel";
import { StatusDot, type PipelinePhase } from "@/components/status";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/badge";
import { useRunDetail } from "@/api/monitor";
import { statusLabel, useTaskActions } from "@/api/collect";
import { notify } from "@/components/toast";
import { canResume, triggerLabel } from "@/lib/collect";
import { errorText } from "@/lib/errors";
import { formatBytes, formatCount, formatDateTime, formatDuration } from "@/lib/format";
import { humanizeError } from "@/lib/humanize";
import type { RunStatus, RunSummary, Task } from "@/lib/types";

export function runPhase(run: RunSummary): PipelinePhase {
  if (run.status === "running") return run.rows > 0 ? "persisting" : "fetching";
  if (run.status === "success") return "ok";
  if (run.status === "failed") return "failed";
  if (run.status === "paused") return "paused";
  return "cancelled";
}

function statusTone(status: RunStatus): "default" | "ok" | "err" | "run" | "warn" {
  if (status === "failed") return "err";
  if (status === "running" || status === "paused") return "run";
  if (status === "success") return "ok";
  return "default";
}

function InfoRow({ label, value, title }: { label: string; value: string; title?: string }) {
  return (
    <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
      <span className="shrink-0 text-[11.5px] text-faint">{label}</span>
      <span className="text-right font-mono text-[11.5px] break-all text-fg" title={title ?? value}>
        {value}
      </span>
    </div>
  );
}

export function RunDetailDrawer({
  runId,
  tasks,
  onClose,
  onOpenRun,
  onEditTask,
  onOpenHealth,
  onOpenData,
}: {
  runId: number;
  tasks: Task[];
  onClose: () => void;
  onOpenRun?: (runId: number) => void;
  onEditTask?: (task: Task) => void;
  onOpenHealth?: () => void;
  onOpenData?: () => void;
}) {
  const detail = useRunDetail(runId);
  const actions = useTaskActions();
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const dialogRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        closeRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    dialogRef.current?.focus();
    return () => {
      window.removeEventListener("keydown", onKey);
      if (previous && typeof previous.focus === "function") previous.focus();
    };
  }, []);

  const data = detail.data;
  const run = data?.run;
  const task = run ? tasks.find((item) => item.id === run.task_id) : undefined;
  const busy =
    actions.pauseRun.isPending ||
    actions.cancelRun.isPending ||
    actions.resumeRun.isPending ||
    actions.runNow.isPending;
  const human = run?.error ? humanizeError(run.error) : null;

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
        onOpenRun?.(result.run_id);
      },
      onError: (error) => notify(errorText(error), "err"),
    });
  };

  const rerun = () => {
    if (!task) return;
    actions.runNow.mutate(task.id, {
      onSuccess: (result) => {
        notify(`已触发运行 #${result.run_id}`, "ok");
        onOpenRun?.(result.run_id);
      },
      onError: (error) => notify(errorText(error), "err"),
    });
  };

  return (
    <div
      className="fixed inset-0 z-40 flex justify-end bg-black/50"
      onClick={onClose}
      role="presentation"
    >
      <div
        ref={dialogRef}
        tabIndex={-1}
        className="flex h-full w-[580px] max-w-[96vw] flex-col border-l border-line bg-panel outline-none"
        onClick={(event) => event.stopPropagation()}
        role="dialog"
        aria-modal="true"
        aria-label={`运行 #${runId} 详情`}
      >
        <header className="flex items-center gap-2 border-b border-line-soft px-4 py-2.5">
          <h2 className="text-[13px] font-semibold text-fg">运行 #{runId}</h2>
          {run && (
            <Badge tone={statusTone(run.status as RunStatus)}>
              {statusLabel(run.status as RunStatus)}
            </Badge>
          )}
          <Button variant="ghost" size="sm" className="ml-auto" onClick={onClose}>
            关闭
          </Button>
        </header>

        <div className="min-h-0 flex-1 space-y-4 overflow-auto px-4 py-3">
          {detail.isLoading && (
            <div className="space-y-2">
              <Skeleton className="h-5 w-40" />
              <Skeleton className="h-16 w-full" />
              <Skeleton className="h-16 w-full" />
            </div>
          )}
          <ErrorLine error={detail.isError ? detail.error : null} />
          {run && (
            <>
              <section className="space-y-2">
                <div className="flex flex-wrap items-center gap-2 text-[12.5px]">
                  <StatusDot phase={runPhase(run)} />
                  <span className="text-fg">{task?.name ?? `任务 ${run.task_id}`}</span>
                  <span className="font-mono text-[11px] text-faint">
                    {task ? `${task.dataset} · ${task.method}` : run.mode}
                  </span>
                  <span className="ml-auto font-mono text-[11px] text-faint">
                    {triggerLabel(run.trigger)}
                  </span>
                </div>
                <div className="grid grid-cols-2 gap-x-4 max-lg:grid-cols-1">
                  <div>
                    <InfoRow label="模式" value={run.mode} />
                    <InfoRow label="触发" value={triggerLabel(run.trigger)} />
                    <InfoRow label="开始" value={formatDateTime(run.started_at)} />
                    <InfoRow label="结束" value={formatDateTime(run.finished_at)} />
                  </div>
                  <div>
                    <InfoRow label="耗时" value={formatDuration(run.duration_ms)} />
                    <InfoRow
                      label="行数"
                      value={`${formatCount(run.rows)} 行 · ${formatBytes(run.bytes)}`}
                    />
                    <InfoRow
                      label="分片"
                      value={`${formatCount(run.pages)}${run.total_shards ? ` / ${formatCount(run.total_shards)}` : ""}`}
                    />
                    <InfoRow
                      label="水位"
                      value={`${run.watermark_before ?? "—"} → ${run.watermark_after ?? "—"}`}
                    />
                  </div>
                </div>
              </section>

              <section className="space-y-2">
                <div className="flex flex-wrap items-center gap-2">
                  <h3 className="text-[12px] font-medium text-fg">操作</h3>
                  {run.status === "running" && (
                    <>
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={busy}
                        onClick={() => pause(run.id)}
                      >
                        {actions.pauseRun.isPending ? "请求中…" : "暂停"}
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        className="text-up"
                        disabled={busy}
                        onClick={() => cancel(run.id)}
                      >
                        {actions.cancelRun.isPending ? "请求中…" : "取消"}
                      </Button>
                    </>
                  )}
                  {canResume(run.status as RunStatus) && (
                    <Button
                      size="sm"
                      disabled={busy || !task?.enabled}
                      title={task && !task.enabled ? "任务已停用，启用后才能续跑" : "跳过已提交分片继续"}
                      onClick={() => resume(run.id)}
                    >
                      {actions.resumeRun.isPending ? "续跑中…" : "续跑"}
                    </Button>
                  )}
                  {run.status === "success" && task && (
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={busy || !task.enabled}
                      title={!task.enabled ? "任务已停用" : "立即再次运行"}
                      onClick={rerun}
                    >
                      再次运行
                    </Button>
                  )}
                  {task && onEditTask && (
                    <Button
                      variant="ghost"
                      size="sm"
                      disabled={task.running}
                      onClick={() => onEditTask(task)}
                    >
                      编辑任务
                    </Button>
                  )}
                  {onOpenHealth && (
                    <Button variant="ghost" size="sm" onClick={onOpenHealth}>
                      数据状态
                    </Button>
                  )}
                  {onOpenData && (
                    <Button variant="ghost" size="sm" onClick={onOpenData}>
                      去数据页
                    </Button>
                  )}
                </div>
              </section>

              {run.error && (
                <section className="space-y-2">
                  <h3 className="text-[12px] font-medium text-fg">错误</h3>
                  <div className="rounded-[3px] border border-up/40 bg-up/5 px-3 py-2">
                    <p className="text-[12px] text-up">{human?.summary}</p>
                    <pre className="mt-1.5 overflow-auto font-mono text-[11px] whitespace-pre-wrap text-up/90">
                      {run.error}
                    </pre>
                  </div>
                </section>
              )}

              <section className="space-y-2">
                <h3 className="text-[12px] font-medium text-fg">分片进度</h3>
                {data && (
                  <>
                    <div className="grid grid-cols-5 gap-2">
                      {[
                        ["成功", data.shards.success, "text-down"],
                        ["失败", data.shards.failed, data.shards.failed > 0 ? "text-up" : "text-muted"],
                        ["待处理", data.shards.pending, "text-muted"],
                        ["运行中", data.shards.running, "text-primary"],
                        ["已记录", data.shards.recorded, "text-faint"],
                      ].map(([label, value, tone]) => (
                        <div
                          key={String(label)}
                          className="rounded-[3px] border border-line-soft px-2.5 py-2"
                        >
                          <p className="text-[11px] text-faint">{label}</p>
                          <p className={`mt-0.5 font-mono text-[16px] ${tone}`}>
                            {formatCount(value as number)}
                          </p>
                        </div>
                      ))}
                    </div>
                    {data.failed_shards.length === 0 ? (
                      <p className="text-[12px] text-muted">没有失败分片。</p>
                    ) : (
                      <div className="overflow-x-auto rounded-[3px] border border-line-soft">
                        <table className="w-full border-collapse text-[11.5px]">
                          <thead>
                            <tr className="border-b border-line text-[11px] text-faint">
                              {["失败分片", "错误", "行数", "更新时间"].map((label) => (
                                <th key={label} className="px-2 py-1.5 text-left font-medium">
                                  {label}
                                </th>
                              ))}
                            </tr>
                          </thead>
                          <tbody>
                            {data.failed_shards.map((shard) => (
                              <tr
                                key={shard.shard_key}
                                className="border-b border-line-soft/60 align-top"
                              >
                                <td className="px-2 py-1.5 font-mono text-fg">
                                  {shard.shard_key}
                                </td>
                                <td className="px-2 py-1.5 text-up" title={shard.error ?? ""}>
                                  {shard.error ? humanizeError(shard.error).summary : "—"}
                                </td>
                                <td className="px-2 py-1.5 font-mono text-muted">
                                  {formatCount(shard.rows)}
                                </td>
                                <td className="px-2 py-1.5 font-mono text-[11px] text-faint">
                                  {formatDateTime(shard.updated_at)}
                                </td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                        {data.failed_shards_truncated && (
                          <p className="px-2 py-1.5 text-[11px] text-faint">
                            仅显示前 {data.failed_shards.length} 个失败分片，完整列表见数据库检查点。
                          </p>
                        )}
                      </div>
                    )}
                  </>
                )}
                {!data && !detail.isLoading && <p className="text-[12px] text-muted">没有分片明细。</p>}
              </section>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
