import { ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { useDecisionNews } from "@/api/decision-news";

export function NewsPanel({ date }: { date: string }) {
  const query = useDecisionNews(date);
  const data = query.data;
  return (
    <Panel
      title="当日新闻与电报"
      hint={`${date} · 本地只读上下文，不参与规则计算`}
      actions={
        <a
          href="#/telegraph"
          className="text-[11.5px] text-primary hover:underline"
        >
          查看电报历史
        </a>
      }
    >
      {query.isLoading && (
        <div className="space-y-2">
          <Skeleton className="h-5 w-2/3" />
          <Skeleton className="h-12 w-full" />
        </div>
      )}
      {query.isError && <ErrorLine error={query.error} />}
      {data && data.items.length === 0 && (
        <p className="text-[12px] leading-relaxed text-muted">
          当日暂无已落库新闻或电报。可到「电报」页开启自动采集，或先确认采集任务已运行。
        </p>
      )}
      {data && data.items.length > 0 && (
        <>
          <ul className="space-y-2">
            {data.items.map((item) => (
              <li
                key={item.id}
                className="border-b border-line-soft/60 pb-2 last:border-b-0 last:pb-0"
              >
                <div className="flex flex-wrap items-center gap-1.5">
                  <Badge tone={item.importance >= 2 ? "warn" : "default"}>
                    {item.source === "cls" ? "财联社" : item.source}
                  </Badge>
                  {item.news_category && <Badge tone="run">{item.news_category}</Badge>}
                  {item.importance >= 2 && <Badge tone="err">重要</Badge>}
                  {item.published_at && (
                    <span className="font-mono text-[10.5px] text-faint">
                      {item.published_at}
                    </span>
                  )}
                </div>
                <p className="mt-1 text-[12px] leading-snug text-fg">
                  {item.url ? (
                    <a
                      href={item.url}
                      target="_blank"
                      rel="noreferrer"
                      className="hover:text-primary hover:underline"
                    >
                      {item.title}
                    </a>
                  ) : (
                    item.title
                  )}
                </p>
                {item.summary && (
                  <p className="mt-0.5 text-[11.5px] leading-relaxed text-muted">
                    {item.summary}
                  </p>
                )}
              </li>
            ))}
          </ul>
          {data.total > data.items.length && (
            <p className="mt-2 text-[11px] text-faint">
              共 {data.total} 条，显示最新 {data.items.length} 条；完整列表见「电报」页或数据导出。
            </p>
          )}
        </>
      )}
      {data && (
        <p className="mt-2 border-t border-line-soft pt-2 text-[10.5px] leading-relaxed text-faint">
          {data.disclaimer}
        </p>
      )}
    </Panel>
  );
}
