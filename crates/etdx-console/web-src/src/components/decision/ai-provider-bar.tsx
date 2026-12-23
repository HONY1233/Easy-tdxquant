import { Badge } from "@/components/ui/badge";
import { useLlmStatus } from "@/api/decision";

/** Shared compact status bar for optional external-model features. */
export function AiProviderBar({ className = "" }: { className?: string }) {
  const status = useLlmStatus();
  const data = status.data;
  if (status.isLoading && !data) {
    return (
      <div className={`flex flex-wrap items-center gap-1.5 text-[10.5px] text-faint ${className}`}>
        <Badge>AI 状态加载中…</Badge>
      </div>
    );
  }
  if (status.isError && !data) {
    return (
      <div className={`flex flex-wrap items-center gap-1.5 text-[10.5px] text-faint ${className}`}>
        <Badge tone="warn">AI 状态不可用</Badge>
        <span>本地确定性功能不受影响</span>
      </div>
    );
  }
  if (!data) return null;
  const usage = data.usage_today;
  const cooldown = data.cooldown_remaining_seconds ?? 0;
  return (
    <div className={`flex flex-wrap items-center gap-x-2.5 gap-y-1.5 rounded-[3px] border border-line bg-raised/40 px-2.5 py-1.5 text-[10.5px] text-faint ${className}`}>
      <span
        aria-hidden="true"
        className={`inline-block h-1.5 w-1.5 flex-none rounded-full ${data.ready ? "bg-down" : data.enabled ? "bg-warn" : "bg-faint"}`}
      />
      <Badge tone={data.ready ? "ok" : data.enabled ? "warn" : "default"}>
        {data.ready ? "外部模型已就绪" : data.enabled ? "外部模型未就绪" : "本地模式"}
      </Badge>
      {data.enabled && data.model && (
        <span className="font-mono text-muted">{data.model}</span>
      )}
      {usage && (
        <span className="font-mono">
          今日 {usage.calls}/{usage.daily_call_limit} 次 · {usage.total_tokens}/
          {usage.daily_token_limit} tokens
        </span>
      )}
      {cooldown > 0 && <Badge tone="warn">冷却 {cooldown}s</Badge>}
      {data.budget_exhausted && <Badge tone="warn">今日预算已用尽</Badge>}
      {data.error && <span className="text-warn">{data.error}</span>}
    </div>
  );
}
