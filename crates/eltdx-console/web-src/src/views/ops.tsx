import { useState } from "react";
import { PageHeader, Panel, ErrorLine, EmptyState } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useHealth } from "@/api/session";
import { useBackups, useCreateBackup, useRestoreBackup } from "@/api/maintenance";
import { notify } from "@/components/toast";
import { formatBytes, formatDateTime } from "@/lib/format";

// 运维：数据位置、备份列表与恢复入口。
// 恢复是不可逆操作里唯一走 UI 的一条，按钮把后果写清楚，成功也不静默。

export function OpsView() {
  const health = useHealth();
  const backups = useBackups();
  const create = useCreateBackup();
  const restore = useRestoreBackup();
  const [name, setName] = useState("");

  const db = health.data?.db;

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="08 / 运维与日志"
        title="备份与恢复"
        note="备份写入数据库同级的 backups 目录；恢复前自动再拍一张快照，恢复后建议重启控制台。"
      />

      <ErrorLine error={health.isError ? health.error : null} />

      <Panel title="数据位置" bodyClassName="space-y-2">
        <div className="flex flex-wrap items-center gap-2">
          <span className="w-20 text-[11.5px] text-faint">数据库</span>
          <code className="font-mono text-[12px] break-all text-fg">{db?.path ?? "…"}</code>
          {db && (
            <Badge tone={db.portable ? "run" : "default"}>{db.portable ? "便携模式" : "APPDATA"}</Badge>
          )}
          {db && <Badge tone={db.writable ? "ok" : "err"}>{db.writable ? "可写" : "不可写"}</Badge>}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <span className="w-20 text-[11.5px] text-faint">备份目录</span>
          <code className="font-mono text-[12px] break-all text-muted">
            {backups.data?.directory ?? "…"}
          </code>
        </div>
      </Panel>

      <Panel
        title="备份"
        hint={backups.data ? `${backups.data.backups.length} 份` : undefined}
        actions={
          <div className="flex items-center gap-2">
            <Input
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder="名称（可空，默认按时间）"
              className="h-7 w-48 text-[12px]"
            />
            <Button
              size="sm"
              disabled={create.isPending}
              onClick={() =>
                create.mutate(name, {
                  onSuccess: () => setName(""),
                  onError: (error) => notify(String(error), "err"),
                })
              }
            >
              {create.isPending ? "备份中…" : "创建备份"}
            </Button>
          </div>
        }
        bodyClassName="p-0"
      >
        <ErrorLine error={create.isError ? create.error : backups.isError ? backups.error : null} />
        {backups.isLoading && <Skeleton className="mx-3 my-3 h-5" />}
        {backups.data?.backups.length === 0 && (
          <EmptyState title="还没有备份" hint="创建一份后，恢复会出现在同一张列表里。" />
        )}
        {backups.data && backups.data.backups.length > 0 && (
          <div className="divide-y divide-line-soft/60">
            {backups.data.backups.map((file) => (
              <div key={file.name} className="flex flex-wrap items-center gap-3 px-3.5 py-2">
                <div className="min-w-0 flex-1">
                  <p className="truncate font-mono text-[12px] text-fg">{file.name}</p>
                  <p className="font-mono text-[10.5px] text-faint">
                    {formatBytes(file.bytes)} · {formatDateTime(new Date(file.modified * 1000).toISOString())}
                  </p>
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={restore.isPending}
                  onClick={() => {
                    if (
                      window.confirm(
                        `用 ${file.name} 覆盖当前数据库？\n恢复前会自动保留一份快照，但当前未备份的数据仍会丢失。`,
                      )
                    ) {
                      restore.mutate(file.name, {
                        onError: (error) => notify(String(error), "err"),
                      });
                    }
                  }}
                >
                  恢复
                </Button>
              </div>
            ))}
          </div>
        )}
        <ErrorLine error={restore.isError ? restore.error : null} />
      </Panel>
    </div>
  );
}
