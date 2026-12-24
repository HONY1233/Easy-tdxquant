// 个股所属板块：默认读取本地成员关系；显式点击才查询东财（单次限流）。
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { notify } from "@/components/toast";
import { useLiveStockSectors, useStockSectors } from "@/api/sectors";
import { errorText } from "@/lib/errors";
import { sectorCategoryLabel } from "@/lib/sector-format";

function sourceLabel(source: string | undefined): string {
  if (source === "local") return "本地";
  if (source === "live") return "东财实时";
  if (source === "merged") return "本地 + 东财";
  if (source === "empty") return "空";
  return source ?? "读取中";
}

export function StockSectorPanel({
  code,
  name,
}: {
  code: string;
  name?: string | null;
}) {
  const query = useStockSectors(code, false, Boolean(code));
  const live = useLiveStockSectors(code);
  const data = live.data ?? query.data;
  const items = data?.items ?? [];
  const loading = query.isLoading || (live.isPending && !data);

  const runLive = () => {
    live.mutate(undefined, {
      onSuccess: (result) => {
        notify(
          result.items.length > 0
            ? `东财返回 ${result.items.length} 个候选板块`
            : "东财未返回所属板块",
          "ok",
        );
      },
      onError: (error) => notify(errorText(error), "err"),
    });
  };

  return (
    <Panel
      id="stock-sectors"
      title="所属板块"
      hint={
        data
          ? `${name ?? code} · 来源 ${sourceLabel(data.source)} · 共 ${items.length} 项`
          : `${name ?? code} · 本地优先`
      }
      actions={
        <Button
          size="sm"
          variant="outline"
          disabled={!code || live.isPending}
          onClick={runLive}
        >
          {live.isPending ? "查询中…" : "查询东财板块"}
        </Button>
      }
      bodyClassName="space-y-3"
    >
      <p className="text-[11px] text-faint">
        默认只读本地成员关系；「查询东财板块」为单次限流请求，受共享 5 秒串行限流与冷却约束，失败保留本地结果。
      </p>
      <ErrorLine error={live.isError ? live.error : query.isError ? query.error : null} />
      {data?.degraded && (
        <div className="rounded-[3px] border border-warn/35 bg-warn/10 px-3 py-2 text-[11.5px] text-warn">
          东财查询失败或降级：正在展示本地已有结果。
        </div>
      )}
      {data && data.warnings.length > 0 && (
        <ul className="space-y-0.5 text-[11.5px] text-warn">
          {data.warnings.map((warning) => (
            <li key={warning}>{warning}</li>
          ))}
        </ul>
      )}
      {loading && (
        <div className="space-y-2">
          <Skeleton className="h-7 w-full" />
          <Skeleton className="h-7 w-full" />
        </div>
      )}
      {!loading && items.length === 0 && (
        <EmptyState
          title="本地尚无所属板块"
          hint="可先采集板块成员，或点击「查询东财板块」（单次限流）。"
        />
      )}
      {!loading && items.length > 0 && (
        <ul className="divide-y divide-line-soft/60">
          {items.map((item, index) => {
            const key = `${item.sector_id ?? "candidate"}-${item.sector_name}-${index}`;
            const label = (
              <span className="inline-flex flex-wrap items-center gap-2">
                <span className="text-[12.5px] text-fg">{item.sector_name}</span>
                {item.sector_code && (
                  <span className="font-mono text-[11px] text-faint">{item.sector_code}</span>
                )}
                <Badge>{sectorCategoryLabel(item.category)}</Badge>
                <Badge>{item.namespace}</Badge>
                {item.sector_id ? (
                  <Badge tone="ok">{item.sector_id}</Badge>
                ) : (
                  <Badge tone="warn">未匹配本地目录</Badge>
                )}
                {item.as_of && (
                  <span className="font-mono text-[10.5px] text-faint">as_of {item.as_of}</span>
                )}
              </span>
            );
            return (
              <li key={key} className="py-2 first:pt-0 last:pb-0">
                {item.sector_id ? (
                  <a
                    href={`#/sectors?sector=${encodeURIComponent(item.sector_id)}`}
                    className="block text-fg hover:text-primary hover:underline"
                  >
                    {label}
                  </a>
                ) : (
                  <span className="block">{label}</span>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </Panel>
  );
}
