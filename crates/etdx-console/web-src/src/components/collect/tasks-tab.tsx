import { useMemo, useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { ProgressBar, StatusDot, StatusSwitch } from "@/components/status";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { runPhase } from "@/components/run-detail";
import { notify } from "@/components/toast";
import { statusLabel, useTaskActions, type BulkAction } from "@/api/collect";
import { usePresetSpeed, usePresetToggle, usePresets, type PresetSpeed } from "@/api/presets";
import { useNewsSeed, useSchedule } from "@/api/monitor";
import {
  familyOf,
  presetCreateSeed,
  scheduleLabel,
  type TaskSeed,
} from "@/lib/collect";
import { errorText } from "@/lib/errors";
import { formatCount, formatDateTime, formatDuration } from "@/lib/format";
import { humanizeError } from "@/lib/humanize";
import type { Task } from "@/lib/types";

const SPEED_OPTIONS: { id: PresetSpeed; name: string; hint: string }[] = [
  { id: "steady", name: "省心", hint: "省心：每批 50 只，1 路并发" },
  { id: "fast", name: "更快", hint: "更快：每批 100 只，4 路并发" },
  { id: "safe", name: "更稳", hint: "更稳：每批 20 只，1 路并发" },
];

const BULK_LABEL: Record<BulkAction, string> = {
  enable: "启用",
  disable: "停用",
  run: "立即运行",
  delete: "删除",
};

type TaskFilter = "all" | "enabled" | "disabled" | "running";
type FamilyFilter = "all" | "market" | "financial" | "news" | "other";
type TaskSort = "name" | "next" | "last" | "status";
type Density = "comfortable" | "compact";
type OptionalColumn = "dataset" | "schedule" | "lastRun" | "nextRun" | "lastRunAt";

const OPTIONAL_COLUMNS: { key: OptionalColumn; label: string }[] = [
  { key: "dataset", label: "数据集 / 方法" },
  { key: "schedule", label: "调度" },
  { key: "lastRun", label: "最近运行" },
  { key: "nextRun", label: "下次运行" },
  { key: "lastRunAt", label: "上次运行" },
];

function PresetPanel({ onCreate }: { onCreate: (seed?: TaskSeed | null) => void }) {
  const presets = usePresets();
  const toggle = usePresetToggle();
  const speed = usePresetSpeed();
  const [pendingSpeed, setPendingSpeed] = useState<{
    presetId: string;
    presetName: string;
    speed: PresetSpeed;
    optionName: string;
    count: number;
    shard: number;
    concurrency: number;
  } | null>(null);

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
                      onError: (error) => notify(errorText(error), "err"),
                    },
                  )
                }
              />
            </div>
            {preset.task_count === 0 ? (
              <button
                type="button"
                className="mt-1 text-left text-[11px] text-primary hover:underline"
                onClick={() => onCreate(presetCreateSeed(preset.id))}
              >
                还没有这类任务，新建此类任务
              </button>
            ) : (
              <p className="mt-1 text-[11px] text-faint">
                {preset.enabled_count}/{preset.task_count} 个任务已启用
              </p>
            )}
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
                    aria-pressed={facet.enabled}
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
                          onError: (error) => notify(errorText(error), "err"),
                        },
                      )
                    }
                    className={`rounded-full border px-2 py-0.5 text-[10.5px] transition-colors ${
                      facet.task_count === 0
                        ? "border-line-soft text-faint opacity-60"
                        : facet.enabled
                          ? "border-down/40 bg-down/5 text-down"
                          : "border-line text-muted hover:text-fg"
                    }`}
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
                  aria-pressed={preset.speed === option.id}
                  disabled={preset.task_count === 0 || speed.isPending}
                  title={option.hint}
                  onClick={() =>
                    setPendingSpeed({
                      presetId: preset.id,
                      presetName: preset.name,
                      speed: option.id,
                      optionName: option.name,
                      count: preset.task_count,
                      shard: option.id === "fast" ? 100 : option.id === "safe" ? 20 : 50,
                      concurrency: option.id === "fast" ? 4 : 1,
                    })
                  }
                  className={`rounded-full border px-2 py-0.5 text-[10.5px] transition-colors ${
                    preset.task_count === 0
                      ? "border-line-soft text-faint opacity-60"
                      : preset.speed === option.id
                        ? "border-primary/50 bg-primary/10 text-primary"
                        : "border-line text-muted hover:text-fg"
                  }`}
                >
                  {option.name}
                </button>
              ))}
            </div>
            {pendingSpeed?.presetId === preset.id && (
              <div className="mt-2 rounded-[3px] border border-primary/40 bg-primary/5 px-2.5 py-2 text-[11px]">
                <p className="text-fg">
                  将把{pendingSpeed.presetName}下 {pendingSpeed.count} 个任务的分片和并发覆盖为每批{" "}
                  {pendingSpeed.shard} 只 × {pendingSpeed.concurrency} 路，自定义值会被改写。
                </p>
                <div className="mt-1.5 flex items-center gap-1.5">
                  <Button
                    size="sm"
                    disabled={speed.isPending}
                    onClick={() =>
                      speed.mutate(
                        { id: pendingSpeed.presetId, speed: pendingSpeed.speed },
                        {
                          onSuccess: (result) => {
                            notify(
                              `${pendingSpeed.presetName}已切到${pendingSpeed.optionName}：每批 ${result.shard_size} 只 × ${result.concurrency} 路`,
                              "ok",
                            );
                            setPendingSpeed(null);
                          },
                          onError: (error) => notify(errorText(error), "err"),
                        },
                      )
                    }
                  >
                    确认切换
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => setPendingSpeed(null)}
                  >
                    取消
                  </Button>
                </div>
              </div>
            )}
          </div>
        ))}
        {presets.isLoading && <p className="text-[12px] text-muted">读取中…</p>}
      </div>
    </Panel>
  );
}

function ScheduleTimeline({ tasks, onEdit }: { tasks: Task[]; onEdit: (task: Task) => void }) {
  const schedule = useSchedule(true);
  const [horizon, setHorizon] = useState<"24h" | "7d">("24h");
  const now = schedule.data ? new Date(schedule.data.now).getTime() : Date.now();
  const horizonMs = (horizon === "24h" ? 24 : 24 * 7) * 3600 * 1000;

  const upcoming = useMemo(() => {
    const items = (schedule.data?.tasks ?? []).filter((item) => item.schedule_kind !== "manual");
    const enabled = items
      .filter((item) => item.enabled && item.schedule_valid && item.next_run_at)
      .filter((item) => new Date(item.next_run_at as string).getTime() <= now + horizonMs)
      .sort(
        (a, b) =>
          new Date(a.next_run_at as string).getTime() - new Date(b.next_run_at as string).getTime(),
      );
    const disabled = items.filter((item) => !item.enabled);
    const invalid = items.filter((item) => item.enabled && !item.schedule_valid);
    return { enabled, disabled, invalid };
  }, [schedule.data, now, horizonMs]);

  return (
    <Panel
      title="调度时间线"
      hint={`本地时区 · 每日调度按 Asia/Shanghai 计算${schedule.data ? ` · 当前 ${formatDateTime(schedule.data.now)}` : ""}`}
      actions={
        <Select
          aria-label="调度时间范围"
          value={horizon}
          onChange={(event) => setHorizon(event.target.value as "24h" | "7d")}
          className="h-7 text-[12px]"
        >
          <option value="24h">未来 24 小时</option>
          <option value="7d">未来 7 天</option>
        </Select>
      }
    >
      <ErrorLine error={schedule.isError ? schedule.error : null} />
      {schedule.isLoading && <Skeleton className="h-12 w-full" />}
      {schedule.data && (
        <div className="space-y-2">
          {upcoming.invalid.length > 0 && (
            <div className="rounded-[3px] border border-up/40 bg-up/5 px-2.5 py-2">
              <p className="text-[11.5px] text-up">以下任务的调度表达式无效，调度器不会运行它们：</p>
              <div className="mt-1 space-y-1">
                {upcoming.invalid.map((item) => (
                  <div key={item.id} className="flex items-center gap-2 text-[11.5px]">
                    <span className="text-fg">{item.name}</span>
                    <span className="font-mono text-[11px] text-faint">
                      {item.schedule_kind} {item.schedule_expr ?? ""}
                    </span>
                    {(() => {
                      const task = tasks.find((candidate) => candidate.id === item.id);
                      return task ? (
                        <Button variant="ghost" size="sm" className="ml-auto" onClick={() => onEdit(task)}>
                          编辑
                        </Button>
                      ) : null;
                    })()}
                  </div>
                ))}
              </div>
            </div>
          )}
          {upcoming.enabled.length === 0 ? (
            <p className="text-[12px] text-muted">
              {horizon === "24h" ? "未来 24 小时" : "未来 7 天"}没有已启用的定时任务。
            </p>
          ) : (
            <div className="divide-y divide-line-soft/60">
              {upcoming.enabled.map((item) => {
                const task = tasks.find((candidate) => candidate.id === item.id);
                return (
                  <div key={item.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-1.5 text-[12px]">
                    <span className="w-36 shrink-0 font-mono text-[11.5px] text-muted">
                      {formatDateTime(item.next_run_at)}
                    </span>
                    <span className="text-fg">{item.name}</span>
                    <span className="font-mono text-[11px] text-faint">
                      {task ? scheduleLabel(task) : `${item.schedule_kind} ${item.schedule_expr ?? ""}`}
                    </span>
                    {item.running && <Badge tone="run">运行中</Badge>}
                    {task && (
                      <Button
                        variant="ghost"
                        size="sm"
                        className="ml-auto"
                        onClick={() => onEdit(task)}
                      >
                        编辑
                      </Button>
                    )}
                  </div>
                );
              })}
            </div>
          )}
          {upcoming.disabled.length > 0 && (
            <div className="border-t border-line-soft pt-2">
              <p className="text-[11px] text-faint">已停用（不参与调度）</p>
              <div className="mt-1 space-y-0.5">
                {upcoming.disabled.map((item) => (
                  <div key={item.id} className="flex items-center gap-2 text-[11.5px] text-faint opacity-70">
                    <span>{item.name}</span>
                    <span className="font-mono text-[11px]">
                      {item.schedule_kind} {item.schedule_expr ?? ""}
                    </span>
                    {(() => {
                      const task = tasks.find((candidate) => candidate.id === item.id);
                      return task ? (
                        <Button
                          variant="ghost"
                          size="sm"
                          className="ml-auto"
                          onClick={() => onEdit(task)}
                        >
                          编辑
                        </Button>
                      ) : null;
                    })()}
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      )}
    </Panel>
  );
}

export function TasksTab({
  tasks,
  loading,
  error,
  onCreate,
  onEdit,
  onClone,
  onOpenTaskRuns,
}: {
  tasks: Task[];
  loading: boolean;
  error: unknown;
  onCreate: (seed?: TaskSeed | null) => void;
  onEdit: (task: Task) => void;
  onClone: (task: Task) => void;
  onOpenTaskRuns: (taskId: number) => void;
}) {
  const actions = useTaskActions();
  const newsSeed = useNewsSeed();
  const [search, setSearch] = useState("");
  const [statusFilter, setStatusFilter] = useState<TaskFilter>("all");
  const [familyFilter, setFamilyFilter] = useState<FamilyFilter>("all");
  const [sort, setSort] = useState<TaskSort>("name");
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [pendingDelete, setPendingDelete] = useState<Task[] | null>(null);
  const [density, setDensity] = useState<Density>("comfortable");
  const [visibleColumns, setVisibleColumns] = useState<Set<OptionalColumn>>(
    () => new Set(OPTIONAL_COLUMNS.map((column) => column.key)),
  );
  const columnCount = 4 + visibleColumns.size;
  const cellPad = density === "compact" ? "px-2.5 py-1" : "px-2.5 py-2";
  const headPad = density === "compact" ? "px-2.5 py-1" : "px-2.5 py-1.5";

  const toggleColumn = (key: OptionalColumn, checked: boolean) => {
    setVisibleColumns((current) => {
      const next = new Set(current);
      if (checked) next.add(key);
      else next.delete(key);
      return next;
    });
  };

  const filtered = useMemo(() => {
    const keyword = search.trim().toLowerCase();
    const list = tasks.filter((task) => {
      if (keyword) {
        const haystack = `${task.id} ${task.name} ${task.dataset} ${task.method}`.toLowerCase();
        if (!haystack.includes(keyword)) return false;
      }
      if (statusFilter === "enabled" && !task.enabled) return false;
      if (statusFilter === "disabled" && task.enabled) return false;
      if (statusFilter === "running" && !task.running) return false;
      if (familyFilter !== "all" && familyOf(task.dataset) !== familyFilter) return false;
      return true;
    });
    const statusRank = (task: Task) => (task.running ? 0 : task.enabled ? 1 : 2);
    return [...list].sort((a, b) => {
      switch (sort) {
        case "next": {
          const av = a.enabled && a.next_run_at ? new Date(a.next_run_at).getTime() : Infinity;
          const bv = b.enabled && b.next_run_at ? new Date(b.next_run_at).getTime() : Infinity;
          return av - bv || a.id - b.id;
        }
        case "last": {
          const av = a.last_run_at ? new Date(a.last_run_at).getTime() : 0;
          const bv = b.last_run_at ? new Date(b.last_run_at).getTime() : 0;
          return bv - av || a.id - b.id;
        }
        case "status":
          return statusRank(a) - statusRank(b) || a.id - b.id;
        default:
          return a.name.localeCompare(b.name, "zh-CN") || a.id - b.id;
      }
    });
  }, [tasks, search, statusFilter, familyFilter, sort]);

  const visibleIds = filtered.map((task) => task.id);
  const selectedTasks = tasks.filter((task) => selected.has(task.id));
  const allVisibleSelected = visibleIds.length > 0 && visibleIds.every((id) => selected.has(id));
  const anyRunningSelected = selectedTasks.some((task) => task.running);
  const canBulkRun =
    selectedTasks.length > 0 && selectedTasks.every((task) => task.enabled && !task.running);

  const toggleSelected = (id: number, checked: boolean) => {
    setSelected((current) => {
      const next = new Set(current);
      if (checked) next.add(id);
      else next.delete(id);
      return next;
    });
  };

  const toggleAllVisible = (checked: boolean) => {
    setSelected((current) => {
      const next = new Set(current);
      for (const id of visibleIds) {
        if (checked) next.add(id);
        else next.delete(id);
      }
      return next;
    });
  };

  const runBulk = async (action: BulkAction, ids: number[]) => {
    if (ids.length === 0) return;
    try {
      const result = await actions.bulk.mutateAsync({ action, ids });
      const failed = result.results.filter((item) => !item.ok);
      if (result.failed === 0) {
        notify(`${BULK_LABEL[action]}完成：${result.succeeded} 项`, "ok");
        setSelected(new Set());
      } else {
        const reasons = failed
          .slice(0, 2)
          .map((item) => `#${item.id}：${item.error ?? "失败"}`)
          .join("；");
        notify(
          `${BULK_LABEL[action]}：成功 ${result.succeeded} 项，失败 ${result.failed} 项（${reasons}）`,
          "err",
        );
        setSelected(new Set(failed.map((item) => item.id)));
      }
      setPendingDelete(null);
    } catch (caught) {
      notify(errorText(caught), "err");
    }
  };

  const runOne = (task: Task) => {
    actions.runNow.mutate(task.id, {
      onSuccess: (result) => notify(`已触发运行 #${result.run_id}`, "ok"),
      onError: (caught) => notify(errorText(caught), "err"),
    });
  };

  const seedNews = () => {
    newsSeed.mutate(undefined, {
      onSuccess: (result) =>
        notify(
          `已播种新闻任务：新建 ${result.created.length} 个，跳过 ${result.skipped.length} 个；新任务默认停用，请按需启用`,
          "ok",
        ),
      onError: (caught) => notify(errorText(caught), "err"),
    });
  };

  return (
    <div className="space-y-4">
      <PresetPanel onCreate={onCreate} />

      <ScheduleTimeline tasks={tasks} onEdit={onEdit} />

      <Panel
        title="任务"
        hint={loading ? "读取中…" : `${filtered.length}/${tasks.length} 个`}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="outline"
              size="sm"
              disabled={newsSeed.isPending}
              title="按首页栏目与已启用频道创建停用的新闻任务"
              onClick={seedNews}
            >
              {newsSeed.isPending ? "播种中…" : "播种新闻任务"}
            </Button>
            <Button variant="ghost" size="sm" onClick={() => onCreate(null)}>
              从模板新建
            </Button>
          </div>
        }
        bodyClassName="p-0"
      >
        <ErrorLine error={error} />
        <div className="flex flex-wrap items-center gap-2 border-b border-line-soft px-3 py-2">
          <Input
            aria-label="搜索任务"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
            placeholder="搜索任务名、数据集、方法"
            className="h-7 w-56 text-[12px]"
          />
          <Select
            aria-label="按启用状态筛选任务"
            value={statusFilter}
            onChange={(event) => setStatusFilter(event.target.value as TaskFilter)}
            className="h-7 text-[12px]"
          >
            <option value="all">全部状态</option>
            <option value="enabled">已启用</option>
            <option value="disabled">已停用</option>
            <option value="running">运行中</option>
          </Select>
          <Select
            aria-label="按数据家族筛选任务"
            value={familyFilter}
            onChange={(event) => setFamilyFilter(event.target.value as FamilyFilter)}
            className="h-7 text-[12px]"
          >
            <option value="all">全部家族</option>
            <option value="market">行情</option>
            <option value="financial">财务与公司</option>
            <option value="news">新闻</option>
            <option value="other">其他</option>
          </Select>
          <Select
            aria-label="任务排序"
            value={sort}
            onChange={(event) => setSort(event.target.value as TaskSort)}
            className="h-7 text-[12px]"
          >
            <option value="name">按名称</option>
            <option value="next">按下次运行</option>
            <option value="last">按上次运行</option>
            <option value="status">按状态</option>
          </Select>
          <Select
            aria-label="表格密度"
            value={density}
            onChange={(event) => setDensity(event.target.value as Density)}
            className="h-7 text-[12px]"
          >
            <option value="comfortable">舒适密度</option>
            <option value="compact">紧凑密度</option>
          </Select>
          <details className="relative">
            <summary className="inline-flex h-7 cursor-pointer list-none items-center rounded-[var(--radius-sm)] border border-line bg-surface px-2.5 text-[12px] text-muted select-none hover:text-fg">
              列显示（{visibleColumns.size}/{OPTIONAL_COLUMNS.length}）
            </summary>
            <div className="absolute right-0 z-20 mt-1 w-44 space-y-1.5 rounded-[var(--radius-md)] border border-line bg-surface p-2.5 shadow-lg">
              {OPTIONAL_COLUMNS.map((column) => (
                <label
                  key={column.key}
                  className="flex cursor-pointer items-center gap-2 text-[12px] text-fg"
                >
                  <input
                    type="checkbox"
                    aria-label={`显示列：${column.label}`}
                    checked={visibleColumns.has(column.key)}
                    onChange={(event) => toggleColumn(column.key, event.target.checked)}
                  />
                  {column.label}
                </label>
              ))}
            </div>
          </details>
        </div>

        {selected.size > 0 && (
          <div className="flex flex-wrap items-center gap-2 border-b border-line-soft bg-primary/5 px-3 py-2 text-[12px]">
            <span className="text-fg">已选 {selected.size} 项</span>
            <Button
              variant="outline"
              size="sm"
              disabled={actions.bulk.isPending}
              onClick={() => void runBulk("enable", [...selected])}
            >
              启用
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={actions.bulk.isPending}
              onClick={() => void runBulk("disable", [...selected])}
            >
              停用
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={actions.bulk.isPending || !canBulkRun}
              title={canBulkRun ? "批量触发运行" : "所选任务里有停用或运行中的任务"}
              onClick={() => void runBulk("run", [...selected])}
            >
              立即运行
            </Button>
            <Button
              variant="ghost"
              size="sm"
              className="text-up"
              disabled={actions.bulk.isPending || anyRunningSelected}
              title={anyRunningSelected ? "运行中的任务不可删除" : "批量删除任务"}
              onClick={() => setPendingDelete(selectedTasks)}
            >
              删除
            </Button>
            <Button
              variant="ghost"
              size="sm"
              className="ml-auto"
              onClick={() => setSelected(new Set())}
            >
              清空选择
            </Button>
          </div>
        )}

        {pendingDelete && (
          <div className="border-b border-up/40 bg-up/5 px-3 py-2.5">
            <p className="text-[12.5px] text-fg">
              删除后运行历史会一并清除，且不可恢复。若只是想停掉调度，把任务停用即可。
            </p>
            <p className="mt-1 text-[11.5px] text-muted">
              将删除 {pendingDelete.length} 个任务：
              <span className="font-mono text-fg">
                {pendingDelete.map((task) => `#${task.id} ${task.name}`).join("、")}
              </span>
            </p>
            <div className="mt-2 flex items-center gap-2">
              <Button
                variant="danger"
                size="sm"
                disabled={actions.bulk.isPending}
                onClick={() => void runBulk("delete", pendingDelete.map((task) => task.id))}
              >
                确认删除
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setPendingDelete(null)}
              >
                取消
              </Button>
            </div>
          </div>
        )}

        <div className="overflow-x-auto">
          <table
            className={`w-full border-collapse ${density === "compact" ? "text-[12px]" : "text-[12.5px]"} ${visibleColumns.size === OPTIONAL_COLUMNS.length ? "min-w-[1120px]" : "min-w-[760px]"}`}
          >
            <thead>
              <tr className="border-b border-line text-[11px] text-faint">
                <th className={`${headPad} text-left font-medium`}>
                  <input
                    type="checkbox"
                    aria-label="选择全部任务"
                    checked={allVisibleSelected}
                    disabled={visibleIds.length === 0}
                    onChange={(event) => toggleAllVisible(event.target.checked)}
                  />
                </th>
                <th className={`${headPad} text-left font-medium`} aria-label="启用状态" />
                <th className={`${headPad} text-left font-medium whitespace-nowrap`}>任务</th>
                {visibleColumns.has("dataset") && (
                  <th className={`${headPad} text-left font-medium whitespace-nowrap`}>
                    数据集 / 方法
                  </th>
                )}
                {visibleColumns.has("schedule") && (
                  <th className={`${headPad} text-left font-medium whitespace-nowrap`}>调度</th>
                )}
                {visibleColumns.has("lastRun") && (
                  <th className={`${headPad} text-left font-medium whitespace-nowrap`}>最近运行</th>
                )}
                {visibleColumns.has("nextRun") && (
                  <th className={`${headPad} text-left font-medium whitespace-nowrap`}>下次运行</th>
                )}
                {visibleColumns.has("lastRunAt") && (
                  <th className={`${headPad} text-left font-medium whitespace-nowrap`}>上次运行</th>
                )}
                <th className={`${headPad} text-left font-medium whitespace-nowrap`}>操作</th>
              </tr>
            </thead>
            <tbody>
              {loading &&
                Array.from({ length: 3 }).map((_, index) => (
                  <tr key={index} className="border-b border-line-soft/60">
                    <td colSpan={columnCount} className={cellPad}>
                      <Skeleton className="h-6 w-full" />
                    </td>
                  </tr>
                ))}
              {!loading &&
                filtered.map((task) => {
                  const lastRun = task.last_run;
                  return (
                    <tr key={task.id} className="border-b border-line-soft/60 align-top">
                      <td className={cellPad}>
                        <input
                          type="checkbox"
                          aria-label={`选择任务 ${task.name}`}
                          checked={selected.has(task.id)}
                          onChange={(event) => toggleSelected(task.id, event.target.checked)}
                        />
                      </td>
                      <td className={cellPad}>
                        <StatusSwitch
                          checked={task.enabled}
                          aria-label={`启用 ${task.name}`}
                          disabled={actions.toggle.isPending}
                          onCheckedChange={(enabled) =>
                            actions.toggle.mutate(
                              { id: task.id, enabled },
                              {
                                onSuccess: () =>
                                  notify(enabled ? "已启用任务" : "已停用任务", "ok"),
                                onError: (caught) => notify(errorText(caught), "err"),
                              },
                            )
                          }
                        />
                      </td>
                      <td className={cellPad}>
                        <p className="flex flex-wrap items-center gap-1.5">
                          <span className="font-mono text-[11px] text-faint">#{task.id}</span>
                          <span className="text-fg">{task.name}</span>
                          {task.running && <Badge tone="run">运行中</Badge>}
                          {!task.enabled && <Badge>已停用</Badge>}
                          {task.schedule_valid === false && <Badge tone="err">调度无效</Badge>}
                        </p>
                        <p className="mt-0.5 font-mono text-[11px] text-faint">
                          {task.mode} · 分片 {task.shard_size} · 并发 {task.concurrency} · 端口{" "}
                          {task.port}
                        </p>
                      </td>
                      {visibleColumns.has("dataset") && (
                        <td className={cellPad}>
                          <p className="text-muted">{task.dataset}</p>
                          <p className="font-mono text-[11px] text-faint">{task.method}</p>
                        </td>
                      )}
                      {visibleColumns.has("schedule") && (
                        <td className={`${cellPad} text-muted`}>{scheduleLabel(task)}</td>
                      )}
                      {visibleColumns.has("lastRun") && (
                      <td className={cellPad}>
                        <button
                          type="button"
                          className="text-left hover:underline"
                          onClick={() => onOpenTaskRuns(task.id)}
                          title="查看该任务的运行记录"
                        >
                          {lastRun ? (
                            <>
                              <span className="flex items-center gap-1.5">
                                <StatusDot phase={runPhase(lastRun)} />
                                <span className="text-[12px] text-fg">
                                  {statusLabel(lastRun.status as import("@/lib/types").RunStatus)}
                                </span>
                                <span className="font-mono text-[11px] text-muted">
                                  {formatCount(lastRun.rows)} 行
                                </span>
                              </span>
                              <span className="mt-0.5 block font-mono text-[11px] text-faint">
                                {formatDateTime(lastRun.started_at)} · {formatDuration(lastRun.duration_ms)}
                              </span>
                              {lastRun.error && (
                                <span
                                  className="mt-0.5 block max-w-[200px] truncate text-[11px] text-up"
                                  title={lastRun.error}
                                >
                                  {humanizeError(lastRun.error).summary}
                                </span>
                              )}
                            </>
                          ) : (
                            <span className="text-[11.5px] text-faint">
                              {task.last_run_at ? formatDateTime(task.last_run_at) : "还没有运行"}
                            </span>
                          )}
                        </button>
                        {lastRun && lastRun.status === "running" && (lastRun.total_shards ?? 0) > 0 && (
                          <div className="mt-1 w-28">
                            <ProgressBar
                              value={lastRun.pages}
                              max={lastRun.total_shards ?? null}
                            />
                          </div>
                        )}
                      </td>
                      )}
                      {visibleColumns.has("nextRun") && (
                      <td className={`${cellPad} font-mono text-[11.5px] text-muted`}>
                        {!task.enabled ? (
                          <span className="text-faint">已停用</span>
                        ) : task.schedule_valid === false ? (
                          <span className="text-up">调度无效</span>
                        ) : task.schedule_kind === "manual" || !task.next_run_at ? (
                          "—"
                        ) : (
                          formatDateTime(task.next_run_at)
                        )}
                      </td>
                      )}
                      {visibleColumns.has("lastRunAt") && (
                        <td className={`${cellPad} font-mono text-[11.5px] text-muted`}>
                          {task.last_run_at ? formatDateTime(task.last_run_at) : "—"}
                        </td>
                      )}
                      <td className={cellPad}>
                        <div className="flex flex-wrap items-center gap-1">
                          <Button
                            variant="outline"
                            size="sm"
                            disabled={actions.runNow.isPending || !task.enabled || task.running}
                            title={
                              !task.enabled
                                ? "任务已停用"
                                : task.running
                                  ? "任务正在运行"
                                  : "立即运行一次"
                            }
                            onClick={() => runOne(task)}
                          >
                            立即运行
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            disabled={task.running}
                            title={task.running ? "运行中不可编辑" : "编辑任务"}
                            onClick={() => onEdit(task)}
                          >
                            编辑
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            title="复制为新任务"
                            onClick={() => onClone(task)}
                          >
                            复制
                          </Button>
                          <Button
                            variant="ghost"
                            size="sm"
                            className="text-up"
                            disabled={task.running}
                            title={task.running ? "运行中不可删除" : "删除任务"}
                            onClick={() => setPendingDelete([task])}
                          >
                            删除
                          </Button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              {!loading && tasks.length === 0 && (
                <tr>
                  <td colSpan={columnCount} className="px-3.5 py-8 text-center text-[12.5px] text-muted">
                    还没有任务。点「新建任务」或「从模板新建」定义第一个采集。
                  </td>
                </tr>
              )}
              {!loading && tasks.length > 0 && filtered.length === 0 && (
                <tr>
                  <td colSpan={columnCount} className="px-3.5 py-8 text-center text-[12.5px] text-muted">
                    没有符合筛选条件的任务。
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </Panel>
    </div>
  );
}
