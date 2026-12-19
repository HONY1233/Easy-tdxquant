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
    ok: "border-down/40 text-down",
    err: "border-up/40 text-up",
    run: "border-primary-dim text-primary",
    warn: "border-primary-dim text-primary",
  };
  return (
    <span
      className={cn(
        "inline-flex items-center rounded-[3px] border px-2 text-[11.5px] leading-5",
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
