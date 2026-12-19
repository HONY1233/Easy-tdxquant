import { useState } from "react";
import { useSearchParams } from "react-router";
import { PageHeader, ErrorLine } from "@/components/panel";
import { TaskDrawer } from "@/components/task-drawer";
import { Button } from "@/components/ui/button";
import { notify } from "@/components/toast";
import { TasksTab } from "@/components/collect/tasks-tab";
import { RunsTab } from "@/components/collect/runs-tab";
import { HealthTab } from "@/components/collect/health-tab";
import { RetentionTab } from "@/components/collect/retention-tab";
import { useTaskActions, useTasks, type TaskInput } from "@/api/collect";
import { cloneSeed, type TaskSeed } from "@/lib/collect";
import { errorText } from "@/lib/errors";
import type { Task } from "@/lib/types";

// 采集工作台：任务、运行、数据状态、保留四个 Tab。
// 所有写操作都对应一个真实端点，运行中的任务禁止编辑/删除（后端 409，界面先行禁用）。

const TABS = [
  { id: "tasks", label: "任务" },
  { id: "runs", label: "运行" },
  { id: "health", label: "数据状态" },
  { id: "retention", label: "保留" },
] as const;

type CollectTab = (typeof TABS)[number]["id"];

function normalizeTab(value: string | null): CollectTab {
  return TABS.some((tab) => tab.id === value) ? (value as CollectTab) : "tasks";
}

export function CollectView() {
  const [params, setParams] = useSearchParams();
  const tasks = useTasks(true);
  const actions = useTaskActions();
  const [editing, setEditing] = useState<Task | null>(null);
  const [seed, setSeed] = useState<TaskSeed | null>(null);
  const [formOpen, setFormOpen] = useState(false);

  const tab = normalizeTab(params.get("tab"));
  const runParam = params.get("run");
  const detailRunId = runParam && /^\d+$/.test(runParam) ? Number(runParam) : null;
  const taskParam = params.get("task");
  const taskFilter = taskParam && /^\d+$/.test(taskParam) ? Number(taskParam) : "";

  const updateParams = (mutate: (next: URLSearchParams) => void) => {
    const next = new URLSearchParams(params);
    mutate(next);
    setParams(next);
  };

  const setTab = (next: CollectTab) => {
    updateParams((search) => {
      search.set("tab", next);
      if (next !== "runs") {
        search.delete("run");
        search.delete("task");
      }
    });
  };

  const setTaskFilter = (taskId: number | "") => {
    updateParams((search) => {
      if (taskId === "") search.delete("task");
      else search.set("task", String(taskId));
      search.delete("run");
    });
  };

  const openRun = (runId: number) => {
    updateParams((search) => {
      search.set("tab", "runs");
      search.set("run", String(runId));
    });
  };

  const closeRun = () => {
    updateParams((search) => {
      search.delete("run");
    });
  };

  const openTaskRuns = (taskId: number) => {
    updateParams((search) => {
      search.set("tab", "runs");
      search.set("task", String(taskId));
      search.delete("run");
    });
  };

  const openCreate = (nextSeed?: TaskSeed | null) => {
    setEditing(null);
    setSeed(nextSeed ?? null);
    setFormOpen(true);
  };

  const openEdit = (task: Task) => {
    setEditing(task);
    setSeed(null);
    setFormOpen(true);
  };

  const openClone = (task: Task) => {
    setEditing(null);
    setSeed(cloneSeed(task));
    setFormOpen(true);
  };

  const closeForm = () => {
    setFormOpen(false);
    setEditing(null);
    setSeed(null);
  };

  const runTask = (task: Task) => {
    actions.runNow.mutate(task.id, {
      onSuccess: (result) => notify(`已触发运行 #${result.run_id}`, "ok"),
      onError: (error) => notify(errorText(error), "err"),
    });
  };

  const submitTask = async (input: TaskInput, runAfter: boolean) => {
    try {
      if (editing) {
        await actions.update.mutateAsync({ id: editing.id, input });
        notify("已保存任务", "ok");
        closeForm();
        return;
      }
      const { id } = await actions.create.mutateAsync(input);
      closeForm();
      if (!runAfter) {
        notify(`已创建任务 #${id}`, "ok");
        return;
      }
      try {
        const result = await actions.runNow.mutateAsync(id);
        notify(`已创建任务 #${id} 并触发运行 #${result.run_id}`, "ok");
      } catch (runError) {
        notify(`任务 #${id} 已创建，但触发运行失败：${errorText(runError)}`, "err");
      }
    } catch (error) {
      notify(errorText(error), "err");
      // 抛回抽屉，让字段级错误显示在表单内。
      throw error;
    }
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="02 / 采集"
        title="采集工作台"
        note="任务定义抓什么、怎么抓；运行与数据状态显示每一批写了多少行、数据是否还新鲜。"
        actions={
          <Button size="sm" onClick={() => openCreate(null)}>
            新建任务
          </Button>
        }
      />

      <div
        role="tablist"
        aria-label="采集工作台分区"
        className="flex flex-wrap items-center gap-1 border-b border-line-soft"
      >
        {TABS.map((item) => (
          <button
            key={item.id}
            type="button"
            role="tab"
            id={`collect-tab-${item.id}`}
            aria-selected={tab === item.id}
            aria-controls={`collect-panel-${item.id}`}
            onClick={() => setTab(item.id)}
            className={`-mb-px border-b-2 px-3 py-2 text-[12.5px] transition-colors ${
              tab === item.id
                ? "border-primary text-fg"
                : "border-transparent text-muted hover:text-fg"
            }`}
          >
            {item.label}
          </button>
        ))}
      </div>

      <div
        role="tabpanel"
        id={`collect-panel-${tab}`}
        aria-labelledby={`collect-tab-${tab}`}
      >
        {tab === "tasks" && (
          <>
            <ErrorLine error={tasks.isError ? tasks.error : null} />
            <TasksTab
              tasks={tasks.data ?? []}
              loading={tasks.isLoading}
              error={null}
              onCreate={openCreate}
              onEdit={openEdit}
              onClone={openClone}
              onOpenTaskRuns={openTaskRuns}
            />
          </>
        )}
        {tab === "runs" && (
          <RunsTab
            tasks={tasks.data ?? []}
            taskFilter={taskFilter}
            onTaskFilterChange={setTaskFilter}
            detailRunId={detailRunId}
            onOpenRun={openRun}
            onCloseRun={closeRun}
            onEditTask={openEdit}
            onOpenHealth={() => setTab("health")}
            onOpenData={() => {
              window.location.hash = "/data";
            }}
          />
        )}
        {tab === "health" && (
          <HealthTab
            tasks={tasks.data ?? []}
            onRunTask={runTask}
            onGoTasks={() => setTab("tasks")}
            onOpenData={() => {
              window.location.hash = "/data";
            }}
          />
        )}
        {tab === "retention" && <RetentionTab />}
      </div>

      {formOpen && (
        <TaskDrawer
          key={editing?.id ?? (seed ? `seed-${seed.name ?? "new"}` : "new")}
          task={editing}
          seed={seed}
          pending={actions.create.isPending || actions.update.isPending || actions.runNow.isPending}
          onClose={closeForm}
          onSubmit={submitTask}
        />
      )}
    </div>
  );
}
