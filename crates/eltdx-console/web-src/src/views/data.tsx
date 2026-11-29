import { useMemo, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { DataTable } from "@/components/data-table";
import { Button } from "@/components/ui/button";
import { Input, Label, Select } from "@/components/ui/input";
import { get } from "@/lib/api-client";
import { DATASETS, type DatasetDef, type DatasetQuery } from "@/lib/datasets";
import { csvUrl, useDatasetPage } from "@/api/platform";
import { SqlConsole } from "@/views/sql-console";
import { RpcConsole } from "@/views/rpc-console";
import { notify } from "@/components/toast";

// 数据工作台：按数据集查（有列模型）→ 裸 SQL 查（有结构侧栏）→ RPC 直调（验证行情方法）。
// 三个 Tab 对应三种粒度，后端各自独立，互不包装。

const PLACEHOLDERS: Record<string, string> = {
  code: "sz000001",
  period: "day",
  trade_date: "2026-11-28",
  report_date: "2026-09-30",
  entry: "公司概况",
  section: "main",
  dataset: "klines",
};

const PARAM_LABELS: Record<string, string> = {
  code: "代码",
  period: "周期",
  trade_date: "交易日",
  report_date: "报告期",
  entry: "条目",
  section: "小节",
  dataset: "数据集",
};

type Tab = "dataset" | "sql" | "rpc";

export function DataView() {
  const [tab, setTab] = useState<Tab>("dataset");
  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="03 / 数据"
        title="数据工作台"
        note="按数据集取、按 SQL 取、按行情方法直调——三条路径都能导出或复制结果。"
        actions={
          <div className="flex items-center gap-1 rounded-[3px] border border-line-soft p-0.5">
            {(
              [
                ["dataset", "数据集"],
                ["sql", "SQL"],
                ["rpc", "RPC"],
              ] as [Tab, string][]
            ).map(([key, label]) => (
              <button
                key={key}
                onClick={() => setTab(key)}
                className={
                  tab === key
                    ? "rounded-[2px] bg-primary/15 px-2.5 py-1 text-[12px] text-primary"
                    : "px-2.5 py-1 text-[12px] text-muted hover:text-fg"
                }
              >
                {label}
              </button>
            ))}
          </div>
        }
      />
      {tab === "dataset" && <DatasetTab />}
      {tab === "sql" && <SqlConsole />}
      {tab === "rpc" && <RpcConsole />}
    </div>
  );
}

function DatasetTab() {
  const [dataset, setDataset] = useState<DatasetDef>(DATASETS[0]);
  const [draft, setDraft] = useState<Record<string, string>>({});
  const [applied, setApplied] = useState<DatasetQuery>({ limit: DATASETS[0].defaultLimit, offset: 0 });
  const client = useQueryClient();
  const [payloadId, setPayloadId] = useState<number | null>(null);

  const page = useDatasetPage(dataset, applied, true);
  const rows = (page.data?.items ?? []) as Record<string, unknown>[];
  const limit = page.data?.limit ?? applied.limit ?? dataset.defaultLimit;
  const offset = page.data?.offset ?? 0;

  const pickDataset = (next: DatasetDef) => {
    setDataset(next);
    setDraft({});
    setApplied({ limit: next.defaultLimit, offset: 0 });
  };

  const run = (nextOffset = 0) => {
    const query: DatasetQuery = { limit: applied.limit ?? dataset.defaultLimit, offset: nextOffset };
    for (const name of dataset.params) {
      const value = draft[name]?.trim();
      if (value) query[name] = value;
    }
    setApplied(query);
    void client.invalidateQueries({ queryKey: ["dataset", dataset.kind] });
  };

  const exportHref = useMemo(() => csvUrl(dataset, applied), [dataset, applied]);

  return (
    <div className="space-y-3">
      <div className="flex flex-wrap gap-1.5">
        {DATASETS.map((item) => (
          <button
            key={item.kind}
            onClick={() => pickDataset(item)}
            className={
              item.kind === dataset.kind
                ? "rounded-[3px] border border-primary/60 bg-primary/10 px-2.5 py-1 text-[12px] text-primary"
                : "rounded-[3px] border border-line-soft px-2.5 py-1 text-[12px] text-muted hover:border-line hover:text-fg"
            }
          >
            {item.label}
          </button>
        ))}
      </div>

      <Panel bodyClassName="p-3">
        <div className="flex flex-wrap items-end gap-2.5">
          {dataset.params.map((name) => (
            <div key={name} className="w-40">
              <Label>{PARAM_LABELS[name] ?? name}</Label>
              <Input
                value={draft[name] ?? ""}
                placeholder={PLACEHOLDERS[name] ?? name}
                onChange={(event) => setDraft((prev) => ({ ...prev, [name]: event.target.value }))}
                onKeyDown={(event) => {
                  if (event.key === "Enter") run(0);
                }}
              />
            </div>
          ))}
          <div className="w-24">
            <Label>条数</Label>
            <Select
              value={String(applied.limit ?? dataset.defaultLimit)}
              onChange={(event) => setApplied((prev) => ({ ...prev, limit: Number(event.target.value), offset: 0 }))}
              className="w-full"
            >
              {[100, 200, 500, 1000, 2000].map((value) => (
                <option key={value} value={value}>
                  {value}
                </option>
              ))}
            </Select>
          </div>
          <Button size="sm" onClick={() => run(0)} disabled={page.isFetching}>
            查询
          </Button>
          <a href={exportHref} download={dataset.csvName}>
            <Button variant="outline" size="sm">
              导出 CSV
            </Button>
          </a>
          <span className="ml-auto font-mono text-[11px] text-faint">
            {dataset.endpoint}
          </span>
        </div>
        {dataset.params.length === 0 && (
          <p className="mt-2 text-[11.5px] text-faint">该数据集不支持筛选参数，直接按时间倒序取最近记录。</p>
        )}
      </Panel>

      <ErrorLine error={page.isError ? page.error : null} />

      <Panel
        title={`${dataset.label} 结果`}
        hint={
          page.data
            ? `${page.data.items.length} 行 · offset ${offset}${offset > 0 || rows.length === limit ? "（可能还有更多）" : ""}`
            : undefined
        }
        bodyClassName="p-0"
        actions={
          <div className="flex items-center gap-1">
            <Button
              variant="ghost"
              size="sm"
              disabled={offset === 0 || page.isFetching}
              onClick={() => run(Math.max(0, offset - limit))}
            >
              上一页
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={rows.length < limit || page.isFetching}
              onClick={() => run(offset + limit)}
            >
              下一页
            </Button>
          </div>
        }
      >
        <DataTable
          columns={dataset.columns}
          rows={rows}
          loading={page.isLoading}
          rowKey={(row, index) => String(row.id ?? `${offset}-${index}`)}
          onRowClick={dataset.kind === "payloads" ? (row) => setPayloadId(Number(row.id)) : undefined}
          emptyTitle="没有匹配的数据"
          emptyHint="换一组筛选条件，或去「采集」确认这个数据集已经抓过。"
        />
      </Panel>

      {payloadId !== null && <PayloadSheet id={payloadId} onClose={() => setPayloadId(null)} />}
    </div>
  );
}

function PayloadSheet({ id, onClose }: { id: number; onClose: () => void }) {
  const detail = useQuery({
    queryKey: ["payload", id],
    queryFn: () => get<{ id: number; payload: string }>(`/api/data/payloads/${id}`),
  });

  let pretty = detail.data?.payload ?? "";
  try {
    pretty = JSON.stringify(JSON.parse(pretty), null, 2);
  } catch {
    // 原始载荷不是 JSON 时按原文展示。
  }

  return (
    <div className="fixed inset-0 z-40 flex justify-end bg-black/50" onClick={onClose}>
      <div
        className="flex h-full w-[560px] max-w-[92vw] flex-col border-l border-line bg-panel"
        onClick={(event) => event.stopPropagation()}
      >
        <header className="flex items-center gap-2 border-b border-line-soft px-4 py-2.5">
          <h2 className="text-[13px] font-semibold">原始载荷 #{id}</h2>
          <span className="font-mono text-[11px] text-faint">{pretty.length} 字符</span>
          <Button
            variant="ghost"
            size="sm"
            className="ml-auto"
            onClick={() => {
              void navigator.clipboard.writeText(pretty);
              notify("已复制载荷", "ok");
            }}
          >
            复制
          </Button>
          <Button variant="ghost" size="sm" onClick={onClose}>
            关闭
          </Button>
        </header>
        <div className="min-h-0 flex-1 overflow-auto p-3">
          <ErrorLine error={detail.isError ? detail.error : null} />
          <pre className="font-mono text-[11.5px] leading-relaxed break-all whitespace-pre-wrap text-fg">
            {detail.isLoading ? "读取中…" : pretty}
          </pre>
        </div>
      </div>
    </div>
  );
}
