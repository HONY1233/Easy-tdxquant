import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { StatusDot, StatusSwitch, ProgressBar, type PipelinePhase } from "@/components/status";
import { DatasetHealthPanel } from "@/components/dataset-health";
import { Badge } from "@/components/ui/badge";
import { PipelineRail } from "@/components/pipeline-rail";
import { TaskDrawer } from "@/components/task-drawer";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useRuns, useTaskActions, useTasks, statusLabel } from "@/api/collect";
import { usePresetSpeed, usePresets, usePresetToggle, type PresetSpeed } from "@/api/presets";
import {
  useNewsChannelActions,
  useNewsChannels,
  usePrune,
  useRetention,
} from "@/api/platform";
import { notify } from "@/components/toast";
import { formatClock, formatCount, formatDateTime, formatDuration, formatBytes } from "@/lib/format";
import { cn } from "@/components/ui/utils";
import type { RunStatus, RunSummary, Task } from "@/lib/types";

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

      <PresetPanel />

      <DatasetHealthPanel />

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
        <TaskDrawer
          key={editing?.id ?? "new"}
          task={editing}
          pending={
            actions.create.isPending || actions.update.isPending || actions.runNow.isPending
          }
          onClose={() => setFormOpen(false)}
          onSubmit={(input, runAfter) => {
            if (editing) {
              actions.update.mutate(
                { id: editing.id, input },
                {
                  onSuccess: () => {
                    notify("已保存任务", "ok");
                    setFormOpen(false);
                  },
                  onError: (error) => notify(String(error), "err"),
                },
              );
              return;
            }
            actions.create.mutate(input, {
              onSuccess: ({ id }) => {
                setFormOpen(false);
                if (!runAfter) {
                  notify(`已创建任务 #${id}`, "ok");
                  return;
                }
                // 创建后立刻试跑：绝大多数新建的意图就是验证这条路通不通。
                actions.runNow.mutate(id, {
                  onSuccess: (result) =>
                    notify(
                      `已创建任务 #${id} 并触发运行 #${(result as { run_id: number }).run_id}`,
                      "ok",
                    ),
                  onError: (error) => notify(`任务 #${id} 已创建，但触发运行失败：${String(error)}`, "err"),
                });
              },
              onError: (error) => notify(String(error), "err"),
            });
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

// 套餐：把一类任务收成一个开关；任务本身仍在下面的高级列表里。
// 空套餐不显示“开启”，而是指向新建入口，避免点了没反应。
// 速度档的文案与后端 SPEEDS 表一致：省心 50×1、更快 100×4、更稳 20×1。
const SPEED_OPTIONS: { id: PresetSpeed; name: string; hint: string }[] = [
  { id: "steady", name: "省心", hint: "省心：每批 50 只，1 路并发" },
  { id: "fast", name: "更快", hint: "更快：每批 100 只，4 路并发" },
  { id: "safe", name: "更稳", hint: "更稳：每批 20 只，1 路并发" },
];

function PresetPanel() {
  const presets = usePresets();
  const toggle = usePresetToggle();
  const speed = usePresetSpeed();
  return (
    <Panel title="采集套餐" hint="一个开关控制一类数据；单项任务在下方仍可单独调整">
      {presets.isError && <ErrorLine error={presets.error} />}
      <div className="grid grid-cols-3 gap-3 max-xl:grid-cols-1">
        {(presets.data ?? []).map((preset) => (
          <div key={preset.id} className="rounded-[3px] border border-line-soft px-3 py-2.5">
            <div className="flex items-center gap-2">
              <span className="min-w-0 flex-1 truncate text-[12.5px] text-fg">{preset.name}</span>
              <StatusSwitch
                checked={preset.enabled}
                disabled={preset.task_count === 0 || toggle.isPending}
                aria-label={`启用 ${preset.name}`}
                onCheckedChange={(enabled) =>
                  toggle.mutate(
                    { id: preset.id, enabled },
                    {
                      onSuccess: (result) =>
                        notify(
                          enabled
                            ? `已开启${preset.name}（${result.changed} 个任务）`
                            : `已暂停${preset.name}`,
                          "ok",
                        ),
                      onError: (error) => notify(String(error), "err"),
                    },
                  )
                }
              />
            </div>
            <p className="mt-1 text-[11px] text-faint">
              {preset.task_count === 0
                ? "还没有这类任务，去下方高级列表新建"
                : `${preset.enabled_count}/${preset.task_count} 个任务已启用`}
            </p>
            {preset.coverage && (
              <p className="mt-1 text-[11px] text-muted">
                {[
                  preset.coverage.symbols !== null
                    ? `覆盖 ${formatCount(preset.coverage.symbols)} 只`
                    : null,
                  preset.coverage.rows_today > 0
                    ? `今日写入 ${formatCount(preset.coverage.rows_today)} 行`
                    : null,
                  preset.coverage.freshness_at
                    ? `最近更新 ${formatDateTime(preset.coverage.freshness_at)}`
                    : "还没采集过",
                ]
                  .filter((part): part is string => Boolean(part))
                  .join(" · ")}
              </p>
            )}
            {preset.facets.length > 0 && (
              <div className="mt-2 flex flex-wrap gap-1">
                {preset.facets.map((facet) => (
                  <button
                    key={facet.id}
                    type="button"
                    disabled={facet.task_count === 0 || toggle.isPending}
                    onClick={() =>
                      toggle.mutate(
                        { id: facet.id, enabled: !facet.enabled },
                        {
                          onSuccess: (result) =>
                            notify(
                              `${facet.enabled ? "已暂停" : "已开启"}${facet.name}（${result.changed} 个任务）`,
                              "ok",
                            ),
                          onError: (error) => notify(String(error), "err"),
                        },
                      )
                    }
                    className={cn(
                      "rounded-full border px-2 py-0.5 text-[10.5px] transition-colors",
                      facet.task_count === 0
                        ? "border-line-soft text-faint opacity-60"
                        : facet.enabled
                          ? "border-down/40 bg-down/5 text-down"
                          : "border-line text-muted hover:text-fg",
                    )}
                    title={
                      facet.task_count === 0
                        ? `${facet.name}：还没有任务`
                        : `${facet.name}：${facet.enabled_count}/${facet.task_count} 启用，点击切换`
                    }
                  >
                    {facet.name}
                    {facet.task_count > 0 && ` ${facet.enabled_count}/${facet.task_count}`}
                  </button>
                ))}
              </div>
            )}
            <div className="mt-2 flex flex-wrap items-center gap-1">
              <span className="text-[10.5px] text-faint">速度</span>
              {SPEED_OPTIONS.map((option) => (
                <button
                  key={option.id}
                  type="button"
                  aria-label={`${preset.name} 速度 ${option.name}`}
                  disabled={preset.task_count === 0 || speed.isPending}
                  title={option.hint}
                  onClick={() =>
                    speed.mutate(
                      { id: preset.id, speed: option.id },
                      {
                        onSuccess: (result) =>
                          notify(
                            `${preset.name}已切到${option.name}：每批 ${result.shard_size} 只 × ${result.concurrency} 路`,
                            "ok",
                          ),
                        onError: (error) => notify(String(error), "err"),
                      },
                    )
                  }
                  className={cn(
                    "rounded-full border px-2 py-0.5 text-[10.5px] transition-colors",
                    preset.task_count === 0
                      ? "border-line-soft text-faint opacity-60"
                      : preset.speed === option.id
                        ? "border-primary/50 bg-primary/10 text-primary"
                        : "border-line text-muted hover:text-fg",
                  )}
                >
                  {option.name}
                </button>
              ))}
            </div>
          </div>
        ))}
        {presets.isLoading && <p className="text-[12px] text-muted">读取中…</p>}
      </div>
    </Panel>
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
