// 采集链：一条母线贯穿四个站点，流动只发生在当前段。
// 整条线全动是装饰，只有一段动才是读数。
// 段推进只看 pages / rows 这类只增不减的字段，2 秒轮询下不会来回跳。

import { Fragment } from "react";
import { cn } from "@/components/ui/utils";
import { Panel } from "@/components/panel";
import { formatBytes, formatClock, formatCount, formatDuration } from "@/lib/format";
import { humanizeError } from "@/lib/humanize";
import { statusLabel } from "@/api/collect";
import type { RunSummary, Task } from "@/lib/types";

type StationState = "done" | "active" | "waiting" | "failed" | "cancelled" | "paused";

const STATIONS = [
  { key: "plan", label: "分片" },
  { key: "fetch", label: "抓取" },
  { key: "store", label: "入库" },
  { key: "read", label: "可查" },
] as const;

function progressIndex(run: RunSummary): number {
  if (run.rows > 0) return 2;
  if (run.pages > 0) return 1;
  return 0;
}

function stationStates(run: RunSummary): StationState[] {
  const at = progressIndex(run);
  return STATIONS.map((_, index) => {
    if (run.status === "success") return "done";
    if (index < at) return "done";
    if (index > at) return "waiting";
    if (run.status === "failed") return "failed";
    if (run.status === "cancelled") return "cancelled";
    if (run.status === "paused") return "paused";
    return "active";
  });
}

type RailState = "done" | "flowing" | "waiting" | "failed" | "cancelled" | "paused";

function railState(from: StationState, to: StationState): RailState {
  if (to === "active") return "flowing";
  if (to === "failed") return "failed";
  if (to === "cancelled") return "cancelled";
  if (to === "paused") return "paused";
  if (from === "done" && to === "done") return "done";
  return "waiting";
}

const DOT_STYLE: Record<StationState, string> = {
  done: "bg-muted",
  active: "status-pulse bg-primary",
  waiting: "bg-panel border border-faint/60",
  failed: "bg-up",
  cancelled: "bg-panel border border-faint/40",
  paused: "bg-primary/60",
};

const LABEL_STYLE: Record<StationState, string> = {
  done: "text-muted",
  active: "text-primary",
  waiting: "text-faint",
  failed: "text-up",
  cancelled: "text-faint",
  paused: "text-primary/80",
};

function Station({ label, state }: { label: string; state: StationState }) {
  return (
    <div className="relative h-[9px] w-[54px] shrink-0">
      <span
        className={cn(
          "absolute top-0 left-1/2 box-border h-[9px] w-[9px] -translate-x-1/2",
          DOT_STYLE[state],
        )}
      />
      <span
        className={cn(
          "absolute top-[15px] left-1/2 -translate-x-1/2 text-[11px] leading-none whitespace-nowrap",
          LABEL_STYLE[state],
        )}
      >
        {label}
      </span>
    </div>
  );
}

// 整条母线一直在流：通道是常驻的，不是历史轨迹。
// 状态靠亮度/厚度/速度区分，不靠"动或不动"——只有失败和取消会真停。
function Rail({ state, flows }: { state: RailState; flows: number }) {
  if (state === "failed") {
    return (
      <div className="min-w-6 flex-1">
        <div className="h-0.5 bg-up/70" />
      </div>
    );
  }
  if (state === "cancelled") {
    return (
      <div className="min-w-6 flex-1">
        <div className="border-t border-dashed border-faint/60" />
      </div>
    );
  }
  if (state === "paused") {
    return (
      <div className="min-w-6 flex-1">
        <div className="border-t border-dashed border-primary/50" />
      </div>
    );
  }

  const tone = state === "flowing" ? "rail-live" : state === "done" ? "rail-done" : "rail-wait";
  const lines = state === "flowing" ? flows : 1;

  return (
    <div className={cn("min-w-6 flex-1", tone)}>
      <div className="flex flex-col gap-[3px]">
        {Array.from({ length: lines }).map((_, index) => (
          <span
            key={index}
            className="rail-flow h-px"
            style={{ animationDelay: `${-0.28 * index}s` }}
          />
        ))}
      </div>
    </div>
  );
}

function RailBody({ states, flows }: { states: StationState[]; flows: number }) {
  return (
    <div className="flex items-center">
      {STATIONS.map((station, index) => (
        <Fragment key={station.key}>
          {index > 0 && <Rail state={railState(states[index - 1], states[index])} flows={flows} />}
          <Station label={station.label} state={states[index]} />
        </Fragment>
      ))}
    </div>
  );
}

export function PipelineRail({ runs, tasks }: { runs: RunSummary[]; tasks: Task[] }) {
  const run = runs.find((item) => item.status === "running") ?? runs[0];

  if (!run) {
    return (
      <Panel title="采集链" hint="还没有运行记录">
        <RailBody states={STATIONS.map(() => "waiting")} flows={1} />
        <p className="mt-4 text-[12px] text-muted">
          触发一次任务后，这里会显示数据从分片到可查的路径。
        </p>
      </Panel>
    );
  }

  const task = tasks.find((item) => item.id === run.task_id);
  const states = stationStates(run);
  const live = run.status === "running";
  const concurrency = Math.max(task?.concurrency ?? 1, 1);
  const total = run.total_shards ?? 0;
  const elapsed = live
    ? Date.now() - new Date(run.started_at).getTime()
    : run.duration_ms;

  return (
    <Panel
      title="采集链"
      hint={live ? `运行 #${run.id} 进行中` : `最近一次运行 #${run.id} · ${statusLabel(run.status)}`}
    >
      <div className="flex flex-wrap items-baseline gap-x-2.5 gap-y-1 text-[12px]">
        <span className="font-mono text-[11.5px] text-faint">#{run.id}</span>
        <span className="text-fg">{task?.name ?? `任务 ${run.task_id}`}</span>
        <span className="font-mono text-[11px] text-faint">
          {task ? `${task.dataset} · ${task.method}` : run.mode}
        </span>
        {concurrency > 1 && (
          <span className="font-mono text-[11px] text-faint">并发 {concurrency}</span>
        )}
        <span className={cn("ml-auto text-[11.5px]", live ? "text-primary" : "text-muted")}>
          {live ? `${STATIONS[progressIndex(run)].label}中` : statusLabel(run.status)}
        </span>
      </div>

      <div className="mt-3">
        <RailBody states={states} flows={concurrency} />
      </div>

      <div className="mt-4 flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-line-soft pt-2 font-mono text-[11.5px] text-muted">
        <span className="text-fg">
          {formatCount(run.pages)}
          {total > 0 && <span className="text-faint"> / {formatCount(total)}</span>} 分片
        </span>
        <span>{formatCount(run.rows)} 行</span>
        <span>{formatBytes(run.bytes)}</span>
        <span className="text-faint">
          {live ? "已运行" : "耗时"} {formatDuration(elapsed)}
        </span>
        <span className="ml-auto text-faint">开始 {formatClock(run.started_at)}</span>
      </div>

      {run.error && (
        <p className="mt-1.5 text-[11px] text-up" title={run.error}>
          {humanizeError(run.error).summary}
        </p>
      )}
    </Panel>
  );
}
