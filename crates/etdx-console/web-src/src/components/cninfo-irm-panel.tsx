import { useState } from "react";
import { Panel, EmptyState, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/input";
import { notify } from "@/components/toast";
import {
  cninfoIrmExportUrl,
  useCninfoIrmQuestions,
  useCreateCninfoTask,
  useSyncCninfoIrm,
} from "@/api/cninfo";
import { formatDateTime } from "@/lib/format";

function shortText(value: string, limit: number): string {
  if (value.length <= limit) return value;
  return `${value.slice(0, limit)}…`;
}

export function CninfoIrmPanel({
  code,
  keyword,
  from,
  to,
}: {
  code: string;
  keyword: string;
  from: string;
  to: string;
}) {
  const [page, setPage] = useState(1);
  const [answered, setAnswered] = useState<"all" | "yes" | "no">("all");
  const [source, setSource] = useState<"auto" | "cache" | "remote">("auto");
  const [notice, setNotice] = useState<string | null>(null);
  const sync = useSyncCninfoIrm();
  const createTask = useCreateCninfoTask();
  const query = useCninfoIrmQuestions(
    {
      code,
      q: keyword,
      answered: answered === "all" ? undefined : answered === "yes",
      from,
      to,
      page,
      page_size: 20,
      source,
    },
    code.trim().length > 0,
  );
  const data = query.data;
  const items = data?.items ?? [];
  const exportUrl = cninfoIrmExportUrl({ code, q: keyword, from, to });

  const handleSync = () => {
    if (!code.trim()) {
      notify("请先输入股票代码", "err");
      return;
    }
    sync.mutate(
      {
        code: code.trim(),
        from: from || undefined,
        to: to || undefined,
        keyword: keyword.trim() || undefined,
        max_pages: 5,
      },
      {
        onSuccess: (result) => {
          const message = `已同步互动易 ${result.company?.name ?? code}：${result.total} 条`;
          setNotice(message);
          notify(message, "ok");
        },
        onError: (error) => {
          const message = error instanceof Error ? error.message : String(error);
          notify(message, "err");
        },
      },
    );
  };

  const handleCreateTask = () => {
    if (!code.trim()) {
      notify("请先输入股票代码", "err");
      return;
    }
    createTask.mutate(
      { code: code.trim(), dataset: "irm", from: from || undefined, to: to || undefined },
      {
        onSuccess: (result) => {
          const message = result.created
            ? `已创建每日 18:30 互动易同步任务 #${result.id}`
            : result.message ?? `已存在互动易同步任务 #${result.id}`;
          setNotice(message);
          notify(message, "ok");
        },
        onError: (error) => {
          const message = error instanceof Error ? error.message : String(error);
          notify(message, "err");
        },
      },
    );
  };

  return (
    <Panel
      title="互动易问答"
      hint={
        data
          ? `${data.source === "cache" ? "本地缓存" : "互动易上游"} · 共 ${data.total} 条 · 第 ${data.page} 页`
          : "按股票查看投资者提问与公司回复"
      }
      actions={
        <div className="flex flex-wrap items-center gap-1.5">
          <Button size="sm" variant="outline" disabled={!code || sync.isPending} onClick={handleSync}>
            {sync.isPending ? "同步中…" : "同步到本地"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={!code || createTask.isPending}
            onClick={handleCreateTask}
          >
            {createTask.isPending ? "创建中…" : "创建每日任务"}
          </Button>
          <a href={code ? exportUrl : undefined} download aria-disabled={!code}>
            <Button size="sm" variant="ghost" disabled={!code}>
              导出 CSV
            </Button>
          </a>
        </div>
      }
    >
      <div className="mb-3 flex flex-wrap items-end gap-2">
        <label className="text-[11.5px] text-muted">
          回复状态
          <Select
            aria-label="互动易回复状态"
            className="mt-1 h-8 w-28"
            value={answered}
            onChange={(event) => {
              setAnswered(event.target.value as "all" | "yes" | "no");
              setPage(1);
            }}
          >
            <option value="all">全部</option>
            <option value="yes">已回复</option>
            <option value="no">未回复</option>
          </Select>
        </label>
        <label className="text-[11.5px] text-muted">
          来源
          <Select
            aria-label="互动易查询来源"
            className="mt-1 h-8 w-28"
            value={source}
            onChange={(event) => setSource(event.target.value as "auto" | "cache" | "remote")}
          >
            <option value="auto">自动</option>
            <option value="cache">仅本地缓存</option>
            <option value="remote">直接查上游</option>
          </Select>
        </label>
        <span className="pb-1.5 text-[11px] text-faint">
          关键词与日期沿用上方查询条件；互动易请求与巨潮公告共用独立限流。
        </span>
      </div>
      {notice && <p className="mb-2 text-[11.5px] text-muted">{notice}</p>}
      <ErrorLine error={query.isError ? query.error : null} />
      {!code ? (
        <EmptyState title="先输入股票代码" hint="例如 000001 或 平安银行。" />
      ) : query.isLoading ? (
        <div className="space-y-2">
          <Skeleton className="h-8 w-full" />
          <Skeleton className="h-8 w-full" />
          <Skeleton className="h-8 w-full" />
        </div>
      ) : items.length === 0 ? (
        <EmptyState
          title="没有查到互动易问答"
          hint="可以调整关键词、日期或来源，或点「同步到本地」后再试。"
        />
      ) : (
        <>
          <div className="overflow-x-auto">
            <table className="w-full min-w-[820px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">提问时间</th>
                  <th className="py-1.5 pr-3 font-normal">问题</th>
                  <th className="py-1.5 pr-3 font-normal">公司回复</th>
                  <th className="py-1.5 font-normal">状态</th>
                </tr>
              </thead>
              <tbody>
                {items.map((item) => (
                  <tr key={item.question_id} className="border-b border-line-soft/50 align-top last:border-0">
                    <td className="py-2 pr-3 font-mono whitespace-nowrap text-muted">
                      {(item.asked_at || "").slice(0, 10) || "—"}
                    </td>
                    <td className="max-w-[340px] py-2 pr-3 leading-relaxed">
                      <a
                        href={item.source_url}
                        target="_blank"
                        rel="noreferrer"
                        className="text-fg hover:text-primary hover:underline"
                        title={item.question}
                      >
                        {shortText(item.question, 140)}
                      </a>
                    </td>
                    <td className="max-w-[340px] py-2 pr-3 leading-relaxed text-muted">
                      {item.answer ? (
                        <span title={item.answer}>{shortText(item.answer, 160)}</span>
                      ) : (
                        <span className="text-faint">暂无回复</span>
                      )}
                    </td>
                    <td className="py-2 whitespace-nowrap">
                      <Badge tone={item.answered ? "ok" : "warn"}>
                        {item.answered ? "已回复" : "未回复"}
                      </Badge>
                      {item.answered_at && (
                        <p className="mt-1 text-[10.5px] text-faint">
                          {formatDateTime(new Date(item.answered_ms).toISOString()).slice(0, 10)}
                        </p>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t border-line-soft pt-3">
            <span className="text-[11px] text-faint">
              第 {data?.page ?? page} 页 · 每页 {data?.page_size ?? 20} 条
            </span>
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="outline"
                disabled={(data?.page ?? page) <= 1}
                onClick={() => setPage(Math.max(1, (data?.page ?? page) - 1))}
              >
                上一页
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={!data?.has_more}
                onClick={() => setPage((data?.page ?? page) + 1)}
              >
                下一页
              </Button>
            </div>
          </div>
        </>
      )}
    </Panel>
  );
}
