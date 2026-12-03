import { useMemo, useState } from "react";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useAudit } from "@/api/platform";
import { formatDateTime } from "@/lib/format";
import { notify } from "@/components/toast";
import type { AuditEntry } from "@/lib/types";

// 审计：每一笔写操作都在这里留痕。
// 前端只做筛选与展开，不提供编辑与删除——日志不可改才有意义。

export function AuditView() {
  const [actor, setActor] = useState("");
  const [action, setAction] = useState("");
  const [applied, setApplied] = useState<{ actor?: string; action?: string }>({});
  const audit = useAudit(applied, true);
  const [expanded, setExpanded] = useState<number | null>(null);

  const actions = useMemo(() => {
    const set = new Set<string>();
    for (const entry of audit.data ?? []) set.add(entry.action);
    return [...set].sort();
  }, [audit.data]);

  const rows = audit.data ?? [];

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="09 / 操作审计"
        title="操作留痕"
        note="行为者固定为 local：控制台只监听本机回环，没有登录体系。"
        actions={
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              const text = rows
                .map((entry) => [entry.ts, entry.actor, entry.action, entry.target].join("\t"))
                .join("\n");
              void navigator.clipboard.writeText(text);
              notify("已复制当前列表", "ok");
            }}
          >
            复制
          </Button>
        }
      />

      <Panel bodyClassName="p-3">
        <div className="flex flex-wrap items-end gap-2.5">
          <div className="w-40">
            <label className="mb-1 block text-xs text-muted">行为者</label>
            <Input value={actor} onChange={(event) => setActor(event.target.value)} placeholder="local" />
          </div>
          <div className="w-52">
            <label className="mb-1 block text-xs text-muted">动作</label>
            <Input
              value={action}
              onChange={(event) => setAction(event.target.value)}
              placeholder="task.create"
              list="audit-actions"
            />
            <datalist id="audit-actions">
              {actions.map((name) => (
                <option key={name} value={name} />
              ))}
            </datalist>
          </div>
          <Button
            size="sm"
            onClick={() =>
              setApplied({ actor: actor.trim() || undefined, action: action.trim() || undefined })
            }
          >
            筛选
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              setActor("");
              setAction("");
              setApplied({});
            }}
          >
            重置
          </Button>
          <span className="ml-auto font-mono text-[11px] text-faint">{rows.length} 条</span>
        </div>
      </Panel>

      <ErrorLine error={audit.isError ? audit.error : null} />

      <Panel bodyClassName="p-0">
        <div className="divide-y divide-line-soft/60">
          {rows.map((entry) => (
            <AuditRow
              key={entry.id}
              entry={entry}
              open={expanded === entry.id}
              onToggle={() => setExpanded(expanded === entry.id ? null : entry.id)}
            />
          ))}
          {rows.length === 0 && (
            <p className="px-3.5 py-8 text-center text-[12.5px] text-muted">
              没有匹配的审计记录。清除筛选条件试试。
            </p>
          )}
        </div>
      </Panel>
    </div>
  );
}

function AuditRow({ entry, open, onToggle }: { entry: AuditEntry; open: boolean; onToggle: () => void }) {
  const hasDetail = entry.detail !== null && entry.detail !== undefined;
  return (
    <div>
      <button onClick={onToggle} className="flex w-full items-center gap-3 px-3.5 py-1.5 text-left text-[12px]">
        <span className="w-12 shrink-0 font-mono text-[10.5px] text-faint">#{entry.id}</span>
        <span className="w-32 shrink-0 font-mono text-[11px] text-muted">{formatDateTime(entry.ts)}</span>
        <span className="w-16 shrink-0 text-[11.5px] text-faint">{entry.actor}</span>
        <span className="w-40 shrink-0 font-mono text-primary">{entry.action}</span>
        <span className="truncate text-muted">{entry.target}</span>
        <span className="ml-auto shrink-0 text-[10.5px] text-faint">{hasDetail ? (open ? "收起" : "详情") : ""}</span>
      </button>
      {open && hasDetail && (
        <pre className="mx-3.5 mb-2 overflow-auto rounded-[3px] border border-line-soft bg-raised/60 p-2 font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-muted">
          {JSON.stringify(entry.detail, null, 2)}
        </pre>
      )}
    </div>
  );
}
