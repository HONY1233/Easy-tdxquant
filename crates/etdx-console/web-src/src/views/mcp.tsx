import { useState } from "react";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { StatusSwitch } from "@/components/status";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { useMcpCalls, useMcpToggle, useMcpTools } from "@/api/platform";
import { notify } from "@/components/toast";
import { formatClock, formatDuration } from "@/lib/format";
import type { McpTool } from "@/lib/types";

// MCP：工具的启停与调用记录。
// 启停只影响工具是否暴露给客户端；调用记录用来核对"谁在什么时候调了什么"。

export function McpView() {
  const tools = useMcpTools(true);
  const calls = useMcpCalls(true);
  const toggle = useMcpToggle();
  const [keyword, setKeyword] = useState("");
  const [callFilter, setCallFilter] = useState<"all" | "ok" | "err">("all");
  const [detail, setDetail] = useState<McpTool | null>(null);

  const filtered = (tools.data ?? []).filter((tool) =>
    keyword.trim() ? tool.name.toLowerCase().includes(keyword.trim().toLowerCase()) : true,
  );
  const shownCalls = (calls.data ?? []).filter((call) =>
    callFilter === "all" ? true : callFilter === "ok" ? call.ok : !call.ok,
  );

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="07 / MCP"
        title="工具与调用"
        note="启停即时生效；调用记录保留参数摘要与结果，不保留原始参数。"
      />

      <ErrorLine error={tools.isError ? tools.error : null} />

      <div className="grid grid-cols-[1.25fr_1fr] gap-4 max-xl:grid-cols-1">
        <Panel
          title="工具"
          hint={tools.data ? `${tools.data.filter((tool) => tool.enabled).length}/${tools.data.length} 启用` : undefined}
          bodyClassName="p-0"
        >
          <div className="border-b border-line-soft p-2">
            <Input
              value={keyword}
              onChange={(event) => setKeyword(event.target.value)}
              placeholder="筛选工具名"
              className="h-7 w-full text-[12px]"
            />
          </div>
          <div className="max-h-[560px] divide-y divide-line-soft/60 overflow-auto">
            {tools.isLoading &&
              Array.from({ length: 6 }).map((_, index) => <Skeleton key={index} className="mx-3 my-2.5 h-4" />)}
            {filtered.map((tool) => (
              <div key={tool.name} className="flex items-center gap-2.5 px-3.5 py-2">
                <StatusSwitch
                  checked={tool.enabled}
                  aria-label={`启用 ${tool.name}`}
                  onCheckedChange={(enabled) =>
                    toggle.mutate(
                      { name: tool.short_name, enabled },
                      {
                        onSuccess: () => notify(enabled ? "已启用工具" : "已停用工具", "ok"),
                        onError: (error) => notify(String(error), "err"),
                      },
                    )
                  }
                />
                <button
                  onClick={() => setDetail(detail?.name === tool.name ? null : tool)}
                  className="min-w-0 flex-1 text-left"
                >
                  <p className="truncate font-mono text-[12px] text-fg">{tool.name}</p>
                  <p className="truncate font-mono text-[10.5px] text-faint">
                    {describeSchema(tool.schema)}
                  </p>
                </button>
                {!tool.enabled && <Badge>停用</Badge>}
              </div>
            ))}
            {tools.data?.length === 0 && (
              <p className="px-3.5 py-6 text-[12.5px] text-muted">没有注册任何工具。</p>
            )}
          </div>
        </Panel>

        <div className="space-y-4">
          {detail && (
            <Panel
              title={detail.name}
              actions={
                <Button variant="ghost" size="sm" onClick={() => setDetail(null)}>
                  收起
                </Button>
              }
              bodyClassName="p-0"
            >
              <pre className="max-h-64 overflow-auto p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-muted">
                {JSON.stringify(detail.schema ?? {}, null, 2)}
              </pre>
            </Panel>
          )}

          <Panel
            title="调用记录"
            hint={calls.data ? `${calls.data.length} 条` : undefined}
            actions={
              <Select
                value={callFilter}
                onChange={(event) => setCallFilter(event.target.value as "all" | "ok" | "err")}
                className="h-7 text-[12px]"
              >
                <option value="all">全部</option>
                <option value="ok">成功</option>
                <option value="err">失败</option>
              </Select>
            }
            bodyClassName="p-0"
          >
            <div className="max-h-[420px] divide-y divide-line-soft/60 overflow-auto">
              {shownCalls.map((call) => (
                <div key={call.id} className="flex items-center gap-2 px-3.5 py-1.5 text-[11.5px]">
                  <span
                    className={call.ok ? "h-2 w-2 shrink-0 rounded-full bg-down" : "h-2 w-2 shrink-0 rounded-full bg-up"}
                  />
                  <span className="truncate font-mono text-fg">{call.tool}</span>
                  <span className="ml-auto shrink-0 font-mono text-[10.5px] text-faint">
                    {formatDuration(call.duration_ms)}
                  </span>
                  <span className="w-14 shrink-0 text-right font-mono text-[10.5px] text-faint">
                    {formatClock(call.started_at)}
                  </span>
                </div>
              ))}
              {shownCalls.length === 0 && (
                <p className="px-3.5 py-6 text-[12.5px] text-muted">没有匹配的调用记录。</p>
              )}
            </div>
          </Panel>
        </div>
      </div>
    </div>
  );
}

// MCP 工具 schema 形如 { name, description, inputSchema: { properties, required } }。
// 列表只取参数名给一行上下文，完整 schema 在详情里看。
function describeSchema(schema: unknown): string {
  if (!schema || typeof schema !== "object") return "无参数定义";
  const input = (schema as { inputSchema?: { properties?: Record<string, unknown> } }).inputSchema;
  const properties = input?.properties ?? (schema as { properties?: Record<string, unknown> }).properties;
  if (!properties) return "无参数定义";
  const names = Object.keys(properties);
  return names.length ? names.join(" · ") : "无参数";
}
