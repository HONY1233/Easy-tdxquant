import { cn } from "@/components/ui/utils";
import { Badge } from "@/components/ui/badge";
import { EmptyState, ErrorLine } from "@/components/panel";
import type { GateStatus, WorkbenchGate } from "@/api/workbench";

const STATUS: Record<
  GateStatus,
  { label: string; tone: "default" | "ok" | "err" | "run" | "warn" }
> = {
  ready: { label: "就绪", tone: "ok" },
  partial: { label: "部分就绪", tone: "warn" },
  blocked: { label: "阻塞", tone: "err" },
  gated: { label: "等待上游", tone: "default" },
  unknown: { label: "未知", tone: "warn" },
};

export function GateStrip({
  gates,
  loading = false,
  error = null,
}: {
  gates?: WorkbenchGate[];
  loading?: boolean;
  error?: unknown;
}) {
  return (
    <section
      aria-label="阶段门控"
      className="min-w-0 overflow-hidden rounded-[4px] border border-line bg-panel"
    >
      <header className="flex min-h-[42px] flex-wrap items-center gap-2.5 border-b border-line px-4 py-2">
        <h2 className="text-[13px] font-semibold tracking-[0.01em] text-fg">阶段门控</h2>
        <span className="text-[11px] text-faint">
          G1–G5 由本地落库状态计算；上游未就绪时下游明确禁用并说明缺口
        </span>
      </header>
      {error ? (
        <div className="p-4">
          <ErrorLine error={error} />
        </div>
      ) : loading ? (
        <p className="px-4 py-5 text-[12px] text-muted">正在检查 G1–G5…</p>
      ) : !gates || gates.length === 0 ? (
        <EmptyState title="还没有门控状态" hint="后端未返回 G1–G5，不会在前端推断通过。" />
      ) : (
        <ol className="grid grid-cols-5 max-xl:grid-cols-3 max-md:grid-cols-1">
          {gates.map((gate) => {
            const meta = STATUS[gate.status];
            const gated = gate.status === "gated";
            return (
              <li
                key={gate.id}
                data-gate={gate.id}
                data-status={gate.status}
                className={cn(
                  "min-w-0 border-r border-b border-line p-3.5 last:border-r-0 max-xl:[&:nth-child(3n)]:border-r-0 max-md:border-r-0",
                  gated && "bg-bg/40",
                )}
              >
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-mono text-[11px] font-semibold tracking-[0.08em] text-primary">
                    {gate.id}
                  </span>
                  <span className="text-[12.5px] font-semibold text-fg">{gate.name}</span>
                  <Badge tone={meta.tone} className="ml-auto">
                    {meta.label}
                  </Badge>
                </div>
                <p className="mt-2 truncate text-[12px] text-fg" title={gate.readiness}>
                  {gate.readiness}
                </p>
                {gate.gap && (
                  <p className="mt-1 text-[11px] leading-[1.65] text-muted">{gate.gap}</p>
                )}
                <div className="mt-2.5">
                  {gated ? (
                    <button
                      type="button"
                      disabled
                      className="inline-flex min-h-7 cursor-not-allowed items-center rounded-[2px] border border-line px-2.5 text-[11.5px] text-faint opacity-60"
                    >
                      等待上游
                    </button>
                  ) : gate.action ? (
                    <a
                      href={`#${gate.action.route}`}
                      className="inline-flex min-h-7 items-center rounded-[2px] border border-line px-2.5 text-[11.5px] text-muted transition-colors hover:border-primary/50 hover:text-primary"
                    >
                      {gate.action.label}
                    </a>
                  ) : null}
                </div>
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
