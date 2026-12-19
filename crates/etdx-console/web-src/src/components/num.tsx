// 等宽数字：所有数值展示的统一出口（tabular-nums，右对齐由调用方控制）。
import { useEffect, useRef, useState } from "react";
import { cn } from "@/components/ui/utils";
import { formatCn, formatCount, formatDuration, formatBytes } from "@/lib/format";

type Format = "number" | "cn" | "bytes" | "duration" | "raw";

const FORMATTERS: Record<Format, (value: number) => string> = {
  number: formatCount,
  cn: formatCn,
  bytes: formatBytes,
  duration: formatDuration,
  raw: (value) => String(value),
};

function interpolate(from: number, to: number, progress: number): number {
  return from + (to - from) * progress;
}

// 数字滚动（300ms ease-out）；reduced-motion 或首渲染时直接定格。
export function Num({
  value,
  format = "number",
  className,
}: {
  value: number | null | undefined;
  format?: Format;
  className?: string;
}) {
  const [display, setDisplay] = useState(value);
  const previous = useRef<number | null>(null);
  const frame = useRef<number | null>(null);

  useEffect(() => {
    if (value === null || value === undefined) {
      setDisplay(undefined);
      return;
    }
    const from = previous.current;
    previous.current = value;
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (from === null || from === value || reduce) {
      setDisplay(value);
      return;
    }
    const start = performance.now();
    const step = (now: number) => {
      const progress = Math.min(1, (now - start) / 300);
      const eased = 1 - (1 - progress) * (1 - progress);
      setDisplay(interpolate(from, value, eased));
      if (progress < 1) frame.current = requestAnimationFrame(step);
    };
    frame.current = requestAnimationFrame(step);
    return () => {
      if (frame.current !== null) cancelAnimationFrame(frame.current);
    };
  }, [value]);

  if (display === null || display === undefined) return <span className={cn("text-faint", className)}>—</span>;
  return <span className={cn("font-mono tabular-nums", className)}>{FORMATTERS[format](display)}</span>;
}
