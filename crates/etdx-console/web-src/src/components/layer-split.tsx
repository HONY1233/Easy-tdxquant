import type { ReactNode } from "react";
import { cn } from "@/components/ui/utils";

const LAYER = {
  rule: {
    label: "P0 规则层",
    note: "确定性规则，唯一允许的判定与动作来源",
    frame: "border border-primary/45 border-l-2 border-l-primary",
    header: "text-primary",
  },
  explanation: {
    label: "P1 解释层",
    note: "模型输出仅作解释，不改变规则、事实、参数或门控",
    frame: "border border-dashed border-line bg-bg/30",
    header: "text-muted",
  },
} as const;

export function LayerSplit({
  layer,
  title,
  provider,
  hint,
  actions,
  className,
  children,
}: {
  layer: keyof typeof LAYER;
  title?: ReactNode;
  provider?: string;
  hint?: ReactNode;
  actions?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  const meta = LAYER[layer];
  return (
    <section
      data-layer={layer}
      aria-label={meta.label}
      className={cn("min-w-0 rounded-[4px] p-3.5", meta.frame, className)}
    >
      <header className="mb-3 flex flex-wrap items-center gap-2">
        <span className={cn("font-mono text-[10.5px] font-semibold tracking-[0.1em] uppercase", meta.header)}>
          {meta.label}
        </span>
        {title && <h2 className="text-[12.5px] font-semibold text-fg">{title}</h2>}
        {provider && (
          <span className="rounded-full border border-line px-2 py-0.5 font-mono text-[10px] text-muted">
            {provider}
          </span>
        )}
        {actions && <div className="ml-auto flex flex-wrap items-center gap-1.5">{actions}</div>}
        <p className="w-full text-[11px] leading-[1.6] text-faint">{hint ?? meta.note}</p>
      </header>
      {children}
    </section>
  );
}
