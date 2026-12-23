import { useMemo, useRef, useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { ErrorLine, PageHeader, Panel } from "@/components/panel";
import { DataTable } from "@/components/data-table";
import { Button } from "@/components/ui/button";
import { Input, Textarea } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/badge";
import { runSql, useSqlSchema } from "@/api/platform";
import type { SqlResult } from "@/lib/types";
import type { ColumnDef } from "@/lib/datasets";
import { notify } from "@/components/toast";

// 只读 SQL 探索台。写不进去由 SQLite 的只读连接保证，前端这层只做体验：
// 结构侧栏、Ctrl+Enter、模板、历史、结果与耗时。

const TEMPLATES: { label: string; sql: string }[] = [
  {
    label: "各表行数",
    sql: `SELECT 'klines' AS t, count(*) AS n FROM klines
UNION ALL SELECT 'quotes', count(*) FROM quote_snapshots
UNION ALL SELECT 'minutes', count(*) FROM minutes
UNION ALL SELECT 'ticks', count(*) FROM ticks
UNION ALL SELECT 'news_articles', count(*) FROM news_articles
UNION ALL SELECT 'payloads', count(*) FROM payloads`,
  },
  {
    label: "最近运行",
    sql: "SELECT id, task_id, status, rows, pages, bytes, started_at, error\nFROM collection_runs ORDER BY id DESC LIMIT 20",
  },
  {
    label: "审计尾部",
    sql: "SELECT id, ts, actor, action, target FROM audit_log ORDER BY id DESC LIMIT 30",
  },
  {
    label: "按数据集汇总载荷",
    sql: "SELECT dataset, count(*) AS n, sum(bytes) AS bytes FROM payloads\nGROUP BY dataset ORDER BY bytes DESC",
  },
];

// 结果列：数字右对齐，其余左对齐；列名来自 SQL 本身，不做臆测。
function columnsOf(result: SqlResult): ColumnDef[] {
  return result.columns.map((name, index) => {
    const sample = result.rows.find((row) => typeof row[index] === "number");
    return sample
      ? { key: name, label: name, align: "right", format: "number" }
      : { key: name, label: name, align: "left" };
  });
}

function recordsOf(result: SqlResult): Record<string, unknown>[] {
  return result.rows.map((row) => {
    const record: Record<string, unknown> = {};
    result.columns.forEach((name, index) => {
      record[name] = row[index];
    });
    return record;
  });
}

export function SqlConsole() {
  const schema = useSqlSchema();
  const [filter, setFilter] = useState("");
  const [sql, setSql] = useState("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name");
  const [result, setResult] = useState<SqlResult | null>(null);
  const [history, setHistory] = useState<string[]>([]);
  const editor = useRef<HTMLTextAreaElement>(null);

  const mutation = useMutation({
    mutationFn: runSql,
    onSuccess: (data) => {
      setResult(data);
      setHistory((prev) => [sql, ...prev.filter((item) => item !== sql)].slice(0, 20));
      notify(`返回 ${data.rows_returned} 行 · ${data.elapsed_ms}ms`, "ok");
    },
  });

  const tables = useMemo(() => {
    const keyword = filter.trim().toLowerCase();
    const list = schema.data ?? [];
    return keyword ? list.filter((table) => table.name.includes(keyword)) : list;
  }, [schema.data, filter]);

  const execute = () => {
    if (!sql.trim() || mutation.isPending) return;
    mutation.mutate(sql);
  };

  return (
    <div className="space-y-4">
      <PageHeader eyebrow="15 / SQL 查询" title="只读 SQL 查询" note="只读连接查询本地 SQLite；写语句由数据库直接拒绝，最多 500 行、5 秒超时。" />
      <div className="grid grid-cols-[210px_1fr] gap-3 max-xl:grid-cols-1">
      <Panel title="表结构" hint={schema.data ? `${schema.data.length} 表` : undefined} bodyClassName="p-0">
        <div className="border-b border-line-soft p-2">
          <Input
            value={filter}
            onChange={(event) => setFilter(event.target.value)}
            placeholder="筛选表名"
            className="h-7 w-full text-[12px]"
          />
        </div>
        <div className="max-h-[520px] overflow-auto py-1">
          {schema.isLoading &&
            Array.from({ length: 8 }).map((_, index) => <Skeleton key={index} className="mx-2 my-1.5 h-3" />)}
          {tables.map((table) => (
            <details key={table.name} className="group px-2">
              <summary
                className="cursor-pointer list-none rounded-[2px] px-1 py-1 font-mono text-[11.5px] text-muted hover:bg-raised hover:text-fg"
                onClick={() => setSql(`SELECT * FROM "${table.name}" LIMIT 50`)}
              >
                {table.name}
                <span className="ml-1 text-[10px] text-faint">{table.columns.length}</span>
              </summary>
              <ul className="mb-1 ml-2 border-l border-line-soft pl-2">
                {table.columns.map((column) => (
                  <li key={column.name} className="flex justify-between font-mono text-[10.5px] text-faint">
                    <span>{column.name}</span>
                    <span>{column.type}</span>
                  </li>
                ))}
              </ul>
            </details>
          ))}
          {schema.isError && (
            <p className="px-3 py-3 text-[11.5px] text-up">
              {schema.error instanceof Error ? schema.error.message : String(schema.error)}
            </p>
          )}
        </div>
      </Panel>

      <div className="space-y-3">
        <Panel bodyClassName="p-3">
          <div className="mb-2 flex flex-wrap items-center gap-1.5">
            <span className="mr-1 text-[11px] text-faint">模板</span>
            {TEMPLATES.map((template) => (
              <button
                key={template.label}
                onClick={() => {
                  setSql(template.sql);
                  editor.current?.focus();
                }}
                className="rounded-[3px] border border-line-soft px-2 py-0.5 text-[11.5px] text-muted hover:border-line hover:text-fg"
              >
                {template.label}
              </button>
            ))}
            <span className="ml-auto font-mono text-[10.5px] text-faint">Ctrl / ⌘ + Enter 运行</span>
          </div>
          <Textarea
            ref={editor}
            rows={6}
            value={sql}
            spellCheck={false}
            onChange={(event) => setSql(event.target.value)}
            onKeyDown={(event) => {
              if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
                event.preventDefault();
                execute();
              }
            }}
            className="w-full"
          />
          <div className="mt-2 flex items-center gap-2">
            <Button size="sm" onClick={execute} disabled={mutation.isPending}>
              {mutation.isPending ? "查询中…" : "运行"}
            </Button>
            <span className="text-[11.5px] text-faint">
              只读连接 · 最多 500 行 · 5 秒超时 · 写语句由数据库直接拒绝
            </span>
          </div>
          <div className="mt-2">
            <ErrorLine error={mutation.isError ? mutation.error : null} />
          </div>
        </Panel>

        <Panel
          title="结果"
          hint={result ? `${result.rows_returned} 行 · ${result.elapsed_ms}ms${result.truncated ? " · 已截断" : ""}` : undefined}
          bodyClassName="p-0"
        >
          {result ? (
            <DataTable columns={columnsOf(result)} rows={recordsOf(result)} emptyTitle="查询成功但没有返回行" />
          ) : (
            <p className="px-3.5 py-8 text-center text-[12.5px] text-muted">
              选一张表或写一条 SELECT，按 Ctrl+Enter 运行。
            </p>
          )}
        </Panel>

        {history.length > 0 && (
          <Panel title="本地历史" hint="仅本次会话，最多 20 条" bodyClassName="p-0">
            <div className="divide-y divide-line-soft/60">
              {history.map((item, index) => (
                <button
                  key={`${index}-${item.slice(0, 12)}`}
                  onClick={() => setSql(item)}
                  className="block w-full truncate px-3.5 py-1.5 text-left font-mono text-[11.5px] text-muted hover:bg-raised hover:text-fg"
                  title={item}
                >
                  {item.replace(/\s+/g, " ").slice(0, 140)}
                </button>
              ))}
            </div>
          </Panel>
        )}
      </div>
    </div>
    </div>
  );
}
