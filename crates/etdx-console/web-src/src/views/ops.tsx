import { useState } from "react";
import { PageHeader, Panel, ErrorLine, EmptyState } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { StatusSwitch } from "@/components/status";
import { useHealth } from "@/api/session";
import { useBackups, useCreateBackup, useRestoreBackup } from "@/api/maintenance";
import { useNewsChannelActions, useNewsChannels } from "@/api/platform";
import { useRuns } from "@/api/collect";
import { notify } from "@/components/toast";
import { formatBytes, formatDateTime } from "@/lib/format";
import { humanizeError } from "@/lib/humanize";

// 运维（高级页）：备份恢复、新闻渠道、以及把采集失败翻译成人话。
// 日常页（采集 / 设置）不再放需要手填的内容，需要配置的入口都收在这里。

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
        title="备份、渠道与问题"
        note="这里放需要手动配置或排查的内容；日常使用只需要首页和采集页。"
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

      <ChannelsPanel />

      <RecentIssues />
    </div>
  );
}

function ChannelsPanel() {
  const channels = useNewsChannels(true);
  const actions = useNewsChannelActions();
  const [source, setSource] = useState("xueqiu");
  const [channelId, setChannelId] = useState("");
  const [channelName, setChannelName] = useState("");
  const [group, setGroup] = useState("");

  return (
    <Panel
      title="新闻渠道"
      hint={channels.data ? `${channels.data.filter((item) => item.enabled).length}/${channels.data.length} 启用` : undefined}
      bodyClassName="p-0"
    >
      <div className="divide-y divide-line-soft/60">
        {(channels.data ?? []).map((channel) => (
          <div key={channel.key} className="flex items-center gap-2.5 px-3.5 py-1.5 text-[12px]">
            <StatusSwitch
              checked={channel.enabled}
              aria-label={`启用 ${channel.name}`}
              onCheckedChange={(enabled) =>
                actions.toggle.mutate(
                  { source: channel.source, channel_id: channel.channel_id, enabled },
                  { onSuccess: () => notify(enabled ? "已启用渠道" : "已停用渠道", "ok") },
                )
              }
            />
            <span className="font-mono text-[11px] text-faint">{channel.source}</span>
            <span className="text-fg">{channel.name}</span>
            <span className="font-mono text-[11px] text-faint">#{channel.channel_id}</span>
            {channel.group_name && <span className="text-[11px] text-muted">{channel.group_name}</span>}
            <Button
              variant="ghost"
              size="sm"
              className="ml-auto text-up"
              onClick={() =>
                actions.remove.mutate({ source: channel.source, channel_id: channel.channel_id }, {
                  onSuccess: () => notify("已删除渠道", "ok"),
                  onError: (error) => notify(String(error), "err"),
                })
              }
            >
              删除
            </Button>
          </div>
        ))}
        {channels.data?.length === 0 && (
          <p className="px-3.5 py-4 text-[12.5px] text-muted">还没有渠道。添加后采集调度会按 enabled 过滤。</p>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-2 border-t border-line-soft px-3.5 py-2">
        <Input
          value={source}
          onChange={(event) => setSource(event.target.value)}
          placeholder="来源"
          className="w-28"
        />
        <Input
          value={channelId}
          onChange={(event) => setChannelId(event.target.value)}
          placeholder="ID"
          className="w-20"
        />
        <Input
          value={channelName}
          onChange={(event) => setChannelName(event.target.value)}
          placeholder="名称"
          className="w-32 flex-1"
        />
        <Input
          value={group}
          onChange={(event) => setGroup(event.target.value)}
          placeholder="分组"
          className="w-24"
        />
        <Button
          size="sm"
          disabled={!channelId || !channelName.trim() || actions.upsert.isPending}
          onClick={() =>
            actions.upsert.mutate(
              {
                source: source.trim(),
                channel_id: Number(channelId),
                name: channelName.trim(),
                group_name: group.trim() || null,
                enabled: true,
              },
              {
                onSuccess: () => {
                  notify("已保存渠道", "ok");
                  setChannelId("");
                  setChannelName("");
                },
                onError: (error) => notify(String(error), "err"),
              },
            )
          }
        >
          添加
        </Button>
      </div>
    </Panel>
  );
}

/// 把失败记录的原始错误翻成一句人话；展开仍然能看到原文，方便排查。
function RecentIssues() {
  const runs = useRuns(true);
  const failed = (runs.data ?? []).filter((run) => run.status === "failed").slice(0, 5);

  return (
    <Panel title="最近问题" hint="用人话说明失败原因" bodyClassName="p-0">
      {runs.isLoading && <Skeleton className="mx-3.5 my-3 h-5" />}
      {!runs.isLoading && failed.length === 0 && (
        <p className="px-3.5 py-4 text-[12px] text-muted">最近没有失败记录。</p>
      )}
      {failed.map((run) => {
        const error = humanizeError(run.error);
        return (
          <details key={run.id} className="border-b border-line-soft/60 px-3.5 py-2 last:border-b-0">
            <summary className="cursor-pointer text-[12px] text-fg marker:text-faint">
              {error.summary}
              <span className="ml-2 font-mono text-[11px] text-faint">
                #{run.id} · {formatDateTime(new Date(run.started_at).toISOString())}
              </span>
            </summary>
            {error.raw && (
              <pre className="mt-1.5 overflow-auto whitespace-pre-wrap rounded-[3px] border border-line-soft bg-bg p-2 font-mono text-[11px] text-muted">
                {error.raw}
              </pre>
            )}
            <p className="mt-1.5 text-[11px] text-faint">
              去「采集」页查看任务参数，确认网络与数据源后重试。
            </p>
          </details>
        );
      })}
    </Panel>
  );
}
