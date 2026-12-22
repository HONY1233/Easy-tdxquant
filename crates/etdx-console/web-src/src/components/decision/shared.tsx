import type { ReactNode } from "react";
import { Badge } from "@/components/ui/badge";
import { Panel } from "@/components/panel";
import type { GateOutput, HintOutput, RuleDecision } from "@/api/decision";
import {
  formatCap,
  formatFactValue,
  formatRatio,
  gateStatusLabel,
  gateStatusTone,
  hintStatusLabel,
} from "@/lib/decision";
import { cn } from "@/components/ui/utils";

export function StatusStrip({ decision }: { decision: RuleDecision }) {
  const cells: { label: string; value: string; sub: string; tone?: string }[] = [
    {
      label: "相位",
      value: decision.phase.label,
      sub:
        decision.phase.band !== null
          ? `${decision.phase.band} ${decision.phase.band_label ?? ""} · cap ${formatCap(decision.phase.cap_pct)}`
          : "约束 UNKNOWN",
      tone: decision.phase.status === "unknown" ? "text-primary" : "text-fg",
    },
    {
      label: "方向",
      value: decision.direction.label,
      sub:
        decision.direction.positive_count !== null
          ? `${decision.direction.positive_count}/3 项正向`
          : decision.direction.code,
      tone: decision.direction.code === "PROFIT" ? "text-up" : decision.direction.code === "LOSS" ? "text-down" : "text-muted",
    },
    {
      label: "位置",
      value: decision.position.label,
      sub: decision.position.ratio !== null ? `当前/峰值 ${formatRatio(decision.position.ratio)}` : "锚点或高度缺失",
      tone: decision.position.code === "UNKNOWN" ? "text-muted" : "text-fg",
    },
    {
      label: "象限",
      value: decision.quadrant.label,
      sub: decision.quadrant.code === "UNKNOWN" ? "轴未知 → 只减不增" : "方向 × 位置",
      tone: decision.quadrant.code === "UNKNOWN" ? "text-primary" : "text-fg",
    },
    {
      label: "方向 Veto",
      value: decision.veto.tier === "none" ? "无" : decision.veto.label,
      sub: decision.veto.tier === "none" ? "不否决动作" : "约束取更严",
      tone: decision.veto.tier === "strong" ? "text-up" : decision.veto.tier === "weak" ? "text-primary" : "text-muted",
    },
    {
      label: "动作流",
      value: decision.action.flow_label,
      sub: `总仓上限 ${formatCap(decision.action.cap_pct)}`,
      tone: decision.action.allowed.length === 0 ? "text-muted" : "text-primary",
    },
  ];
  return (
    <ol
      aria-label="决策状态链"
      className="grid grid-cols-2 gap-px overflow-hidden rounded-[4px] border border-line-soft bg-line-soft sm:grid-cols-3 xl:grid-cols-6"
    >
      {cells.map((cell) => (
        <li key={cell.label} className="min-w-0 bg-panel px-3 py-2.5">
          <p className="text-[10.5px] tracking-wide text-faint">{cell.label}</p>
          <p className={cn("mt-0.5 truncate text-[14px] font-semibold", cell.tone ?? "text-fg")} title={cell.value}>
            {cell.value}
          </p>
          <p className="mt-0.5 truncate font-mono text-[10.5px] text-muted" title={cell.sub}>
            {cell.sub}
          </p>
        </li>
      ))}
    </ol>
  );
}

export function GateBadge({ status }: { status: string }) {
  return <Badge tone={gateStatusTone(status)}>{gateStatusLabel(status)}</Badge>;
}

export function GateValue({
  ruleId,
  value,
  threshold,
}: {
  ruleId: string;
  value: number | null;
  threshold: number | null;
}) {
  if (value === null && threshold === null) return null;
  if (ruleId === "H-HEAT-01") {
    return (
      <span className="font-mono text-[11px] text-muted">
        炸板率 {value === null ? "—" : `${value.toFixed(2)}%`} / 阈值{" "}
        {threshold === null ? "—" : `${threshold}%`}
      </span>
    );
  }
  return (
    <span className="font-mono text-[11px] text-muted">
      观测 {value === null ? "—" : value.toFixed(2)} / 参考 {threshold === null ? "—" : threshold.toFixed(2)}
    </span>
  );
}

export function GateRow({ gate }: { gate: GateOutput }) {
  return (
    <li className="border-b border-line-soft/60 py-2 first:pt-0 last:border-b-0 last:pb-0">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-[11.5px] text-primary">{gate.rule_id}</span>
        <span className="text-[12.5px] text-fg">{gate.name}</span>
        <span className="ml-auto">
          <GateBadge status={gate.status} />
        </span>
      </div>
      <div className="mt-0.5 flex flex-wrap items-center gap-x-3 gap-y-0.5">
        <GateValue ruleId={gate.rule_id} value={gate.value} threshold={gate.threshold} />
      </div>
      <p className="mt-0.5 text-[11.5px] leading-relaxed text-muted">{gate.reason}</p>
    </li>
  );
}

export function HintRow({ hint }: { hint: HintOutput }) {
  return (
    <li className="border-b border-line-soft/60 py-1.5 first:pt-0 last:border-b-0 last:pb-0">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-mono text-[11px] text-faint">{hint.rule_id}</span>
        <span className="text-[12px] text-muted">{hint.name}</span>
        <span className="ml-auto text-[11px] text-muted">{hintStatusLabel(hint.status)}</span>
      </div>
      <p className="mt-0.5 text-[11px] text-faint">{hint.note}</p>
    </li>
  );
}

export function Chips({
  items,
  tone = "default",
  empty = "无",
}: {
  items: string[];
  tone?: "default" | "allowed" | "forbidden" | "veto";
  empty?: string;
}) {
  if (items.length === 0) return <span className="text-[11.5px] text-faint">{empty}</span>;
  return (
    <div className="flex flex-wrap gap-1.5">
      {items.map((item) => (
        <span
          key={item}
          className={cn(
            "inline-flex items-center rounded-[3px] border px-2 py-0.5 text-[11.5px] leading-5",
            tone === "allowed" && "border-primary/60 bg-primary/10 text-primary",
            tone === "forbidden" && "border-line text-faint",
            tone === "veto" && "border-up/40 text-up",
            tone === "default" && "border-line text-muted",
          )}
        >
          {item}
        </span>
      ))}
    </div>
  );
}

export function DefinitionRow({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1 last:border-b-0">
      <dt className="shrink-0 text-[11.5px] text-faint">{label}</dt>
      <dd className="min-w-0 text-right text-[12px] text-fg">{children}</dd>
    </div>
  );
}

export function FactRow({
  field,
  fact,
}: {
  field: { key: string; label: string };
  fact: Record<string, unknown>;
}) {
  const raw = fact[field.key];
  const missing = raw === null || raw === undefined || raw === "";
  return (
    <div className="flex items-baseline justify-between gap-3 border-b border-line-soft/60 py-1">
      <span className="text-[11.5px] text-faint">{field.label}</span>
      <span
        className={cn(
          "font-mono text-[11.5px]",
          missing ? "text-primary" : "text-fg",
        )}
      >
        {missing ? "缺失" : formatFactValue(field.key, raw as number | string | null)}
      </span>
    </div>
  );
}

export function PanelSkeleton({ lines = 4 }: { lines?: number }) {
  return (
    <Panel>
      <div className="space-y-2">
        {Array.from({ length: lines }).map((_, index) => (
          <div key={index} className="skeleton h-4 rounded-[3px]" />
        ))}
      </div>
    </Panel>
  );
}
