import * as SwitchPrimitive from "@radix-ui/react-switch";
import { cn } from "@/components/ui/utils";

// 管线状态点：循环动画只属于"进行中"，结束态一律静止（第 11 节细则）。
export type PipelinePhase =
  | "idle"
  | "queued"
  | "fetching"
  | "persisting"
  | "paused"
  | "ok"
  | "failed"
  | "cancelled";

const PHASE_STYLE: Record<PipelinePhase, { className: string; title: string; label: string }> = {
  idle: { className: "bg-faint", title: "空闲", label: "空闲" },
  queued: { className: "bg-muted", title: "已排队", label: "已排队" },
  fetching: { className: "status-spin rounded-full w-2.5 h-2.5", title: "获取中", label: "获取中" },
  persisting: { className: "status-pulse bg-primary rounded-full", title: "落库中", label: "落库中" },
  paused: { className: "bg-primary/60", title: "已暂停", label: "已暂停" },
  ok: { className: "bg-down", title: "已落库", label: "正常" },
  failed: { className: "bg-up", title: "失败", label: "失败" },
  cancelled: { className: "bg-faint", title: "已取消", label: "已取消" },
};

export function StatusDot({ phase, withLabel = false }: { phase: PipelinePhase; withLabel?: boolean }) {
  const style = PHASE_STYLE[phase];
  const base = "inline-block w-2.5 h-2.5 rounded-full shrink-0";
  return (
    <span className="inline-flex items-center gap-1.5" title={style.title}>
      <span className={cn(base, style.className)} />
      {withLabel && <span className="text-xs text-muted">{style.label}</span>}
    </span>
  );
}

export function StatusSwitch({
  checked,
  onCheckedChange,
  disabled,
  "aria-label": ariaLabel,
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  "aria-label"?: string;
}) {
  return (
    <SwitchPrimitive.Root
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      aria-label={ariaLabel}
      className={cn(
        "relative h-4.5 w-8 rounded-full border transition-colors",
        "data-[state=checked]:bg-primary/80 data-[state=checked]:border-primary",
        "data-[state=unchecked]:bg-raised data-[state=unchecked]:border-line",
        "disabled:opacity-50",
      )}
    >
      <SwitchPrimitive.Thumb className="block h-3 w-3 translate-x-0.5 rounded-full bg-fg transition-transform data-[state=checked]:translate-x-4 data-[state=checked]:bg-primary-foreground" />
    </SwitchPrimitive.Root>
  );
}

// 确定型页进度条（心跳信号）；无心跳时外层用 progress-indeterminate。
export function ProgressBar({ value, max }: { value: number; max: number | null }) {
  if (max === null || max <= 0) {
    return (
      <div className="relative h-1 w-full overflow-hidden rounded-full bg-line-soft progress-indeterminate" />
    );
  }
  const percent = Math.min(100, Math.round((value / max) * 100));
  return (
    <div className="h-1 w-full rounded-full bg-line-soft" role="progressbar" aria-valuenow={percent}>
      <div
        className="h-full rounded-full bg-primary transition-[width] duration-300 ease-out"
        style={{ width: `${percent}%` }}
      />
    </div>
  );
}
