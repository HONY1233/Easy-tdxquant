import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { StatusDot, StatusSwitch, ProgressBar, type PipelinePhase } from "@/components/status";
import { Badge } from "@/components/ui/badge";
import { PipelineRail } from "@/components/pipeline-rail";
import { Button } from "@/components/ui/button";
import { Input, Label, Select, Textarea } from "@/components/ui/input";
import { useRuns, useTaskActions, useTasks, statusLabel } from "@/api/collect";
import {
  useNewsChannelActions,
  useNewsChannels,
  usePrune,
  useRetention,
} from "@/api/platform";
import { notify } from "@/components/toast";
import { formatClock, formatDuration, formatBytes } from "@/lib/format";
import type { RunStatus, RunSummary, Task } from "@/lib/types";
import type { TaskInput } from "@/api/collect";

// 采集：任务 → 运行 → 渠道 → 保留，一条纵向的管线管理线。
// 所有写操作都对应一个真实端点，运行中的任务禁止编辑/删除（后端 409，界面先行禁用）。

function runPhase(run: RunSummary): PipelinePhase {
  if (run.status === "running") return run.rows > 0 ? "persisting" : "fetching";
  if (run.status === "success") return "ok";
  if (run.status === "failed") return "failed";
  return "cancelled";
}

export function CollectView() {
  const tasks = useTasks(true);
  const runs = useRuns(true);
  const actions = useTaskActions();
  const [editing, setEditing] = useState<Task | null>(null);
  const [formOpen, setFormOpen] = useState(false);
  const [pendingDelete, setPendingDelete] = useState<Task | null>(null);

  const openCreate = () => {
    setEditing(null);
    setFormOpen(true);
  };
  const openEdit = (task: Task) => {
    setEditing(task);
    setFormOpen(true);
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="02 / 采集"
        title="任务与运行"
        note="任务定义抓什么、怎么抓；运行记录显示每一批写了多少行。"
        actions={
          <Button size="sm" onClick={openCreate}>
            新建任务
          </Button>
        }
      />

      <ErrorLine error={tasks.isError ? tasks.error : null} />

      <Panel
        title="任务"
        hint={tasks.data ? `${tasks.data.length} 个` : undefined}
        bodyClassName="p-0"
      >
        <div className="overflow-x-auto">
          <table className="w-full border-collapse text-[12.5px]">
            <thead>
              <tr className="border-b border-line text-[11px] text-faint">
                {["", "任务", "数据集 / 方法", "调度", "下次运行", "上次运行", "操作"].map((label) => (
                  <th key={label} className="px-2.5 py-1.5 text-left font-medium whitespace-nowrap">
                    {label}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {(tasks.data ?? []).map((task) => (
                <tr key={task.id} className="border-b border-line-soft/60">
                  <td className="px-2.5 py-2">
                    <StatusSwitch
                      checked={task.enabled}
                      aria-label={`启用 ${task.name}`}
                      disabled={actions.toggle.isPending}
                      onCheckedChange={(enabled) =>
                        actions.toggle.mutate(
                          { id: task.id, enabled },
                          { onSuccess: () => notify(enabled ? "已启用任务" : "已停用任务", "ok") },
                        )
                      }
                    />
                  </td>
                  <td className="px-2.5 py-2">
                    <p className="flex items-center gap-2">
                      <span className="font-mono text-[11px] text-faint">#{task.id}</span>
                      <span className="text-fg">{task.name}</span>
                      {task.running && <Badge tone="run">运行中</Badge>}
                    </p>
                    <p className="mt-0.5 font-mono text-[11px] text-faint">
                      {task.mode} · 分片 {task.shard_size} · 并发 {task.concurrency}
                    </p>
                  </td>
                  <td className="px-2.5 py-2">
                    <p className="text-muted">{task.dataset}</p>
                    <p className="font-mono text-[11px] text-faint">{task.method}</p>
                  </td>
                  <td className="px-2.5 py-2 text-muted">
                    {task.schedule_kind === "manual" ? "手动" : `${task.schedule_kind} ${task.schedule_expr ?? ""}`}
                  </td>
                  <td className="px-2.5 py-2 font-mono text-[11.5px] text-muted">
                    {task.next_run_at ? task.next_run_at.replace("T", " ").slice(5, 16) : "—"}
                  </td>
                  <td className="px-2.5 py-2 font-mono text-[11.5px] text-muted">
                    {task.last_run_at ? task.last_run_at.replace("T", " ").slice(5, 16) : "—"}
                  </td>
                  <td className="px-2.5 py-2">
                    <div className="flex items-center gap-1.5">
                      <Button
                        variant="outline"
                        size="sm"
                        disabled={actions.runNow.isPending || !task.enabled}
                        title={task.enabled ? "立即运行一次" : "任务已停用"}
                        onClick={() =>
                          actions.runNow.mutate(task.id, {
                            onSuccess: (result) =>
                              notify(`已触发运行 #${(result as { run_id: number }).run_id}`, "ok"),
                            onError: (error) => notify(String(error), "err"),
                          })
                        }
                      >
                        立即运行
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={task.running}
                        title={task.running ? "运行中不可编辑" : "编辑任务"}
                        onClick={() => openEdit(task)}
                      >
                        编辑
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={task.running}
                        className="text-up"
                        title={task.running ? "运行中不可删除" : "删除任务"}
                        onClick={() => setPendingDelete(task)}
                      >
                        删除
                      </Button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {tasks.data?.length === 0 && (
            <p className="px-3.5 py-8 text-center text-[12.5px] text-muted">
              还没有任务。点「新建任务」定义第一个采集。
            </p>
          )}
        </div>
      </Panel>

      <PipelineRail runs={runs.data ?? []} tasks={tasks.data ?? []} />

      {pendingDelete && (
        <DeleteTaskPanel
          task={pendingDelete}
          pending={actions.remove.isPending}
          onCancel={() => setPendingDelete(null)}
          onConfirm={() =>
            actions.remove.mutate(pendingDelete.id, {
              onSuccess: () => {
                notify(`已删除任务 #${pendingDelete.id}`, "ok");
                setPendingDelete(null);
              },
              onError: (error) => notify(String(error), "err"),
            })
          }
        />
      )}

      {formOpen && (
        <TaskForm
          key={editing?.id ?? "new"}
          task={editing}
          pending={actions.create.isPending || actions.update.isPending}
          onClose={() => setFormOpen(false)}
          onSubmit={(input) => {
            const done = {
              onSuccess: () => {
                notify(editing ? "已保存任务" : "已创建任务", "ok");
                setFormOpen(false);
              },
              onError: (error: unknown) => notify(String(error), "err"),
            };
            if (editing) actions.update.mutate({ id: editing.id, input }, done);
            else actions.create.mutate(input, done);
          }}
        />
      )}

      <RunsPanel
        runs={runs.data ?? []}
        loading={runs.isLoading}
        onCancel={(id) =>
          actions.cancelRun.mutate(id, {
            onSuccess: () => notify(`已请求取消运行 #${id}`, "ok"),
            onError: (error) => notify(String(error), "err"),
          })
        }
      />

      <div className="grid grid-cols-2 gap-4 max-xl:grid-cols-1">
        <ChannelsPanel />
        <RetentionPanel />
      </div>
    </div>
  );
}

function DeleteTaskPanel({
  task,
  pending,
  onCancel,
  onConfirm,
}: {
  task: Task;
  pending: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const [typed, setTyped] = useState("");
  const match = typed.trim() === task.name;
  return (
    <Panel title={`删除任务 #${task.id}`} className="border-up/40">
      <p className="text-[12.5px] text-fg">
        删除后运行历史会一并清除，且不可恢复。若只是想停掉调度，把任务停用即可。
      </p>
      <p className="mt-1 text-[11.5px] text-muted">
        输入任务名 <span className="font-mono text-fg">{task.name}</span> 确认：
      </p>
      <div className="mt-2 flex items-center gap-2">
        <Input value={typed} onChange={(event) => setTyped(event.target.value)} placeholder={task.name} />
        <Button variant="danger" size="sm" disabled={!match || pending} onClick={onConfirm}>
          确认删除
        </Button>
        <Button variant="ghost" size="sm" onClick={onCancel}>
          取消
        </Button>
      </div>
    </Panel>
  );
}

function RunsPanel({
  runs,
  loading,
  onCancel,
}: {
  runs: RunSummary[];
  loading: boolean;
  onCancel: (id: number) => void;
}) {
  return (
    <Panel title="运行记录" hint="有运行中任务时 2 秒刷新" bodyClassName="p-0">
      <div className="max-h-[320px] divide-y divide-line-soft/60 overflow-auto">
        {loading && <p className="px-3.5 py-5 text-[12.5px] text-muted">读取中…</p>}
        {!loading && runs.length === 0 && (
          <p className="px-3.5 py-5 text-[12.5px] text-muted">没有运行记录。</p>
        )}
        {runs.map((run) => {
          const total = run.total_shards ?? 0;
          return (
            <div key={run.id} className="px-3.5 py-2">
              <div className="flex items-center gap-3 text-[12.5px]">
                <StatusDot phase={runPhase(run)} />
                <span className="font-mono text-faint">#{run.id}</span>
                <span className="text-muted">任务 {run.task_id}</span>
                <Badge tone={run.status === "failed" ? "err" : run.status === "running" ? "run" : "default"}>
                  {statusLabel(run.status as RunStatus)}
                </Badge>
                <span className="font-mono text-[11.5px] text-muted">{run.trigger}</span>
                <span className="ml-auto font-mono tabular-nums text-fg">
                  {run.rows.toLocaleString()} 行 · {formatBytes(run.bytes)}
                </span>
                <span className="w-16 text-right font-mono text-[11.5px] text-muted">
                  {formatDuration(run.duration_ms)}
                </span>
                <span className="w-24 text-right font-mono text-[11.5px] text-faint">
                  {formatClock(run.started_at)}
                </span>
                {run.status === "running" ? (
                  <Button variant="ghost" size="sm" className="text-up" onClick={() => onCancel(run.id)}>
                    取消
                  </Button>
                ) : (
                  <span className="w-[52px]" />
                )}
              </div>
              {run.status === "running" && (
                <div className="mt-1.5 flex items-center gap-2">
                  <div className="flex-1">
                    <ProgressBar value={run.pages} max={total > 0 ? total : null} />
                  </div>
                  <span className="shrink-0 font-mono text-[11px] text-faint">
                    {total > 0 ? `${run.pages}/${total} 分片` : "已抓取，等待首批落库"}
                  </span>
                </div>
              )}
              {run.error && <p className="mt-1 font-mono text-[11px] text-up">{run.error}</p>}
            </div>
          );
        })}
      </div>
    </Panel>
  );
}

function TaskForm({
  task,
  pending,
  onClose,
  onSubmit,
}: {
  task: Task | null;
  pending: boolean;
  onClose: () => void;
  onSubmit: (input: TaskInput) => void;
}) {
  const [name, setName] = useState(task?.name ?? "");
  const [dataset, setDataset] = useState(task?.dataset ?? "");
  const [method, setMethod] = useState(task?.method ?? "");
  const [params, setParams] = useState(task ? JSON.stringify(task.params ?? {}, null, 2) : '{\n  "codes": ["sz000001"]\n}');
  const [mode, setMode] = useState<string>(task?.mode ?? "incremental");
  const [scheduleKind, setScheduleKind] = useState<string>(task?.schedule_kind ?? "manual");
  const [scheduleExpr, setScheduleExpr] = useState(task?.schedule_expr ?? "");
  const [shardSize, setShardSize] = useState(String(task?.shard_size ?? 100));
  const [concurrency, setConcurrency] = useState(String(task?.concurrency ?? 1));
  const [timeoutMs, setTimeoutMs] = useState(String(task?.timeout_ms ?? 8000));
  const [retry, setRetry] = useState(String(task?.retry ?? 2));
  const [watermarkType, setWatermarkType] = useState(task?.watermark_type ?? "");
  const [overlapDays, setOverlapDays] = useState(String(task?.overlap_days ?? 0));
  const [maxPages, setMaxPages] = useState(task?.max_pages ? String(task.max_pages) : "");
  const [maxRecords, setMaxRecords] = useState(task?.max_records ? String(task.max_records) : "");
  const [retentionDays, setRetentionDays] = useState(task?.retention_days ? String(task.retention_days) : "");
  const [error, setError] = useState<string | null>(null);

  const submit = () => {
    let parsed: unknown;
    try {
      parsed = params.trim() ? JSON.parse(params) : {};
    } catch {
      setError("params 不是合法 JSON");
      return;
    }
    if (!name.trim() || !dataset.trim() || !method.trim()) {
      setError("任务名、数据集、方法都必填");
      return;
    }
    if (scheduleKind !== "manual" && !scheduleExpr.trim()) {
      setError("非手动调度必须填写调度表达式");
      return;
    }
    setError(null);
    onSubmit({
      name: name.trim(),
      dataset: dataset.trim(),
      method: method.trim(),
      params: (parsed ?? {}) as Record<string, unknown>,
      mode,
      schedule_kind: scheduleKind,
      schedule_expr: scheduleKind === "manual" ? null : scheduleExpr.trim(),
      shard_size: Number(shardSize) || 100,
      concurrency: Number(concurrency) || 1,
      timeout_ms: Number(timeoutMs) || 8000,
      retry: Number(retry),
      watermark_type: watermarkType.trim() || null,
      overlap_days: Number(overlapDays) || 0,
      max_pages: maxPages ? Number(maxPages) : null,
      max_records: maxRecords ? Number(maxRecords) : null,
      retention_days: retentionDays ? Number(retentionDays) : null,
    });
  };

  return (
    <Panel
      title={task ? `编辑任务 #${task.id}` : "新建任务"}
      hint={task ? "运行中的任务不可编辑" : "四段式：基本 → 调度 → 执行 → 保留"}
      actions={
        <>
          <Button variant="ghost" size="sm" onClick={onClose}>
            取消
          </Button>
          <Button size="sm" disabled={pending} onClick={submit}>
            {task ? "保存修改" : "创建任务"}
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        <ErrorLine error={error} />

        <div className="grid grid-cols-4 gap-3 max-xl:grid-cols-2">
          <div className="col-span-2 max-xl:col-span-1">
            <Label>任务名</Label>
            <Input value={name} onChange={(event) => setName(event.target.value)} placeholder="日线全市场" />
          </div>
          <div>
            <Label>数据集</Label>
            <Input value={dataset} onChange={(event) => setDataset(event.target.value)} placeholder="klines" />
          </div>
          <div>
            <Label>方法</Label>
            <Input value={method} onChange={(event) => setMethod(event.target.value)} placeholder="bars.kline" />
          </div>
        </div>

        <div>
          <Label>params（JSON）</Label>
          <Textarea
            rows={4}
            value={params}
            onChange={(event) => setParams(event.target.value)}
            className="w-full"
            spellCheck={false}
          />
        </div>

        <div className="grid grid-cols-4 gap-3 max-xl:grid-cols-2">
          <div>
            <Label>调度</Label>
            <Select value={scheduleKind} onChange={(event) => setScheduleKind(event.target.value)} className="w-full">
              <option value="manual">手动</option>
              <option value="interval">间隔</option>
              <option value="daily">每日</option>
            </Select>
          </div>
          <div>
            <Label>调度表达式</Label>
            <Input
              value={scheduleExpr}
              onChange={(event) => setScheduleExpr(event.target.value)}
              placeholder={scheduleKind === "daily" ? "09:30" : scheduleKind === "interval" ? "600" : "—"}
              disabled={scheduleKind === "manual"}
            />
          </div>
          <div>
            <Label>模式</Label>
            <Select value={mode} onChange={(event) => setMode(event.target.value)} className="w-full">
              <option value="incremental">增量</option>
              <option value="full">全量</option>
              <option value="backfill">回补</option>
              <option value="refresh">刷新</option>
            </Select>
          </div>
          <div>
            <Label>水位字段</Label>
            <Input
              value={watermarkType}
              onChange={(event) => setWatermarkType(event.target.value)}
              placeholder="trade_date"
            />
          </div>
        </div>

        <details className="rounded-[3px] border border-line-soft">
          <summary className="cursor-pointer px-2.5 py-1.5 text-[12px] text-muted">执行参数</summary>
          <div className="grid grid-cols-5 gap-3 px-2.5 py-2.5 max-xl:grid-cols-2">
            <div>
              <Label>分片大小</Label>
              <Input value={shardSize} onChange={(event) => setShardSize(event.target.value)} />
            </div>
            <div>
              <Label>并发</Label>
              <Input value={concurrency} onChange={(event) => setConcurrency(event.target.value)} />
            </div>
            <div>
              <Label>超时 ms</Label>
              <Input value={timeoutMs} onChange={(event) => setTimeoutMs(event.target.value)} />
            </div>
            <div>
              <Label>重试</Label>
              <Input value={retry} onChange={(event) => setRetry(event.target.value)} />
            </div>
            <div>
              <Label>最大页数</Label>
              <Input value={maxPages} onChange={(event) => setMaxPages(event.target.value)} placeholder="不限" />
            </div>
            <div>
              <Label>最大记录</Label>
              <Input value={maxRecords} onChange={(event) => setMaxRecords(event.target.value)} placeholder="不限" />
            </div>
          </div>
        </details>

        <details className="rounded-[3px] border border-line-soft">
          <summary className="cursor-pointer px-2.5 py-1.5 text-[12px] text-muted">水位与保留</summary>
          <div className="grid grid-cols-3 gap-3 px-2.5 py-2.5 max-xl:grid-cols-1">
            <div>
              <Label>重叠天数</Label>
              <Input value={overlapDays} onChange={(event) => setOverlapDays(event.target.value)} />
            </div>
            <div>
              <Label>保留天数</Label>
              <Input
                value={retentionDays}
                onChange={(event) => setRetentionDays(event.target.value)}
                placeholder="沿用全局策略"
              />
            </div>
          </div>
        </details>
      </div>
    </Panel>
  );
}

function ChannelsPanel() {
  const channels = useNewsChannels(true);
  const actions = useNewsChannelActions();
  const [source, setSource] = useState("xueqiu");
  const [channelId, setChannelId] = useState("");
  const [channelName, setChannelName] = useState("");
  const [group, setGroup] = useState("");

  return (
    <Panel
      title="新闻渠道"
      hint={channels.data ? `${channels.data.filter((item) => item.enabled).length}/${channels.data.length} 启用` : undefined}
      bodyClassName="p-0"
    >
      <div className="divide-y divide-line-soft/60">
        {(channels.data ?? []).map((channel) => (
          <div key={channel.key} className="flex items-center gap-2.5 px-3.5 py-1.5 text-[12px]">
            <StatusSwitch
              checked={channel.enabled}
              aria-label={`启用 ${channel.name}`}
              onCheckedChange={(enabled) =>
                actions.toggle.mutate(
                  { source: channel.source, channel_id: channel.channel_id, enabled },
                  { onSuccess: () => notify(enabled ? "已启用渠道" : "已停用渠道", "ok") },
                )
              }
            />
            <span className="font-mono text-[11px] text-faint">{channel.source}</span>
            <span className="text-fg">{channel.name}</span>
            <span className="font-mono text-[11px] text-faint">#{channel.channel_id}</span>
            {channel.group_name && <span className="text-[11px] text-muted">{channel.group_name}</span>}
            <Button
              variant="ghost"
              size="sm"
              className="ml-auto text-up"
              onClick={() =>
                actions.remove.mutate({ source: channel.source, channel_id: channel.channel_id }, {
                  onSuccess: () => notify("已删除渠道", "ok"),
                  onError: (error) => notify(String(error), "err"),
                })
              }
            >
              删除
            </Button>
          </div>
        ))}
        {channels.data?.length === 0 && (
          <p className="px-3.5 py-4 text-[12.5px] text-muted">还没有渠道。添加后采集调度会按 enabled 过滤。</p>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t border-line-soft px-3.5 py-2">
        <Input
          value={source}
          onChange={(event) => setSource(event.target.value)}
          placeholder="来源"
          className="w-28"
        />
        <Input
          value={channelId}
          onChange={(event) => setChannelId(event.target.value)}
          placeholder="ID"
          className="w-20"
        />
        <Input
          value={channelName}
          onChange={(event) => setChannelName(event.target.value)}
          placeholder="名称"
          className="w-32 flex-1"
        />
        <Input
          value={group}
          onChange={(event) => setGroup(event.target.value)}
          placeholder="分组"
          className="w-24"
        />
        <Button
          size="sm"
          disabled={!channelId || !channelName.trim() || actions.upsert.isPending}
          onClick={() =>
            actions.upsert.mutate(
              {
                source: source.trim(),
                channel_id: Number(channelId),
                name: channelName.trim(),
                group_name: group.trim() || null,
                enabled: true,
              },
              {
                onSuccess: () => {
                  notify("已保存渠道", "ok");
                  setChannelId("");
                  setChannelName("");
                },
                onError: (error) => notify(String(error), "err"),
              },
            )
          }
        >
          添加
        </Button>
      </div>
    </Panel>
  );
}

function RetentionPanel() {
  const retention = useRetention();
  const prune = usePrune();
  const client = useQueryClient();
  const policy = retention.data as Record<string, number> | undefined;
  const labels: Record<string, string> = {
    raw_days: "原始载荷",
    snapshot_days: "快照",
    news_days: "新闻",
    audit_days: "审计",
    change_keep: "变更保留",
  };

  return (
    <Panel
      title="保留策略"
      hint="只读，来自设置表"
      actions={
        <Button
          variant="ghost"
          size="sm"
          disabled={prune.isPending}
          onClick={() =>
            prune.mutate(undefined, {
              onSuccess: () => {
                notify("已按策略清理", "ok");
                void client.invalidateQueries({ queryKey: ["overview"] });
              },
              onError: (error) => notify(String(error), "err"),
            })
          }
        >
          {prune.isPending ? "清理中…" : "立即清理"}
        </Button>
      }
    >
      <div className="space-y-1">
        {policy &&
          Object.entries(labels).map(([key, label]) => (
            <div
              key={key}
              className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 pb-1"
            >
              <span className="shrink-0 text-[12px] text-muted">{label}</span>
              <span className="font-mono text-[12.5px] whitespace-nowrap text-fg">
                {policy[key]?.toLocaleString() ?? "—"}
                <span className="ml-1 text-[11px] text-faint">{key === "change_keep" ? "条" : "天"}</span>
              </span>
            </div>
          ))}
      </div>
      <p className="mt-2 text-[11.5px] text-faint">
        清理会删除超出保留期的原始载荷与快照，随后做一次增量 vacuum；新闻正文与审计各自独立计算。
      </p>
    </Panel>
  );
}
