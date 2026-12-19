import { useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/badge";
import { notify } from "@/components/toast";
import { usePrune, useRetention } from "@/api/platform";
import { errorText } from "@/lib/errors";
import { formatCount } from "@/lib/format";
import type { RetentionPolicy, RetentionReport } from "@/lib/types";

const POLICY_FIELDS: { key: keyof RetentionPolicy; label: string; unit: "天" | "条"; hint?: string }[] = [
  { key: "raw_days", label: "原始载荷", unit: "天" },
  { key: "snapshot_days", label: "行情快照", unit: "天" },
  { key: "news_days", label: "新闻（列表与正文共用）", unit: "天", hint: "列表与正文共用同一个窗口" },
  { key: "audit_days", label: "审计", unit: "天" },
  { key: "change_keep", label: "变更保留", unit: "条" },
  { key: "ticks_days", label: "逐笔成交（全部）", unit: "天" },
  { key: "ticks_days_watch", label: "逐笔成交（自选）", unit: "天" },
  { key: "minutes_days", label: "分时", unit: "天" },
  { key: "klines_days", label: "K 线", unit: "天" },
];

const REPORT_FIELDS: { key: keyof RetentionReport; label: string }[] = [
  { key: "payloads", label: "原始载荷" },
  { key: "snapshots", label: "行情快照" },
  { key: "news_articles", label: "新闻列表" },
  { key: "news_bodies", label: "新闻正文" },
  { key: "audit", label: "审计" },
  { key: "changes", label: "变更" },
  { key: "ticks", label: "逐笔成交" },
  { key: "minutes", label: "分时" },
  { key: "klines", label: "K 线" },
  { key: "task_rows", label: "任务级清理" },
];

function policyValue(value: number | undefined, unit: string): string {
  if (value === undefined) return "—";
  if (value < 0) return "永久";
  return `${formatCount(value)} ${unit}`;
}

export function RetentionTab() {
  const retention = useRetention();
  const prune = usePrune();
  const [confirming, setConfirming] = useState(false);
  const [report, setReport] = useState<RetentionReport | null>(null);
  const policy = retention.data;

  const runPrune = async () => {
    try {
      const result = await prune.mutateAsync();
      setReport(result.report);
      setConfirming(false);
      notify("已按策略清理", "ok");
    } catch (error) {
      notify(errorText(error), "err");
    }
  };

  return (
    <div className="space-y-4">
      <Panel
        title="保留策略"
        hint="只读，来自设置表"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                window.location.hash = "/settings";
              }}
            >
              去设置页修改
            </Button>
            <Button
              variant="outline"
              size="sm"
              disabled={prune.isPending || retention.isLoading}
              onClick={() => setConfirming(true)}
            >
              立即清理
            </Button>
          </div>
        }
      >
        <ErrorLine error={retention.isError ? retention.error : null} />
        {retention.isLoading && (
          <div className="space-y-2">
            <Skeleton className="h-5 w-full" />
            <Skeleton className="h-5 w-full" />
            <Skeleton className="h-5 w-full" />
          </div>
        )}
        {policy && (
          <div className="space-y-1">
            {POLICY_FIELDS.map((field) => (
              <div
                key={field.key}
                className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 pb-1"
              >
                <span className="min-w-0 text-[12px] text-muted">
                  {field.label}
                  {field.hint && (
                    <span className="ml-1.5 text-[10.5px] text-faint">（{field.hint}）</span>
                  )}
                </span>
                <span className="shrink-0 font-mono text-[12.5px] whitespace-nowrap text-fg">
                  {policyValue(policy[field.key], field.unit)}
                </span>
              </div>
            ))}
          </div>
        )}
        <p className="mt-2 text-[11.5px] text-faint">
          清理会删除超出保留期的原始载荷、快照、新闻/审计/明细等数据，随后做一次增量 vacuum；-1
          表示永久保留。设置了“保留天数”的任务还会清理其运行最近写入且超期的数据，逐笔自选代码仍按更长的全局保护窗口保留。
        </p>
      </Panel>

      {confirming && (
        <Panel title="确认立即清理" className="border-primary/40">
          <p className="text-[12.5px] text-fg">
            将按当前保留策略删除过期数据，操作不可恢复。正在运行的采集不受影响，但已删除的历史不会回来。
          </p>
          <div className="mt-2 flex items-center gap-2">
            <Button
              variant="danger"
              size="sm"
              disabled={prune.isPending}
              onClick={() => void runPrune()}
            >
              {prune.isPending ? "清理中…" : "确认清理"}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={prune.isPending}
              onClick={() => setConfirming(false)}
            >
              取消
            </Button>
          </div>
        </Panel>
      )}

      {report && (
        <Panel title="清理报告" hint={report.vacuumed ? "已执行增量 vacuum" : "未执行 vacuum"}>
          <div className="grid grid-cols-3 gap-2 max-lg:grid-cols-1">
            {REPORT_FIELDS.map((field) => (
              <div
                key={field.key}
                className="flex items-baseline justify-between gap-3 rounded-[3px] border border-line-soft px-2.5 py-1.5"
              >
                <span className="text-[11.5px] text-muted">{field.label}</span>
                <span className="font-mono text-[12px] text-fg">
                  {formatCount(report[field.key] as number)} 行
                </span>
              </div>
            ))}
          </div>
          <p className="mt-2 text-[11px] text-faint">
            {report.auto_vacuum
              ? "数据库已开启 auto_vacuum，增量 vacuum 可回收已删除页。"
              : "数据库未开启 auto_vacuum，增量 vacuum 不会缩小文件；必要时请在运维页做一次性 vacuum/备份。"}
          </p>
        </Panel>
      )}
    </div>
  );
}
