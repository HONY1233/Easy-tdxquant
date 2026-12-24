// 板块相关新闻/电报：仅本地匹配，不请求上游；电报跳历史关键词检索。
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { useSectorNews, type SectorNewsItem } from "@/api/sectors";

function sourceLabel(source: string): string {
  if (source === "cls") return "财联社";
  if (source === "sina") return "新浪";
  return source || "其他";
}

function telegraphHref(keyword: string): string {
  return `#/telegraph?tab=history&keyword=${encodeURIComponent(keyword)}`;
}

export function SectorNewsPanel({
  sectorId,
  sectorName,
}: {
  sectorId: string;
  sectorName?: string;
}) {
  const query = useSectorNews(sectorId, { limit: 10 });
  const data = query.data;
  const items = data?.items ?? [];
  const keyword = data?.keywords?.[0] ?? sectorName ?? "";
  const historyHref = keyword ? telegraphHref(keyword) : "#/telegraph";

  const renderTitle = (item: SectorNewsItem) => {
    if (item.kind === "telegraph" && keyword) {
      return (
        <a
          href={telegraphHref(keyword)}
          className="text-[12.5px] font-medium text-fg hover:text-primary hover:underline"
        >
          {item.title}
        </a>
      );
    }
    if (item.url) {
      return (
        <a
          href={item.url}
          target="_blank"
          rel="noreferrer"
          className="text-[12.5px] font-medium text-fg hover:text-primary hover:underline"
        >
          {item.title}
        </a>
      );
    }
    return <span className="text-[12.5px] font-medium text-fg">{item.title}</span>;
  };

  return (
    <Panel
      id="sector-news"
      title="相关新闻 / 电报"
      hint={
        data
          ? `本地匹配 ${data.total} 条${data.keywords.length > 0 ? ` · 关键词：${data.keywords.slice(0, 4).join("、")}` : ""}`
          : "仅检索本地库"
      }
      actions={
        <a href={historyHref} className="text-[11px] text-primary hover:underline">
          查看历史电报
        </a>
      }
      bodyClassName="space-y-3"
    >
      <ErrorLine error={query.isError ? query.error : null} />
      {data?.degraded && (
        <div className="rounded-[3px] border border-warn/35 bg-warn/10 px-3 py-2 text-[11.5px] text-warn">
          数据源降级：新闻匹配结果可能不完整。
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
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      )}
      {!query.isLoading && items.length === 0 && !query.isError && (
        <EmptyState
          title="本地未检索到相关新闻/电报"
          hint="可先采集新闻任务或检查板块别名；匹配仅在本地库进行。"
        />
      )}
      {items.length > 0 && (
        <ul className="divide-y divide-line-soft/60">
          {items.map((item) => (
            <li key={`${item.kind}-${item.id}`} className="py-2.5 first:pt-0 last:pb-0">
              <div className="flex flex-wrap items-center gap-2 font-mono text-[11px] text-faint">
                <span>{item.published_at ?? "—"}</span>
                <Badge>{sourceLabel(item.source)}</Badge>
                <Badge tone="run">{item.kind === "telegraph" ? "电报" : item.kind}</Badge>
                {item.news_category && <Badge>{item.news_category}</Badge>}
                <Badge tone="warn">匹配：{item.matched_by}</Badge>
                {item.url && (
                  <a
                    href={item.url}
                    target="_blank"
                    rel="noreferrer"
                    className="ml-auto text-primary hover:underline"
                  >
                    原文 ↗
                  </a>
                )}
              </div>
              <div className="mt-1">{renderTitle(item)}</div>
              {item.summary && (
                <p className="mt-0.5 line-clamp-2 text-[11.5px] leading-relaxed text-muted">
                  {item.summary}
                </p>
              )}
              {item.stocks.length > 0 && (
                <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                  {item.stocks.map((stock) => (
                    <a
                      key={stock.code}
                      href={`#/data?code=${encodeURIComponent(stock.code)}&from=sectors`}
                      className="inline-flex items-center gap-1 rounded-full border border-line px-2 py-0.5 font-mono text-[10.5px] text-muted transition-colors hover:border-primary hover:text-primary"
                    >
                      {stock.code}
                      {stock.name ? ` ${stock.name}` : ""}
                    </a>
                  ))}
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}
