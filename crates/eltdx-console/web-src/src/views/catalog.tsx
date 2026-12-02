import { useMemo, useState } from "react";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Input, Select } from "@/components/ui/input";
import { useCatalog } from "@/api/catalog";
import type { CatalogEntry, CatalogStatus } from "@/lib/types";

// 端口目录：把"有哪些能力、走哪个端口、今天能不能用、缺口在哪"放在一页。
// 数据来自后端注册表，前端不改写状态，也不把 missing 显示成可用。

const SURFACE: Record<CatalogEntry["surface"], string> = {
  rpc: "RPC",
  mcp: "MCP",
  rest: "REST",
  ws: "WS",
};

const CHANNEL: Record<string, string> = {
  rpc: "RPC",
  collect: "采集",
  mcp: "MCP",
  rest: "REST",
  ws: "WS",
};

const STATUS: Record<CatalogStatus, { label: string; tone: "ok" | "warn" | "default" }> = {
  available: { label: "可用", tone: "ok" },
  partial: { label: "部分", tone: "warn" },
  missing: { label: "未实现", tone: "default" },
};

export function CatalogView() {
  const catalog = useCatalog();
  const [keyword, setKeyword] = useState("");
  const [port, setPort] = useState("all");
  const [status, setStatus] = useState("all");

  const ports = useMemo(() => {
    const set = new Set<string>();
    for (const entry of catalog.data?.entries ?? []) set.add(entry.port);
    return [...set].sort();
  }, [catalog.data]);

  const rows = useMemo(() => {
    const needle = keyword.trim().toLowerCase();
    return (catalog.data?.entries ?? []).filter((entry) => {
      if (port !== "all" && entry.port !== port) return false;
      if (status !== "all" && entry.status !== status) return false;
      if (!needle) return true;
      return (
        entry.id.toLowerCase().includes(needle) ||
        entry.family.toLowerCase().includes(needle) ||
        (entry.note ?? "").toLowerCase().includes(needle)
      );
    });
  }, [catalog.data, keyword, port, status]);

  const counts = catalog.data?.counts;

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="07 / 端口目录"
        title="能力清单与缺口"
        note="计数由注册表生成：网关方法、MCP 工具、控制台 REST/WS 与计划项；未实现项不会被标成可用。"
      />

      <Panel bodyClassName="p-3">
        <div className="flex flex-wrap items-center gap-2.5">
          <Input
            value={keyword}
            onChange={(event) => setKeyword(event.target.value)}
            placeholder="搜索方法、工具、家族或说明"
            className="h-8 w-72 text-[12px]"
          />
          <Select value={port} onChange={(event) => setPort(event.target.value)}>
            <option value="all">全部端口</option>
            {ports.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </Select>
          <Select value={status} onChange={(event) => setStatus(event.target.value)}>
            <option value="all">全部状态</option>
            <option value="available">可用</option>
            <option value="partial">部分</option>
            <option value="missing">未实现</option>
          </Select>
          <span className="ml-auto font-mono text-[11px] text-faint">
            {counts
              ? `RPC ${counts.rpc} · MCP ${counts.mcp} · REST ${counts.rest} · WS ${counts.ws} · 缺口 ${counts.missing}`
              : "…"}
          </span>
        </div>
      </Panel>

      <ErrorLine error={catalog.isError ? catalog.error : null} />

      <Panel
        title="条目"
        hint={catalog.data ? `${rows.length}/${catalog.data.entries.length}` : undefined}
        bodyClassName="p-0"
      >
        <div className="grid grid-cols-[56px_1fr_72px_110px_88px_1fr] gap-2 border-b border-line-soft px-3.5 py-1.5 font-mono text-[10.5px] tracking-wide text-faint max-lg:grid-cols-[56px_1fr_72px_88px_1fr]">
          <span>通道</span>
          <span>标识</span>
          <span>端口</span>
          <span className="max-lg:hidden">家族</span>
          <span>状态</span>
          <span className="max-lg:hidden">说明 / 用途</span>
        </div>
        <div className="max-h-[620px] divide-y divide-line-soft/60 overflow-auto">
          {catalog.isLoading &&
            Array.from({ length: 8 }).map((_, index) => (
              <Skeleton key={index} className="mx-3.5 my-2.5 h-4" />
            ))}
          {rows.map((entry) => {
            const meta = STATUS[entry.status];
            return (
              <div
                key={`${entry.surface}:${entry.id}`}
                className="grid grid-cols-[56px_1fr_72px_110px_88px_1fr] items-center gap-2 px-3.5 py-1.5 text-[12px] max-lg:grid-cols-[56px_1fr_72px_88px_1fr]"
              >
                <span className="font-mono text-[10.5px] text-faint">{SURFACE[entry.surface]}</span>
                <span className="min-w-0 truncate font-mono text-fg" title={entry.id}>
                  {entry.id}
                </span>
                <span className="font-mono text-[11px] text-muted">{entry.port}</span>
                <span className="truncate font-mono text-[11px] text-faint max-lg:hidden">
                  {entry.family}
                </span>
                <Badge tone={meta.tone}>{meta.label}</Badge>
                <span className="min-w-0 truncate text-[11.5px] text-muted max-lg:hidden" title={entry.note}>
                  {entry.channels.map((channel) => CHANNEL[channel] ?? channel).join(" · ")}
                  {entry.note ? ` — ${entry.note}` : ""}
                </span>
              </div>
            );
          })}
          {!catalog.isLoading && rows.length === 0 && (
            <p className="px-3.5 py-8 text-center text-[12.5px] text-muted">
              没有匹配的条目。清除筛选条件试试。
            </p>
          )}
        </div>
      </Panel>
    </div>
  );
}
