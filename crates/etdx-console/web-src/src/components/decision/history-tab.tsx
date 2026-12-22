import { useState } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useDecisionHistory } from "@/api/decision";
import { dataStatusLabel, formatCap, vetoTone } from "@/lib/decision";
import { GateBadge } from "@/components/decision/shared";
import { ReplayPanel } from "@/components/decision/replay-panel";

const LIMIT = 30;

export function HistoryTab({ onOpenDate }: { onOpenDate: (date: string) => void }) {
  const [draftFrom, setDraftFrom] = useState("");
  const [draftTo, setDraftTo] = useState("");
  const [applied, setApplied] = useState({ from: "", to: "" });
  const [localError, setLocalError] = useState<string | null>(null);

  const history = useDecisionHistory(
    {
      from: applied.from || undefined,
      to: applied.to || undefined,
      limit: LIMIT,
    },
    true,
  );

  const apply = (event: React.FormEvent) => {
    event.preventDefault();
    if (draftFrom && draftTo && draftFrom > draftTo) {
      setLocalError("开始日期不能晚于结束日期。");
      return;
    }
    setLocalError(null);
    setApplied({ from: draftFrom, to: draftTo });
  };

  const reset = () => {
    setDraftFrom("");
    setDraftTo("");
    setLocalError(null);
    setApplied({ from: "", to: "" });
  };

  const data = history.data;

  return (
    <div className="space-y-4">
      <Panel>
        <form onSubmit={apply} className="flex flex-wrap items-end gap-2">
          <div>
            <label htmlFor="decision-history-from" className="mb-1 block text-[11px] text-faint">
              开始日期
            </label>
            <Input
              id="decision-history-from"
              type="date"
              value={draftFrom}
              onChange={(event) => setDraftFrom(event.target.value)}
              className="w-[150px] font-mono"
            />
          </div>
          <div>
            <label htmlFor="decision-history-to" className="mb-1 block text-[11px] text-faint">
              结束日期
            </label>
            <Input
              id="decision-history-to"
              type="date"
              value={draftTo}
              onChange={(event) => setDraftTo(event.target.value)}
              className="w-[150px] font-mono"
            />
          </div>
          <Button type="submit" size="sm" disabled={history.isFetching}>
            {history.isFetching ? "查询中…" : "查询"}
          </Button>
          <Button type="button" size="sm" variant="ghost" onClick={reset}>
            重置
          </Button>
          <p className="ml-auto text-[11px] text-faint">
            {data
              ? `区间内 ${data.total} 个交易日 · 本次返回 ${data.items.length} 条`
              : "默认显示最近 30 个交易日"}
          </p>
        </form>
        {localError && <p className="mt-2 text-[11.5px] text-up">{localError}</p>}
      </Panel>

      {history.isError && (
        <Panel title="历史查询失败">
          <ErrorLine error={history.error} />
          <div className="mt-2">
            <Button size="sm" variant="ghost" onClick={() => void history.refetch()}>
              重试
            </Button>
          </div>
        </Panel>
      )}

      {data && data.unavailable > 0 && (
        <p className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] text-primary">
          有 {data.unavailable} 个交易日的事实尚未到可用时间（available_at 晚于决策时点），已跳过、不参与历史结果。
        </p>
      )}

      <Panel className="overflow-hidden" bodyClassName="p-0">
        {history.isLoading ? (
          <div className="space-y-2 p-3.5">
            {Array.from({ length: 6 }).map((_, index) => (
              <Skeleton key={index} className="h-8 w-full" />
            ))}
          </div>
        ) : data && data.items.length === 0 ? (
          <EmptyState
            title="该区间没有可用决策"
            hint="请调整日期范围；若事实未落库，到「数据」页查看市场日事实与指数日线就绪情况。"
          />
        ) : data ? (
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line">
                  <th className="px-3 py-2 text-left text-[11px] font-medium whitespace-nowrap text-faint">交易日</th>
                  <th className="px-2 py-2 text-left text-[11px] font-medium whitespace-nowrap text-faint">相位 / 预算</th>
                  <th className="px-2 py-2 text-left text-[11px] font-medium whitespace-nowrap text-faint">方向 · 位置</th>
                  <th className="px-2 py-2 text-left text-[11px] font-medium whitespace-nowrap text-faint">象限</th>
                  <th className="px-2 py-2 text-left text-[11px] font-medium whitespace-nowrap text-faint">Veto</th>
                  <th className="px-2 py-2 text-left text-[11px] font-medium whitespace-nowrap text-faint">允许动作</th>
                  <th className="px-2 py-2 text-left text-[11px] font-medium whitespace-nowrap text-faint">硬门</th>
                  <th className="px-2 py-2 text-right text-[11px] font-medium whitespace-nowrap text-faint">操作</th>
                </tr>
              </thead>
              <tbody>
                {data.items.map((item) => (
                  <tr key={item.trade_date} className="border-b border-line-soft/60 align-top hover:bg-raised/40 last:border-b-0">
                    <td className="px-3 py-2">
                      <p className="font-mono text-[12px] text-fg">{item.trade_date}</p>
                      <div className="mt-1 flex flex-wrap gap-1">
                        <Badge tone={item.data_status === "complete" ? "default" : "warn"}>
                          {dataStatusLabel(item.data_status)}
                        </Badge>
                      </div>
                    </td>
                    <td className="px-2 py-2">
                      <p className="text-fg">
                        {item.phase.label}
                        {item.phase.band ? ` · ${item.phase.band}` : ""}
                      </p>
                      <p className="font-mono text-[10.5px] text-faint">
                        {item.phase.cap_pct === null ? "约束 UNKNOWN" : `总仓上限 ${formatCap(item.phase.cap_pct)}`}
                      </p>
                    </td>
                    <td className="px-2 py-2">
                      <p className="text-fg">
                        {item.direction.label} · {item.position.label}
                      </p>
                      <p className="font-mono text-[10.5px] text-faint">{item.direction.code} / {item.position.code}</p>
                    </td>
                    <td className="px-2 py-2 text-fg">{item.quadrant.label}</td>
                    <td className="px-2 py-2">
                      <Badge tone={vetoTone(item.veto.tier)}>{item.veto.tier === "none" ? "无" : item.veto.label}</Badge>
                    </td>
                    <td className="px-2 py-2">
                      <div className="flex flex-wrap gap-1">
                        {item.action.allowed.length === 0 ? (
                          <span className="text-faint">无</span>
                        ) : (
                          item.action.allowed.map((action) => (
                            <span
                              key={action}
                              className="inline-flex rounded-[3px] border border-primary/50 bg-primary/10 px-1.5 text-[11px] leading-5 text-primary"
                            >
                              {action}
                            </span>
                          ))
                        )}
                      </div>
                      <p className="mt-0.5 text-[10.5px] text-faint">{item.action.flow_label}</p>
                    </td>
                    <td className="px-2 py-2">
                      <div className="flex flex-wrap gap-1">
                        {item.gates.map((gate) => (
                          <span key={gate.rule_id} className="inline-flex items-center gap-1" title={gate.reason}>
                            <span className="font-mono text-[10.5px] text-faint">{gate.rule_id}</span>
                            <GateBadge status={gate.status} />
                          </span>
                        ))}
                      </div>
                      {item.skipped_count > 0 && (
                        <p className="mt-1 text-[10.5px] text-primary">另有 {item.skipped_count} 条跳过/未知</p>
                      )}
                    </td>
                    <td className="px-2 py-2 text-right whitespace-nowrap">
                      <Button size="sm" variant="ghost" onClick={() => onOpenDate(item.trade_date)}>
                        查看当日
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        ) : null}
      </Panel>

      <ReplayPanel />
    </div>
  );
}
