import { useQueryClient } from "@tanstack/react-query";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { StatusDot, type PipelinePhase } from "@/components/status";
import { Num } from "@/components/num";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useOverview } from "@/api/collect";
import { statusLabel } from "@/api/collect";
import { formatClock, formatDuration } from "@/lib/format";
import type { RunStatus } from "@/lib/types";

// 驾驶舱：先回答"底座里有什么、管线还转不转"，再给明细。
// 数字墙只让"运行中"用强调色，其余退到线与灰阶后面。

const GROUPS: { label: string; items: { key: string; label: string; unit: string }[] }[] = [
  {
    label: "行情",
    items: [
      { key: "storage.klines", label: "K 线", unit: "行" },
      { key: "storage.quotes", label: "快照", unit: "行" },
      { key: "storage.minutes", label: "分时", unit: "行" },
      { key: "storage.ticks", label: "逐笔", unit: "行" },
    ],
  },
  {
    label: "基本面",
    items: [
      { key: "storage.f10", label: "F10", unit: "份" },
      { key: "storage.financials", label: "财务快照", unit: "行" },
      { key: "storage.capital_changes", label: "股本变迁", unit: "行" },
      { key: "storage.financial_reports", label: "专业财报", unit: "行" },
    ],
  },
  {
    label: "内容与原始",
    items: [
      { key: "news.articles", label: "新闻", unit: "条" },
      { key: "news.bodies", label: "新闻正文", unit: "篇" },
      { key: "news.channels", label: "新闻渠道", unit: "个" },
      { key: "storage.payloads", label: "原始载荷", unit: "条" },
    ],
  },
];

function read(source: Record<string, unknown>, path: string): number {
  return path.split(".").reduce<unknown>((value, key) => {
    if (value && typeof value === "object") return (value as Record<string, unknown>)[key];
    return undefined;
  }, source) as number;
}

function runPhase(status: RunStatus): PipelinePhase {
  if (status === "running") return "persisting";
  if (status === "success") return "ok";
  if (status === "failed") return "failed";
  return "cancelled";
}

export function OverviewView() {
  const overview = useOverview();
  const client = useQueryClient();
  const data = overview.data;

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="01 / 驾驶舱"
        title="底座状态"
        note="计数每 30 秒统计一次，面板标注了实际测量时间；运行记录 10 秒刷新，有运行中任务时收紧。"
        actions={
          <Button variant="ghost" size="sm" onClick={() => void client.invalidateQueries({ queryKey: ["overview"] })}>
            刷新
          </Button>
        }
      />

      <ErrorLine error={overview.isError ? overview.error : null} />

      <Panel
        title="数据水位"
        hint={
          data
            ? `计数于 ${formatClock(data.counted_at)}（30 秒缓存）· 变更序列 ${data.changes.latest_seq}`
            : undefined
        }
        bodyClassName="p-0"
      >
        <div className="grid grid-cols-3 divide-x divide-line-soft max-xl:grid-cols-1 max-xl:divide-x-0 max-xl:divide-y">
          {GROUPS.map((group) => (
            <div key={group.label} className="p-3.5">
              <p className="mb-2 font-mono text-[11px] tracking-[0.14em] text-faint uppercase">{group.label}</p>
              <div className="grid grid-cols-2 gap-x-4 gap-y-2.5">
                {group.items.map((item) => (
                  <div key={item.key}>
                    <p className="text-[11.5px] text-muted">{item.label}</p>
                    <p className="flex items-baseline gap-1">
                      <Num
                        value={data ? read(data as unknown as Record<string, unknown>, item.key) : undefined}
                        className="text-[19px] leading-tight text-fg"
                      />
                      <span className="text-[11px] text-faint">{item.unit}</span>
                    </p>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      </Panel>

      <div className="grid grid-cols-[1.35fr_1fr] gap-4 max-xl:grid-cols-1">
        <Panel title="最近运行" hint="10 秒刷新；有运行中任务时收紧到 2 秒" bodyClassName="p-0">
          <div className="divide-y divide-line-soft/60">
            {(data?.runs ?? []).map((run) => (
              <div key={run.id} className="flex items-center gap-3 px-3.5 py-2 text-[12.5px]">
                <StatusDot phase={runPhase(run.status)} />
                <span className="font-mono text-faint">#{run.id}</span>
                <span className="text-muted">任务 {run.task_id}</span>
                <Badge tone={run.status === "failed" ? "err" : run.status === "running" ? "run" : "default"}>
                  {statusLabel(run.status)}
                </Badge>
                <span className="ml-auto font-mono tabular-nums text-fg">{run.rows.toLocaleString()}</span>
                <span className="w-16 text-right font-mono text-[11.5px] text-muted">
                  {formatDuration(run.duration_ms)}
                </span>
                <span className="w-16 text-right font-mono text-[11.5px] text-faint">
                  {formatClock(run.started_at)}
                </span>
              </div>
            ))}
            {data && data.runs.length === 0 && (
              <p className="px-3.5 py-6 text-center text-[12.5px] text-muted">
                还没有运行记录。去「采集」建一个任务并点「立即运行」。
              </p>
            )}
          </div>
        </Panel>

        <div className="space-y-4">
          <Panel title="任务与调度" bodyClassName="p-3.5">
            <div className="flex items-baseline gap-2">
              <Num value={data?.tasks.enabled} className="text-[22px] text-primary" />
              <span className="text-[12px] text-muted">/ {data?.tasks.total ?? "—"} 个任务启用</span>
            </div>
            <p className="mt-1 text-[11.5px] text-faint">停用的任务不参与调度，仍可手动运行。</p>
          </Panel>

          <Panel title="失败待处理" hint="近期运行中" bodyClassName="p-0">
            {(() => {
              const failed = (data?.runs ?? []).filter((run) => run.status === "failed");
              if (!failed.length) {
                return <p className="px-3.5 py-5 text-[12.5px] text-muted">近期没有失败运行。</p>;
              }
              return (
                <div className="divide-y divide-line-soft/60">
                  {failed.map((run) => (
                    <div key={run.id} className="px-3.5 py-2">
                      <p className="flex items-center gap-2 text-[12px]">
                        <StatusDot phase="failed" />
                        任务 {run.task_id} · 运行 #{run.id}
                        <span className="ml-auto font-mono text-[11px] text-faint">{formatClock(run.started_at)}</span>
                      </p>
                      <p className="mt-0.5 line-clamp-2 font-mono text-[11px] text-up">{run.error ?? "无错误信息"}</p>
                    </div>
                  ))}
                </div>
              );
            })()}
          </Panel>
        </div>
      </div>

      <Panel title="审计摘要" hint="最近 10 条" bodyClassName="p-0">
        <div className="divide-y divide-line-soft/60">
          {(data?.audit ?? []).map((entry) => (
            <div key={entry.id} className="flex items-center gap-3 px-3.5 py-1.5 text-[12px]">
              <span className="w-16 shrink-0 font-mono text-[11px] text-faint">{formatClock(entry.ts)}</span>
              <span className="font-mono text-primary">{entry.action}</span>
              <span className="truncate text-muted">{entry.target}</span>
              <span className="ml-auto shrink-0 text-[11px] text-faint">{entry.actor}</span>
            </div>
          ))}
          {data && data.audit.length === 0 && (
            <p className="px-3.5 py-5 text-center text-[12.5px] text-muted">还没有审计记录。</p>
          )}
        </div>
      </Panel>
    </div>
  );
}
