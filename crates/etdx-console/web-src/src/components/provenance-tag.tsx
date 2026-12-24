import type { ReactNode } from "react";
import { cn } from "@/components/ui/utils";
import { Badge } from "@/components/ui/badge";

const SOURCE_LABELS: Record<string, string> = {
  "7709": "行情网关 7709",
  "7615": "资讯网关 7615",
  em: "东方财富",
  kph: "开盘啦",
  cninfo: "巨潮资讯",
  local: "本地库",
  f10: "F10 本地投影",
  gateway: "行情网关",
  cls: "财联社",
  sina: "新浪财经",
  tdx: "通达信",
  mock: "测试数据",
};

/** 只做展示层映射；未知来源保留原值，不隐藏、不改写。 */
export function provenanceLabel(source: string): string {
  const trimmed = source.trim();
  const key = trimmed.toLowerCase();
  if (SOURCE_LABELS[key]) return SOURCE_LABELS[key];
  const base = key.split(/[.:]/)[0];
  return SOURCE_LABELS[base] ?? trimmed;
}

function formattedTime(value: string | null | undefined): string {
  if (!value) return "抓取时间未知";
  const normalized = value.replace("T", " ");
  return normalized.length >= 16 ? normalized.slice(0, 16) : normalized;
}

export function ProvenanceTag({
  source,
  fetchedAt,
  stale = false,
  rawOnly = false,
  detail,
  className,
}: {
  source: string;
  fetchedAt?: string | null;
  stale?: boolean;
  rawOnly?: boolean;
  detail?: ReactNode;
  className?: string;
}) {
  const label = provenanceLabel(source);
  return (
    <details
      className={cn(
        "group inline-block max-w-full rounded-[3px] border border-line bg-bg/40 px-2 py-1 text-[11px] text-muted",
        className,
      )}
      data-source={source}
    >
      <summary className="cursor-pointer list-none whitespace-nowrap [&::-webkit-details-marker]:hidden">
        <span className="text-fg">{label}</span>
        <span className="mx-1.5 text-faint">·</span>
        <span className="font-mono text-[10.5px] text-faint">{formattedTime(fetchedAt)}</span>
        {stale && <Badge tone="warn" className="ml-1.5">较旧</Badge>}
        {rawOnly && <Badge tone="warn" className="ml-1.5">raw_only</Badge>}
        <span className="ml-1.5 text-faint group-open:hidden">展开</span>
      </summary>
      <div className="mt-2 space-y-1 border-t border-line-soft pt-2 text-[11px] leading-[1.65]">
        <p>
          原始来源：<span className="font-mono text-fg">{source || "—"}</span>
        </p>
        <p>
          抓取时间：<span className="font-mono text-fg">{fetchedAt ?? "—"}</span>
        </p>
        {stale && <p className="text-warn">该来源标记为较旧；是否可用于决策由对应规则的新鲜度口径决定。</p>}
        {rawOnly && <p className="text-warn">raw_only：只保留原始行，尚未投影为标准化字段。</p>}
        {detail}
      </div>
    </details>
  );
}
