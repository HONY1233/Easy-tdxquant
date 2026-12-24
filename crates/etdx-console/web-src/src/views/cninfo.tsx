import { useEffect, useMemo, useState } from "react";
import { PageHeader, Panel, EmptyState, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { notify } from "@/components/toast";
import {
  cninfoExportUrl,
  cninfoPdfUrl,
  useCninfoAnnouncements,
  useCninfoCompanies,
  useCninfoStatus,
  useCreateCninfoTask,
  useSyncCninfoAnnouncements,
  type CninfoAnnouncement,
} from "@/api/cninfo";
import { formatDateTime } from "@/lib/format";
import { CninfoIrmPanel } from "@/components/cninfo-irm-panel";
import { CninfoProfilePanel } from "@/components/cninfo-profile-panel";
import { CninfoDataCenterPanel } from "@/components/cninfo-datacenter-panel";

type SourceMode = "auto" | "cache" | "remote";
type CninfoTab = "announcements" | "irm" | "profile" | "datacenter";

interface CninfoHashState {
  code: string;
  q: string;
  from: string;
  to: string;
  page: number;
}

function readHashTab(): CninfoTab {
  const hash = window.location.hash;
  const index = hash.indexOf("?");
  if (index < 0) return "announcements";
  const tab = new URLSearchParams(hash.slice(index + 1)).get("tab");
  return tab === "irm" || tab === "profile" || tab === "datacenter" ? tab : "announcements";
}

function readHashState(): CninfoHashState {
  const hash = window.location.hash;
  const index = hash.indexOf("?");
  if (index < 0) return { code: "", q: "", from: "", to: "", page: 1 };
  const params = new URLSearchParams(hash.slice(index + 1));
  const page = Number(params.get("page") ?? "1");
  return {
    code: params.get("code") ?? "",
    q: params.get("q") ?? "",
    from: params.get("from") ?? "",
    to: params.get("to") ?? "",
    page: Number.isFinite(page) && page >= 1 ? Math.floor(page) : 1,
  };
}

function categoryLabel(row: CninfoAnnouncement): string {
  if (row.category) return row.category;
  if (row.announcement_type) return row.announcement_type.split("||")[0] ?? row.announcement_type;
  return "—";
}

function timestampLabel(value: number | null): string {
  if (!value) return "—";
  return formatDateTime(new Date(value * 1000).toISOString());
}

export function CninfoView() {
  const [initial] = useState(readHashState);
  const [codeInput, setCodeInput] = useState(initial.code);
  const [keywordInput, setKeywordInput] = useState(initial.q);
  const [fromInput, setFromInput] = useState(initial.from);
  const [toInput, setToInput] = useState(initial.to);
  const [page, setPage] = useState(initial.page);
  const [source, setSource] = useState<SourceMode>("auto");
  const [tab, setTab] = useState<CninfoTab>(readHashTab);
  const [submitted, setSubmitted] = useState<CninfoHashState>(initial);
  const [notice, setNotice] = useState<string | null>(null);

  const companies = useCninfoCompanies(codeInput);
  const status = useCninfoStatus();
  const sync = useSyncCninfoAnnouncements();
  const createTask = useCreateCninfoTask();
  const query = useCninfoAnnouncements(
    {
      code: submitted.code,
      q: submitted.q,
      from: submitted.from,
      to: submitted.to,
      page: submitted.page,
      page_size: 20,
      source,
    },
    submitted.code.trim().length > 0,
  );

  useEffect(() => {
    const syncFromHash = () => {
      const next = readHashState();
      setCodeInput(next.code);
      setKeywordInput(next.q);
      setFromInput(next.from);
      setToInput(next.to);
      setPage(next.page);
      setSubmitted(next);
    };
    window.addEventListener("hashchange", syncFromHash);
    return () => window.removeEventListener("hashchange", syncFromHash);
  }, []);

  const suggestions = useMemo(
    () => (companies.data ?? []).filter((item) => item.code !== submitted.code).slice(0, 6),
    [companies.data, submitted.code],
  );

  const applySearch = (nextSource: SourceMode = source, nextPage = 1) => {
    const code = codeInput.trim();
    if (!code) {
      notify("请先输入股票代码或名称", "err");
      return;
    }
    if (fromInput && toInput && fromInput > toInput) {
      notify("开始日期不能晚于结束日期", "err");
      return;
    }
    setSource(nextSource);
    setPage(nextPage);
    setSubmitted({
      code,
      q: keywordInput.trim(),
      from: fromInput,
      to: toInput,
      page: nextPage,
    });
  };

  const handleSync = () => {
    const code = codeInput.trim();
    if (!code) {
      notify("请先输入股票代码", "err");
      return;
    }
    if (fromInput && toInput && fromInput > toInput) {
      notify("开始日期不能晚于结束日期", "err");
      return;
    }
    sync.mutate(
      {
        code,
        from: fromInput || undefined,
        to: toInput || undefined,
        keyword: keywordInput.trim() || undefined,
        max_pages: status.data?.max_pages_per_query ?? 5,
      },
      {
        onSuccess: (result) => {
          const message = `已同步 ${result.company.name || result.company.code}：${result.pages} 页 / ${result.fetched} 条（新增 ${result.stats.inserted}，更新 ${result.stats.updated}）`;
          setNotice(message);
          notify(message, "ok");
          setSource("auto");
          setSubmitted({
            code,
            q: keywordInput.trim(),
            from: fromInput,
            to: toInput,
            page: 1,
          });
        },
        onError: (error) => {
          const message = error instanceof Error ? error.message : String(error);
          setNotice(null);
          notify(message, "err");
        },
      },
    );
  };

  const handleCreateTask = () => {
    const code = codeInput.trim();
    if (!code) {
      notify("请先输入股票代码", "err");
      return;
    }
    createTask.mutate(
      {
        code,
        from: fromInput || undefined,
        to: toInput || undefined,
        keyword: keywordInput.trim() || undefined,
        max_pages: status.data?.max_pages_per_query ?? 5,
      },
      {
        onSuccess: (result) => {
          const message = result.created
            ? `已创建每日 18:30 巨潮公告同步任务 #${result.id}`
            : result.message ?? `已存在同步任务 #${result.id}`;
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

  const data = query.data;
  const items = data?.items ?? [];
  const statusData = status.data;
  const cooldown = Boolean(statusData && statusData.cooldown_remaining_ms > 0);
  const exportUrl = cninfoExportUrl({
    code: submitted.code,
    q: submitted.q,
    from: submitted.from,
    to: submitted.to,
  });

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="04 / 情报"
        title="巨潮资讯"
        note="巨潮资讯公开披露：公告与官方 PDF、互动易问答、公司资料与数据中心。请求按独立限流节流，PDF 仅在你打开时按需缓存。"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            {statusData && (
              <Badge tone={cooldown ? "warn" : statusData.consecutive_failures > 0 ? "err" : "ok"}>
                {cooldown
                  ? `冷却 ${Math.ceil(statusData.cooldown_remaining_ms / 1000)}s`
                  : statusData.consecutive_failures > 0
                    ? "最近请求失败"
                    : "限流正常"}
              </Badge>
            )}
            <Badge>{statusData ? `间隔 ${statusData.min_interval_ms}ms` : "限流读取中"}</Badge>
          </div>
        }
      />

      <div role="tablist" aria-label="巨潮功能" className="flex flex-wrap items-center gap-1 border-b border-line pb-2">
        {(
          [
            ["announcements", "公告"],
            ["irm", "互动易"],
            ["profile", "公司资料"],
            ["datacenter", "数据中心"],
          ] as [CninfoTab, string][]
        ).map(([key, label]) => (
          <button
            key={key}
            type="button"
            role="tab"
            aria-selected={tab === key}
            className={
              tab === key
                ? "rounded-[4px] bg-primary/10 px-3 py-1.5 text-[12px] font-medium text-primary"
                : "rounded-[4px] px-3 py-1.5 text-[12px] text-muted transition-colors hover:bg-panel hover:text-fg"
            }
            onClick={() => setTab(key)}
          >
            {label}
          </button>
        ))}
      </div>

      <Panel
        title="查询条件"
        hint="股票代码或名称；名称会先查巨潮公司目录"
        actions={
          tab === "announcements" ? (
            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                size="sm"
                variant="outline"
                disabled={!submitted.code || sync.isPending}
                onClick={handleSync}
              >
                {sync.isPending ? "同步中…" : "同步到本地"}
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={!codeInput.trim() || createTask.isPending}
                onClick={handleCreateTask}
              >
                {createTask.isPending ? "创建中…" : "创建每日同步任务"}
              </Button>
              <a href={submitted.code ? exportUrl : undefined} download aria-disabled={!submitted.code}>
                <Button size="sm" variant="ghost" disabled={!submitted.code}>
                  导出 CSV
                </Button>
              </a>
            </div>
          ) : undefined
        }
      >
        <div className="flex flex-wrap items-end gap-2">
          <label className="text-[11.5px] text-muted">
            股票代码 / 名称
            <Input
              aria-label="巨潮股票代码或名称"
              className="mt-1 h-8 w-52"
              list="cninfo-company-list"
              placeholder="如 000001 或 平安银行"
              value={codeInput}
              onChange={(event) => setCodeInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") applySearch();
              }}
            />
            <datalist id="cninfo-company-list">
              {(companies.data ?? []).map((item) => (
                <option key={item.code} value={item.code}>
                  {item.name}
                </option>
              ))}
            </datalist>
          </label>
          <label className="text-[11.5px] text-muted">
            关键词
            <Input
              aria-label="巨潮公告关键词"
              className="mt-1 h-8 w-44"
              placeholder="标题关键词（可选）"
              value={keywordInput}
              onChange={(event) => setKeywordInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") applySearch();
              }}
            />
          </label>
          <label className="text-[11.5px] text-muted">
            开始日期
            <Input
              type="date"
              aria-label="巨潮公告开始日期"
              className="mt-1 h-8 w-36"
              value={fromInput}
              max={toInput || undefined}
              onChange={(event) => setFromInput(event.target.value)}
            />
          </label>
          <label className="text-[11.5px] text-muted">
            结束日期
            <Input
              type="date"
              aria-label="巨潮公告结束日期"
              className="mt-1 h-8 w-36"
              value={toInput}
              min={fromInput || undefined}
              onChange={(event) => setToInput(event.target.value)}
            />
          </label>
          <label className="text-[11.5px] text-muted">
            来源
            <Select
              aria-label="巨潮查询来源"
              className="mt-1 h-8 w-28"
              value={source}
              onChange={(event) => setSource(event.target.value as SourceMode)}
            >
              <option value="auto">自动</option>
              <option value="cache">仅本地缓存</option>
              <option value="remote">直接查上游</option>
            </Select>
          </label>
          <Button size="sm" onClick={() => applySearch()}>
            查询
          </Button>
          <Button
            size="sm"
            variant="outline"
            onClick={() => applySearch("remote")}
          >
            刷新上游
          </Button>
        </div>

        {suggestions.length > 0 && (
          <div className="mt-3 flex flex-wrap items-center gap-1.5">
            <span className="text-[10.5px] text-faint">公司匹配</span>
            {suggestions.map((item) => (
              <button
                key={`${item.code}-${item.org_id}`}
                type="button"
                className="rounded-full border border-line px-2.5 py-1 text-[11px] text-muted transition-colors hover:border-primary hover:bg-primary/5 hover:text-fg"
                onClick={() => {
                  setCodeInput(item.code);
                  setPage(1);
                  setSubmitted({
                    code: item.code,
                    q: keywordInput.trim(),
                    from: fromInput,
                    to: toInput,
                    page: 1,
                  });
                }}
              >
                {item.code} · {item.name || "未命名"}
                {item.delisted ? " · 已退市" : ""}
              </button>
            ))}
          </div>
        )}

        {notice && <p className="mt-2 text-[11.5px] text-muted">{notice}</p>}
        <p className="mt-2 text-[11px] text-faint">
          默认“自动”优先读本地缓存，本地没有结果才请求巨潮；“刷新上游”会强制请求并写回本地。定时任务可把 dataset 设为
          <code className="mx-1 font-mono">cninfo.announcements</code>
          并使用同一套限流。
        </p>
      </Panel>

      {statusData && (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 rounded-[4px] border border-line bg-panel px-3 py-2 text-[11px] text-muted">
          <span>
            本地公告 <span className="font-mono text-fg">{statusData.announcement_count}</span>
          </span>
          <span>
            公司 <span className="font-mono text-fg">{statusData.company_count}</span>
          </span>
          <span>
            PDF 缓存 <span className="font-mono text-fg">{statusData.cache_entries}</span> 条 /{" "}
            <span className="font-mono text-fg">{Math.round(statusData.cache_bytes / 1024)}</span> KB
          </span>
          <span>
            互动易 <span className="font-mono text-fg">{statusData.irm_question_count}</span>
          </span>
          <span>
            公司资料 <span className="font-mono text-fg">{statusData.profile_count}</span>
          </span>
          <span>
            数据中心 <span className="font-mono text-fg">{statusData.datacenter_record_count}</span>
          </span>
          <span>
            请求 <span className="font-mono text-fg">{statusData.completed_requests}</span> · 重试{" "}
            <span className="font-mono text-fg">{statusData.retries}</span>
          </span>
          <span>
            最近成功 <span className="font-mono text-fg">{timestampLabel(statusData.last_success_at)}</span>
          </span>
          {statusData.last_error && (
            <span className="text-up">最近错误：{statusData.last_error}</span>
          )}
        </div>
      )}

      {tab === "announcements" && (
        <>
      <Panel
        title="公告列表"
        hint={
          data
            ? `${data.source === "cache" ? "本地缓存" : "巨潮上游"} · 共 ${data.total} 条 · 第 ${data.page} 页`
            : "输入股票代码后查询"
        }
      >
        <ErrorLine error={query.isError ? query.error : null} />
        {!submitted.code ? (
          <EmptyState
            title="先输入股票代码或名称"
            hint="例如 000001 或 平安银行；也可以从「我的数据」个股详情进入巨潮公告。"
          />
        ) : query.isLoading ? (
          <div className="space-y-2">
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-full" />
          </div>
        ) : items.length === 0 ? (
          <EmptyState
            title="本地和上游都没有返回公告"
            hint="可以调整日期范围、关键词，或点「同步到本地」再试；首次请求可能仍在限流间隔内。"
          />
        ) : (
          <>
            <div className="overflow-x-auto">
              <table className="w-full min-w-[760px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[10.5px] text-faint">
                    <th className="py-1.5 pr-3 font-normal">发布时间</th>
                    <th className="py-1.5 pr-3 font-normal">股票</th>
                    <th className="py-1.5 pr-3 font-normal">标题</th>
                    <th className="py-1.5 pr-3 font-normal">分类 / 类型</th>
                    <th className="py-1.5 font-normal">操作</th>
                  </tr>
                </thead>
                <tbody>
                  {items.map((item) => (
                    <tr
                      key={item.announcement_id}
                      className="border-b border-line-soft/50 align-top last:border-0"
                    >
                      <td className="py-2 pr-3 font-mono whitespace-nowrap text-muted">
                        {item.published_at || "—"}
                      </td>
                      <td className="py-2 pr-3 whitespace-nowrap">
                        <a
                          href={`#/data?code=${encodeURIComponent(item.code)}&from=cninfo`}
                          className="font-mono text-[11.5px] text-primary hover:underline"
                        >
                          {item.code}
                        </a>
                        <p className="mt-0.5 text-[11px] text-muted">{item.sec_name || "—"}</p>
                      </td>
                      <td className="max-w-[420px] py-2 pr-3">
                        <a
                          href={item.detail_url}
                          target="_blank"
                          rel="noreferrer"
                          className="text-fg hover:text-primary hover:underline"
                          title={item.title}
                        >
                          {item.title}
                        </a>
                      </td>
                      <td className="max-w-[180px] py-2 pr-3 text-[11px] text-muted">
                        <span className="block truncate" title={categoryLabel(item)}>
                          {categoryLabel(item)}
                        </span>
                      </td>
                      <td className="py-2 whitespace-nowrap">
                        <div className="flex items-center gap-1.5">
                          {item.pdf_url ? (
                            <a href={cninfoPdfUrl(item.announcement_id)} target="_blank" rel="noreferrer">
                              <Button size="sm" variant="outline">
                                PDF
                              </Button>
                            </a>
                          ) : (
                            <span className="text-[11px] text-faint">无 PDF</span>
                          )}
                          <a href={item.detail_url} target="_blank" rel="noreferrer">
                            <Button size="sm" variant="ghost">
                              详情
                            </Button>
                          </a>
                        </div>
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
                  onClick={() => applySearch(source, Math.max(1, (data?.page ?? page) - 1))}
                >
                  上一页
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={!data?.has_more}
                  onClick={() => applySearch(source, (data?.page ?? page) + 1)}
                >
                  下一页
                </Button>
              </div>
            </div>
          </>
        )}
      </Panel>
        </>
      )}

      {tab === "irm" && (
        <CninfoIrmPanel
          code={submitted.code}
          keyword={submitted.q}
          from={submitted.from}
          to={submitted.to}
        />
      )}

      {tab === "profile" && <CninfoProfilePanel code={submitted.code} />}

      {tab === "datacenter" && <CninfoDataCenterPanel code={submitted.code} />}
    </div>
  );
}
