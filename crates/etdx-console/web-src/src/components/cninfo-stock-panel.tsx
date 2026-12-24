import { Panel, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { cninfoPdfUrl, useCninfoAnnouncements, useCninfoIrmQuestions } from "@/api/cninfo";

export function CninfoStockPanel({ code, name }: { code: string; name?: string | null }) {
  const query = useCninfoAnnouncements({ code, page: 1, page_size: 10, source: "auto" });
  const irm = useCninfoIrmQuestions({ code, page: 1, page_size: 3, source: "auto" });
  const items = query.data?.items ?? [];
  const irmItems = irm.data?.items ?? [];
  return (
    <Panel
      title="巨潮公告"
      hint={
        query.data
          ? `${name ?? query.data.company?.name ?? code} · ${query.data.source === "cache" ? "本地缓存" : "巨潮上游"} · 共 ${query.data.total} 条`
          : "巨潮资讯官方披露"
      }
      actions={
        <a href={`#/cninfo?code=${encodeURIComponent(code)}&from=data`}>
          <Button size="sm" variant="ghost">
            查看全部
          </Button>
        </a>
      }
    >
      <ErrorLine error={query.isError ? query.error : null} />
      {irm.isError && <ErrorLine error={irm.error} />}
      {query.isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-7 w-full" />
          <Skeleton className="h-7 w-full" />
          <Skeleton className="h-7 w-full" />
        </div>
      ) : items.length === 0 ? (
        <p className="text-[12px] text-muted">
          本地还没有这只股票的巨潮公告；打开巨潮公告页查询或同步后会显示在这里。
        </p>
      ) : (
        <ul className="divide-y divide-line-soft">
          {items.map((item) => (
            <li key={item.announcement_id} className="flex items-start gap-3 py-2 first:pt-0 last:pb-0">
              <span className="mt-0.5 w-[86px] shrink-0 font-mono text-[11px] text-faint">
                {(item.published_at || "").slice(0, 10) || "—"}
              </span>
              <a
                href={item.detail_url}
                target="_blank"
                rel="noreferrer"
                className="min-w-0 flex-1 text-[12px] leading-relaxed text-fg hover:text-primary hover:underline"
                title={item.title}
              >
                {item.title}
              </a>
              {item.pdf_url ? (
                <a href={cninfoPdfUrl(item.announcement_id)} target="_blank" rel="noreferrer">
                  <Button size="sm" variant="outline">
                    PDF
                  </Button>
                </a>
              ) : (
                <Badge>无 PDF</Badge>
              )}
            </li>
          ))}
        </ul>
      )}
      {(irm.isLoading || irmItems.length > 0) && (
        <div className="mt-4 border-t border-line-soft pt-3">
          <div className="mb-2 flex items-center justify-between gap-2">
            <h4 className="text-[11.5px] font-medium text-fg">互动易问答</h4>
            <a
              href={`#/cninfo?code=${encodeURIComponent(code)}&tab=irm&from=data`}
              className="text-[11px] text-primary hover:underline"
            >
              查看全部
            </a>
          </div>
          {irm.isLoading ? (
            <div className="space-y-2">
              <Skeleton className="h-6 w-full" />
              <Skeleton className="h-6 w-full" />
            </div>
          ) : (
            <ul className="divide-y divide-line-soft">
              {irmItems.map((item) => (
                <li key={item.question_id} className="py-2 first:pt-0 last:pb-0">
                  <div className="flex items-start justify-between gap-2">
                    <a
                      href={item.source_url}
                      target="_blank"
                      rel="noreferrer"
                      className="min-w-0 flex-1 text-[12px] leading-relaxed text-fg hover:text-primary hover:underline"
                      title={item.question}
                    >
                      {item.question.length > 100 ? `${item.question.slice(0, 100)}…` : item.question}
                    </a>
                    <Badge tone={item.answered ? "ok" : "warn"}>
                      {item.answered ? "已回复" : "未回复"}
                    </Badge>
                  </div>
                  {item.answer && (
                    <p className="mt-1 text-[11px] leading-relaxed text-muted">
                      {item.answer.length > 120 ? `${item.answer.slice(0, 120)}…` : item.answer}
                    </p>
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </Panel>
  );
}
