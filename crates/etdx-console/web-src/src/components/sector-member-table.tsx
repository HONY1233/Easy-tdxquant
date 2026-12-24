// 板块成员表：分页、搜索、跳转个股；空态提示先采集成员。
import { useEffect, useState } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useSectorMembers } from "@/api/sectors";
import { useDebouncedValue } from "@/lib/use-debounced";
import { formatRawNumber } from "@/lib/sector-format";

const PAGE_SIZE = 50;

export function SectorMemberTable({ sectorId }: { sectorId: string }) {
  const [q, setQ] = useState("");
  const [offset, setOffset] = useState(0);
  const debouncedQ = useDebouncedValue(q.trim(), 250);
  useEffect(() => {
    setOffset(0);
  }, [debouncedQ, sectorId]);
  const query = useSectorMembers(sectorId, {
    q: debouncedQ || undefined,
    limit: PAGE_SIZE,
    offset,
  });
  const data = query.data;
  const items = data?.items ?? [];
  const total = data?.total ?? 0;
  const hasPrev = offset > 0;
  const hasNext = offset + PAGE_SIZE < total;

  return (
    <Panel
      id="sector-members"
      title="板块成员"
      hint={data ? `共 ${total} 只 · ${debouncedQ ? `筛选「${debouncedQ}」` : "按代码排序"}` : "本地成员表"}
      actions={
        <div className="flex items-center gap-2">
          {data?.stale && <Badge tone="warn">可能过期</Badge>}
          <Input
            value={q}
            onChange={(event) => setQ(event.target.value)}
            placeholder="搜索代码 / 名称"
            aria-label="搜索板块成员"
            className="h-7 w-[160px] text-[12px]"
          />
        </div>
      }
      bodyClassName="space-y-3"
    >
      <ErrorLine error={query.isError ? query.error : null} />
      {data?.degraded && (
        <div className="rounded-[3px] border border-warn/35 bg-warn/10 px-3 py-2 text-[11.5px] text-warn">
          成员刷新降级：沿用本地已有列表。
        </div>
      )}
      {data && data.warnings.length > 0 && (
        <ul className="space-y-0.5 text-[11.5px] text-warn">
          {data.warnings.map((warning) => (
            <li key={warning}>{warning}</li>
          ))}
        </ul>
      )}
      {query.isLoading && (
        <div className="space-y-2">
          <Skeleton className="h-7 w-full" />
          <Skeleton className="h-7 w-full" />
          <Skeleton className="h-7 w-full" />
        </div>
      )}
      {!query.isLoading && items.length === 0 && !query.isError && (
        <EmptyState
          title="本地尚无板块成员"
          hint="可先在「采集」运行 sector.members 任务，或在支持来源时显式刷新成员。"
        />
      )}
      {items.length > 0 && (
        <div className="overflow-x-auto">
          <table className="w-full min-w-[600px] border-collapse text-[12px]">
            <thead>
              <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                <th className="py-1.5 pr-3 font-normal">代码</th>
                <th className="py-1.5 pr-3 font-normal">名称</th>
                <th className="py-1.5 pr-3 font-normal">市场</th>
                <th className="py-1.5 pr-3 font-normal">权重</th>
                <th className="py-1.5 pr-3 font-normal">纳入日</th>
                <th className="py-1.5 pr-3 font-normal">来源</th>
                <th className="py-1.5 font-normal">采集时间</th>
              </tr>
            </thead>
            <tbody>
              {items.map((member) => (
                <tr
                  key={`${member.stock_code}-${member.source}`}
                  className="border-b border-line-soft/60 last:border-b-0"
                >
                  <td className="py-1.5 pr-3 font-mono">
                    <a
                      href={`#/data?code=${encodeURIComponent(member.stock_code)}&from=sectors`}
                      className="text-fg hover:text-primary hover:underline"
                    >
                      {member.stock_code}
                    </a>
                  </td>
                  <td className="py-1.5 pr-3 text-fg">{member.stock_name ?? "—"}</td>
                  <td className="py-1.5 pr-3 text-muted">{member.exchange ?? "—"}</td>
                  <td className="py-1.5 pr-3 font-mono text-muted">
                    {member.weight === null ? "—" : formatRawNumber(member.weight)}
                  </td>
                  <td className="py-1.5 pr-3 font-mono text-muted">{member.in_date ?? "—"}</td>
                  <td className="py-1.5 pr-3">
                    <Badge>{member.source}</Badge>
                  </td>
                  <td className="py-1.5 font-mono text-[11px] text-faint">
                    {member.fetched_at || "—"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {total > PAGE_SIZE && (
        <div className="flex items-center justify-end gap-2 text-[11.5px] text-muted">
          <span className="font-mono">
            {offset + 1}–{Math.min(offset + PAGE_SIZE, total)} / {total}
          </span>
          <Button
            size="sm"
            variant="ghost"
            disabled={!hasPrev}
            onClick={() => setOffset(Math.max(0, offset - PAGE_SIZE))}
          >
            上一页
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={!hasNext}
            onClick={() => setOffset(offset + PAGE_SIZE)}
          >
            下一页
          </Button>
        </div>
      )}
    </Panel>
  );
}
