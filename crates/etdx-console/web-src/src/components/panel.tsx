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
    <div className="mb-5 flex flex-wrap items-end gap-x-5 gap-y-3 border-b border-line pb-4">
      <div className="min-w-0 flex-1 basis-[340px]">
        <p className="flex items-center gap-2 font-mono text-[10px] tracking-[0.16em] text-faint uppercase before:block before:h-px before:w-4 before:bg-line">
          {eyebrow}
        </p>
        <h1 className="mt-1.5 font-display text-[34px] leading-[1.16] font-semibold tracking-[-0.015em] text-fg">
          {title}
        </h1>
        {note && <p className="mt-2 max-w-[74ch] text-[12.5px] leading-[1.75] text-muted">{note}</p>}
      </div>
      {actions && <div className="flex shrink-0 flex-wrap items-center gap-2 pb-0.5">{actions}</div>}
    </div>
  );
}

export function Panel({
  id,
  title,
  hint,
  actions,
  className,
  bodyClassName,
  children,
}: {
  id?: string;
  title?: string;
  hint?: React.ReactNode;
  actions?: React.ReactNode;
  className?: string;
  bodyClassName?: string;
  children: React.ReactNode;
}) {
  return (
    <section id={id} className={cn("min-w-0 scroll-mt-4 rounded-[4px] border border-line bg-panel", className)}>
      {(title || actions) && (
        <header className="flex min-h-[42px] flex-wrap items-center gap-2.5 border-b border-line px-4 py-2">
          {title && <h2 className="text-[13px] font-semibold tracking-[0.01em] text-fg">{title}</h2>}
          {hint && <span className="text-[11px] text-faint">{hint}</span>}
          {actions && <div className="ml-auto flex flex-wrap items-center gap-1.5">{actions}</div>}
        </header>
      )}
      <div className={cn("p-4", bodyClassName)}>{children}</div>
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
    <div className="rounded-[3px] border border-up/40 bg-up/10 px-3 py-2 text-[12px] text-up">
      <p>{error instanceof Error ? error.message : String(error)}</p>
      {error instanceof ApiError && error.hint && (
        <p className="mt-0.5 text-[11px] text-muted">{error.hint}</p>
      )}
    </div>
  );
}
