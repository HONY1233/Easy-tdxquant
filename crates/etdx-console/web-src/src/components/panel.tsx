import { cn } from "@/components/ui/utils";
import { ApiError } from "@/lib/api-client";

// 版式的两个原语：页头（定位 + 当前操作）与面板（1px 线分隔，不用阴影大圆角）。
// 布局本身传达层级：页头只说这是什么，面板只装一类信息。

export function PageHeader({
  eyebrow,
  title,
  note,
  actions,
}: {
  eyebrow: string;
  title: string;
  note?: string;
  actions?: React.ReactNode;
}) {
  return (
    <div className="mb-4 flex flex-wrap items-end gap-x-4 gap-y-2 border-b border-line-soft pb-3">
      <div className="min-w-0 flex-1">
        <p className="font-mono text-[11px] tracking-[0.18em] text-primary uppercase">{eyebrow}</p>
        <h1 className="mt-0.5 text-[17px] leading-tight font-semibold text-fg">{title}</h1>
        {note && <p className="mt-1 text-xs text-muted">{note}</p>}
      </div>
      {actions && <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div>}
    </div>
  );
}

export function Panel({
  title,
  hint,
  actions,
  className,
  bodyClassName,
  children,
}: {
  title?: string;
  hint?: React.ReactNode;
  actions?: React.ReactNode;
  className?: string;
  bodyClassName?: string;
  children: React.ReactNode;
}) {
  return (
    <section className={cn("rounded-[4px] border border-line-soft bg-panel", className)}>
      {(title || actions) && (
        <header className="flex items-center gap-3 border-b border-line-soft px-3.5 py-2">
          {title && <h2 className="text-[13px] font-semibold text-fg">{title}</h2>}
          {hint && <span className="text-[11.5px] text-faint">{hint}</span>}
          {actions && <div className="ml-auto flex items-center gap-2">{actions}</div>}
        </header>
      )}
      <div className={cn("p-3.5", bodyClassName)}>{children}</div>
    </section>
  );
}

// 空态与错误态：给下一步动作，不给一句"暂无数据"。
export function EmptyState({ title, hint }: { title: string; hint?: string }) {
  return (
    <div className="px-3 py-8 text-center">
      <p className="text-[13px] text-muted">{title}</p>
      {hint && <p className="mt-1 text-[11.5px] text-faint">{hint}</p>}
    </div>
  );
}

export function ErrorLine({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <div className="rounded-[3px] border border-up/40 bg-up/5 px-2.5 py-1.5 text-[12px] text-up">
      <p>{error instanceof Error ? error.message : String(error)}</p>
      {error instanceof ApiError && error.hint && (
        <p className="mt-0.5 text-[11px] text-muted">{error.hint}</p>
      )}
    </div>
  );
}
