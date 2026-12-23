import { cn } from "./utils";

export function Badge({
  tone = "default",
  className,
  children,
}: {
  tone?: "default" | "ok" | "err" | "run" | "warn";
  className?: string;
  children: React.ReactNode;
}) {
  const tones: Record<string, string> = {
    default: "border-line text-muted",
    ok: "border-down/35 bg-down/10 text-down",
    err: "border-up/40 bg-up/10 text-up",
    run: "border-primary/40 bg-primary/10 text-primary",
    warn: "border-warn/35 bg-warn/10 text-warn",
  };
  return (
    <span
      className={cn(
        "inline-flex min-h-[22px] items-center gap-1.5 whitespace-nowrap rounded-full border px-2 text-[10.5px] leading-none tracking-[0.02em]",
        tones[tone],
        className,
      )}
    >
      {children}
    </span>
  );
}

export function Skeleton({ className }: { className?: string }) {
  return <div className={`skeleton rounded-[3px] ${className ?? ""}`} />;
}

export function Separator({ className }: { className?: string }) {
  return <div className={`h-px bg-line-soft ${className ?? ""}`} />;
}
