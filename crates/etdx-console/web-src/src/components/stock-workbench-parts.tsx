import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge } from "@/components/ui/badge";
import { Skeleton } from "@/components/ui/badge";
import { useDecisionStockDiagnostics, type DecisionStockDiagnosticRule } from "@/api/decision";

const RULE_STATUS: Record<
  DecisionStockDiagnosticRule["status"],
  { label: string; tone: "ok" | "warn" | "default" }
> = {
  observed: { label: "已观察", tone: "ok" },
  raw_only: { label: "仅原始行", tone: "warn" },
  unknown: { label: "UNKNOWN", tone: "default" },
};

export function StockDiagnosticsPanel({ code }: { code: string }) {
  const diagnostics = useDecisionStockDiagnostics(code);
  const data = diagnostics.data;

  return (
    <Panel
      id="stock-diagnostics"
      title="只读事实诊断"
      hint={
        data
          ? `${data.rule_version} · ${data.param_version} · 诊断专用`
          : "S-D-01~07 · 诊断专用"
      }
      actions={<Badge tone="warn">不参与规则 / 硬门 / 纸面 / 下单</Badge>}
    >
      <ErrorLine error={diagnostics.isError ? diagnostics.error : null} />
      {diagnostics.isLoading && (
        <div className="space-y-2">
          <Skeleton className="h-7 w-full" />
          <Skeleton className="h-20 w-full" />
        </div>
      )}
      {!diagnostics.isLoading && data && data.rules.length === 0 && (
        <EmptyState title="暂无诊断规则结果" hint="本地事实缺失时保持 UNKNOWN，不伪造通过。" />
      )}
      {!diagnostics.isLoading && data && data.rules.length > 0 && (
        <>
          <p className="mb-3 text-[11px] leading-[1.65] text-faint">
            仅基于本地已落库事实的观察诊断（{data.rule_version}）；缺失输入保持 UNKNOWN，不改变规则动作、硬门或纸面组合。
          </p>
          <ul className="divide-y divide-line-soft/60">
            {data.rules.map((rule) => {
              const meta = RULE_STATUS[rule.status] ?? RULE_STATUS.unknown;
              return (
                <li key={rule.rule_id} className="py-2.5 first:pt-0 last:pb-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-mono text-[11px] text-primary">{rule.rule_id}</span>
                    <span className="text-[12.5px] font-medium text-fg">{rule.name}</span>
                    <Badge tone={meta.tone} className="ml-auto">
                      {meta.label}
                    </Badge>
                  </div>
                  {rule.summary && (
                    <p className="mt-1 text-[12px] leading-[1.65] text-muted">{rule.summary}</p>
                  )}
                  {rule.observations && rule.observations.length > 0 && (
                    <ul className="mt-1 space-y-0.5 text-[11.5px] text-muted">
                      {rule.observations.map((line, index) => (
                        <li key={`${rule.rule_id}-obs-${index}`}>· {line}</li>
                      ))}
                    </ul>
                  )}
                  {rule.missing_inputs.length > 0 && (
                    <p className="mt-1 font-mono text-[10.5px] text-warn">
                      缺失输入：{rule.missing_inputs.join("、")}
                    </p>
                  )}
                </li>
              );
            })}
          </ul>
          {data.missing_inputs.length > 0 && (
            <p className="mt-3 text-[11px] text-faint">
              诊断缺失输入汇总：{data.missing_inputs.join("、")}
            </p>
          )}
        </>
      )}
    </Panel>
  );
}

const SECTIONS = [
  { id: "stock-quote", label: "行情与分时" },
  { id: "stock-f10", label: "F10 与财务" },
  { id: "stock-sectors", label: "题材与板块" },
  { id: "stock-news", label: "快讯与公告" },
  { id: "stock-diagnostics", label: "只读事实诊断" },
  { id: "stock-data", label: "数据完整度" },
] as const;

export function StockWorkbenchNav() {
  const jump = (id: string) => {
    document.getElementById(id)?.scrollIntoView?.({ behavior: "smooth", block: "start" });
  };
  return (
    <nav
      aria-label="工作台分区"
      className="flex flex-wrap items-center gap-1.5 rounded-[4px] border border-line bg-panel px-3 py-2"
    >
      <span className="mr-1 font-mono text-[10px] tracking-[0.12em] text-faint uppercase">
        WORKBENCH
      </span>
      {SECTIONS.map((section) => (
        <button
          key={section.id}
          type="button"
          onClick={() => jump(section.id)}
          className="rounded-[2px] px-2.5 py-1.5 text-[11.5px] text-muted transition-colors hover:bg-raised hover:text-primary"
        >
          {section.label}
        </button>
      ))}
    </nav>
  );
}
