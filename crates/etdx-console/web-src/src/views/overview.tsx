// 首页：只回答"我现在好不好"。
//
// 先给一句状态，再给四个数字，最后是"接出是否通畅"和"最近采集了什么"。
// 明细（存储构成、审计、失败堆栈）都在高级页，首页不堆信息。
import { useState } from "react";
import { cn } from "@/components/ui/utils";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { GateStrip } from "@/components/gate-strip";
import { StatusDot, type PipelinePhase } from "@/components/status";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { notify } from "@/components/toast";
import { useHealth } from "@/api/session";
import { statusLabel, useOverview, useTasks } from "@/api/collect";
import { useEgress } from "@/api/egress";
import { usePresets, usePresetToggle } from "@/api/presets";
import { settingValue, useSettings } from "@/api/settings";
import { useCreateBackup } from "@/api/maintenance";
import { useWorkbenchGates } from "@/api/workbench";
import { formatBytes, formatCount } from "@/lib/format";

type Tone = "loading" | "idle" | "ok" | "warn" | "err";

const TONE: Record<Tone, { label: string; phase: PipelinePhase; badge: "default" | "ok" | "warn" | "err" | "run" }> = {
  loading: { label: "检查中", phase: "idle", badge: "default" },
  idle: { label: "未开始", phase: "idle", badge: "default" },
  ok: { label: "正常", phase: "ok", badge: "ok" },
  warn: { label: "部分暂停", phase: "persisting", badge: "warn" },
  err: { label: "需要处理", phase: "failed", badge: "err" },
};

const EGRESS_ROWS = [
  { key: "csv", name: "Excel / WPS 表格" },
  { key: "rest", name: "Python / 自己的程序" },
  { key: "stream", name: "本地变更推送" },
  { key: "mcp", name: "AI 助手" },
  { key: "quotes", name: "实时行情大屏" },
] as const;

/** 相对时间只用于"最近发生"，超过一天直接给天数。 */
function relativeTime(value: string | null | undefined): string {
  if (!value) return "—";
  const diff = Date.now() - new Date(value).getTime();
  if (Number.isNaN(diff)) return value;
  const minutes = Math.floor(diff / 60_000);
  if (minutes < 1) return "刚刚";
  if (minutes < 60) return `${minutes} 分钟前`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} 小时前`;
  return `${Math.floor(hours / 24)} 天前`;
}

function go(path: string) {
  window.location.hash = path;
}

function Stat({ label, value, hint }: { label: string; value: string; hint?: string }) {
  return (
    <div className="min-w-0 px-[18px] py-[15px]">
      <p className="text-[11px] tracking-[0.02em] text-faint">{label}</p>
      <p className="mt-1.5 font-display text-[27px] leading-[1.18] font-semibold tracking-[-0.02em] text-fg tabular-nums">
        {value}
      </p>
      {hint && <p className="mt-1 text-[10.5px] text-faint">{hint}</p>}
    </div>
  );
}

export function OverviewView() {
  const health = useHealth();
  const overview = useOverview();
  const tasks = useTasks(true);
  const presets = usePresets();
  const egress = useEgress();
  const settings = useSettings();
  const gates = useWorkbenchGates();
  const toggle = usePresetToggle();
  const backup = useCreateBackup();
  const [bulkBusy, setBulkBusy] = useState(false);

  const presetList = presets.data ?? [];
  const totalTasks = presetList.reduce((sum, preset) => sum + preset.task_count, 0);
  const paused = presetList.filter((preset) => preset.task_count > 0 && !preset.enabled);
  const anyEnabled = presetList.some((preset) => preset.enabled_count > 0);
  const failures = (overview.data?.runs ?? []).filter((run) => run.status === "failed");
  const dbBroken = health.data?.db?.writable === false;

  const loading = !presets.data || !health.data;
  const tone: Tone = loading
    ? "loading"
    : dbBroken || failures.length > 0
      ? "err"
      : totalTasks === 0
        ? "idle"
        : paused.length > 0
          ? "warn"
          : "ok";

  const market = presetList.find((preset) => preset.id === "market");
  const todayRows = presetList.reduce(
    (sum, preset) => sum + (preset.coverage?.rows_today ?? 0),
    0,
  );
  const issues = failures.length + (dbBroken ? 1 : 0);
  const latestAt = market?.coverage?.freshness_at ?? null;
  const symbols = market?.coverage?.symbols;

  const title =
    tone === "loading"
      ? "正在读取状态…"
      : tone === "idle"
        ? "还没有开始采集"
        : tone === "ok"
          ? "数据一切正常"
          : tone === "warn"
            ? `有 ${paused.length} 项采集停着`
            : `有 ${issues} 件事需要你处理`;
  const detail =
    tone === "loading"
      ? "正在检查采集任务、数据库和接出通道。"
      : tone === "idle"
        ? "去「采集」打开一个套餐，几分钟后这里就会显示覆盖情况。"
        : tone === "ok"
          ? `最新行情 ${relativeTime(latestAt)}入库，今天已新增 ${formatCount(todayRows)} 行。`
          : tone === "warn"
            ? "暂停期间不补历史，恢复后按水位自动补齐缺口。"
            : dbBroken
              ? "数据库当前不可写，新采集会全部失败；先检查磁盘空间和文件权限。"
              : "最近有采集失败，去「运维与日志」查看原因和下一步。";

  const primary =
    tone === "err"
      ? { label: "去处理", path: "/ops" }
      : tone === "idle"
        ? { label: "去采集", path: "/collect" }
        : { label: "把数据接到我的工具", path: "/egress" };

  const setAll = async (enabled: boolean) => {
    const targets = presetList.filter((preset) => preset.task_count > 0);
    setBulkBusy(true);
    try {
      for (const preset of targets) {
        await toggle.mutateAsync({ id: preset.id, enabled });
      }
      notify(enabled ? "已恢复全部采集" : "已暂停全部采集", "ok");
    } catch (error) {
      notify(String(error), "err");
    } finally {
      setBulkBusy(false);
    }
  };

  const busy = toggle.isPending || bulkBusy;
  const backupOff = settingValue(settings.data, "backup.enabled") !== true;
  const nameOf = (taskId: number) =>
    tasks.data?.find((task) => task.id === taskId)?.name ?? `任务 #${taskId}`;
  const running = (overview.data?.runs ?? []).filter((run) => run.status === "running").length;
  const egressChannels = Object.values(egress.data ?? {});
  const egressOn = egressChannels.filter((channel) => channel.enabled).length;
  const stampDate = latestAt ? latestAt.slice(5, 10).replace("-", " / ") : "-- / --";

  return (
    <div className="space-y-4">
      <PageHeader eyebrow="01 / 首页" title="今天的数据底座" note="先看状态，再决定要不要动手。" />

      <ErrorLine
        error={
          presets.isError
            ? presets.error
            : egress.isError
              ? egress.error
              : overview.isError
                ? overview.error
                : null
        }
      />

      <GateStrip
        gates={gates.data?.gates}
        loading={gates.isLoading}
        error={gates.isError ? gates.error : null}
      />

      <Panel bodyClassName="p-0">
        <div className="flex flex-wrap items-start gap-6 px-6 pt-[22px]">
          <div className="min-w-0 flex-[1_1_420px]">
            <div className="flex flex-wrap items-center gap-2">
              <StatusDot phase={TONE[tone].phase} />
              <Badge tone={TONE[tone].badge}>{TONE[tone].label}</Badge>
              <span className="font-mono text-[10px] tracking-[0.12em] text-faint uppercase">
                系统状态 · 调度器心跳
              </span>
            </div>
            <h2 className="mt-2.5 font-display text-[38px] leading-[1.14] font-semibold tracking-[-0.02em] text-fg max-md:text-[31px]">
              {title}
            </h2>
            <p className="mt-2 max-w-[68ch] text-[12.5px] leading-[1.75] text-muted">{detail}</p>
          </div>
          <div className="flex flex-none flex-col items-end gap-3 border-l border-line pl-5 max-sm:w-full max-sm:items-start max-sm:border-t max-sm:border-l-0 max-sm:pt-4 max-sm:pl-0">
            <div className="text-right max-sm:text-left">
              <div className="font-display text-[26px] leading-[1.1] tracking-[-0.02em] text-fg">
                {stampDate}
              </div>
              <div className="mt-1 font-mono text-[10px] tracking-[0.1em] text-faint uppercase">
                最新数据日
              </div>
            </div>
            <div className="flex flex-wrap items-center justify-end gap-2 max-sm:justify-start">
              <Button size="sm" variant="ghost" disabled={busy || totalTasks === 0} onClick={() => void setAll(!anyEnabled)}>
                {busy ? "处理中…" : anyEnabled ? "暂停全部采集" : "恢复全部采集"}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={backup.isPending}
                onClick={() => backup.mutate("")}
              >
                {backup.isPending ? "备份中…" : "立即备份"}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => go("/settings")}>
                自检修复
              </Button>
              <Button size="sm" onClick={() => go(primary.path)}>
                {primary.label}
              </Button>
            </div>
          </div>
        </div>

        <div className="mt-5 grid grid-cols-4 border-t border-line max-md:grid-cols-2">
          {[
            { label: "采集", value: `${running} 个运行中 · ${totalTasks} 项任务`, live: running > 0 },
            { label: "入库", value: `${formatCount(todayRows)} 行 · 今日` },
            { label: "接出", value: `${egressOn} / ${EGRESS_ROWS.length} 通道开启` },
            { label: "决策", value: "规则只读 · P0 规则" },
          ].map((step, index) => (
            <div
              key={step.label}
              className={cn(
                "relative border-r border-line px-6 py-3 last:border-r-0 max-md:border-b max-md:nth-[2n]:border-r-0",
                index === 0 && "border-t border-t-primary",
              )}
            >
              <div className="flex items-center gap-1.5 font-mono text-[10px] tracking-[0.12em] text-faint uppercase">
                {step.live && <StatusDot phase="persisting" />}
                {step.label}
              </div>
              <div className="mt-0.5 text-[12.5px] text-fg">{step.value}</div>
            </div>
          ))}
        </div>
      </Panel>

      <Panel bodyClassName="p-0">
        <div className="grid grid-cols-4 divide-x divide-line max-xl:grid-cols-2 max-xl:divide-y max-xl:divide-x-0">
          <Stat
            label="覆盖股票"
            value={typeof symbols === "number" ? formatCount(symbols) : "—"}
            hint="以已入库的 K 线为准"
          />
          <Stat
            label="K 线更新到"
            value={latestAt ? latestAt.slice(0, 10) : "—"}
            hint={latestAt ? relativeTime(latestAt) : "还没有成功采集"}
          />
          <Stat label="今日新增" value={formatCount(todayRows)} hint="所有套餐运行写入的行" />
          <Stat
            label="占用空间"
            value={
              health.data?.disk
                ? formatBytes(health.data.disk.total_bytes - health.data.disk.free_bytes)
                : "—"
            }
            hint={health.data?.disk ? `剩余 ${formatBytes(health.data.disk.free_bytes)}` : "当前平台不读取"}
          />
        </div>
      </Panel>

      <div className="grid grid-cols-2 gap-4 max-xl:grid-cols-1">
        <Panel
          title="接出状态"
          hint="接出永远是只读的"
          actions={
            <Button size="sm" variant="ghost" onClick={() => go("/egress")}>
              去接出
            </Button>
          }
          bodyClassName="p-0"
        >
          <div className="divide-y divide-line-soft/60">
            {EGRESS_ROWS.map((row) => {
              const channel = egress.data?.[row.key];
              const enabled = channel?.enabled ?? false;
              return (
                <div key={row.key} className="flex items-center gap-2.5 px-3.5 py-2.5 text-[12.5px]">
                  <span className="min-w-0 flex-1 truncate text-fg">{row.name}</span>
                  {typeof channel?.calls_7d === "number" && (
                    <span className="text-[11px] text-faint">近 7 天 {channel.calls_7d} 次</span>
                  )}
                  <Badge tone={enabled ? "ok" : "default"}>{enabled ? "已开启" : "已关闭"}</Badge>
                </div>
              );
            })}
          </div>
        </Panel>

        <Panel
          title="最近采集"
          hint="最近 3 次运行"
          actions={
            <Button size="sm" variant="ghost" onClick={() => go("/ops")}>
              看历史
            </Button>
          }
          bodyClassName="p-0"
        >
          <div className="divide-y divide-line-soft/60">
            {(overview.data?.runs ?? []).slice(0, 3).map((run) => (
              <div key={run.id} className="flex items-center gap-2.5 px-3.5 py-2.5 text-[12.5px]">
                <StatusDot phase={run.status === "failed" ? "failed" : run.status === "running" ? "persisting" : "ok"} />
                <span className="min-w-0 flex-1 truncate text-fg">{nameOf(run.task_id)}</span>
                <Badge tone={run.status === "failed" ? "err" : run.status === "running" ? "run" : "default"}>
                  {statusLabel(run.status)}
                </Badge>
                <span className="shrink-0 font-mono text-[11.5px] text-muted">{formatCount(run.rows)} 行</span>
                <span className="w-16 shrink-0 text-right text-[11px] text-faint">
                  {relativeTime(run.started_at)}
                </span>
              </div>
            ))}
            {overview.data && overview.data.runs.length === 0 && (
              <p className="px-3.5 py-6 text-center text-[12.5px] text-muted">
                还没有采集记录。去「采集」打开一个套餐。
              </p>
            )}
          </div>
        </Panel>
      </div>

      {backupOff && totalTasks > 0 && (
        <div className="flex flex-wrap items-center gap-2 border border-primary/30 bg-primary/5 px-3.5 py-2 text-[12px] text-muted">
          <span>自动备份还没开。数据库损坏时，只能从头再采一遍。</span>
          <button type="button" className="ml-auto text-primary hover:underline" onClick={() => go("/settings")}>
            去打开
          </button>
        </div>
      )}
    </div>
  );
}
