// 设置：只放真正会生效的项。每个控件都对应一个已实现的端点，
// 不展示"看起来能改、其实没接上"的开关。
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/input";
import { StatusSwitch } from "@/components/status";
import { notify } from "@/components/toast";
import { useHealth } from "@/api/session";
import { useBackups } from "@/api/maintenance";
import { settingValue, useSettings, useUpdateSettings } from "@/api/settings";
import { useRetention, useUpdateRetention } from "@/api/platform";

function Stepper({
  value,
  min,
  max,
  onChange,
  disabled,
}: {
  value: number;
  min: number;
  max: number;
  onChange: (next: number) => void;
  disabled: boolean;
}) {
  return (
    <div className="inline-flex items-center overflow-hidden rounded-[3px] border border-line bg-raised">
      <button
        type="button"
        aria-label="减少"
        disabled={disabled || value <= min}
        className="h-7 w-7 text-muted hover:text-fg disabled:opacity-40"
        onClick={() => onChange(Math.max(min, value - 1))}
      >
        −
      </button>
      <span className="w-9 text-center font-mono text-[12px] text-fg">{value}</span>
      <button
        type="button"
        aria-label="增加"
        disabled={disabled || value >= max}
        className="h-7 w-7 text-muted hover:text-fg disabled:opacity-40"
        onClick={() => onChange(Math.min(max, value + 1))}
      >
        +
      </button>
    </div>
  );
}

function ChoiceRow({
  label,
  hint,
  options,
  value,
  onPick,
  disabled,
}: {
  label: string;
  hint?: string;
  options: { label: string; days: number }[];
  value: number | undefined;
  onPick: (days: number) => void;
  disabled: boolean;
}) {
  return (
    <div className="flex flex-wrap items-center gap-2 border-b border-line-soft py-2 last:border-b-0">
      <div className="min-w-0 flex-1">
        <p className="text-[12.5px] text-fg">{label}</p>
        {hint && <p className="text-[11px] text-faint">{hint}</p>}
      </div>
      <div className="flex flex-wrap gap-1">
        {options.map((option) => (
          <button
            key={option.days}
            type="button"
            aria-label={`${label} ${option.label}`}
            disabled={disabled}
            onClick={() => onPick(option.days)}
            className={
              "rounded-full border px-2 py-0.5 text-[10.5px] transition-colors disabled:opacity-50 " +
              (value === option.days
                ? "border-primary/50 bg-primary/10 text-primary"
                : "border-line text-muted hover:text-fg")
            }
          >
            {option.label}
          </button>
        ))}
      </div>
    </div>
  );
}

export function SettingsView() {
  const health = useHealth();
  const backups = useBackups();
  const settings = useSettings();
  const update = useUpdateSettings();
  const retention = useRetention();
  const updateRetention = useUpdateRetention();

  const snapshot = settings.data;
  const backupEnabled = Boolean(settingValue(snapshot, "backup.enabled"));
  const backupKeep = Number(settingValue(snapshot, "backup.keep") ?? 5);
  const backupHour = Number(settingValue(snapshot, "backup.hour") ?? 2);
  const db = health.data?.db;
  const policy = retention.data;

  const saveSetting = (key: string, value: unknown, label: string) =>
    update.mutate(
      { [key]: value },
      {
        onSuccess: () => notify(`${label}已保存`, "ok"),
        onError: (error) => notify(String(error), "err"),
      },
    );

  const saveRetention = (days: number, label: string) =>
    updateRetention.mutate(
      label === "原始快照保留"
        ? { raw_days: days }
        : label === "新闻保留"
          ? { news_days: days }
          : { ticks_days_watch: days },
      {
        onSuccess: () => notify(`${label}已保存`, "ok"),
        onError: (error) => notify(String(error), "err"),
      },
    );

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="10 / 设置"
        title="设置"
        note="全部点选，不用手填。改完即时生效，标注“重启”的除外。"
        actions={snapshot?.restart_pending ? <Badge tone="warn">有设置等待重启</Badge> : undefined}
      />

      <ErrorLine error={settings.isError ? settings.error : null} />
      <ErrorLine error={retention.isError ? retention.error : null} />
      <ErrorLine error={update.isError ? update.error : null} />
      <ErrorLine error={updateRetention.isError ? updateRetention.error : null} />

      <div className="grid grid-cols-2 gap-4 max-xl:grid-cols-1">
        <Panel title="数据位置">
          <div className="space-y-2">
            <div className="flex flex-wrap items-center gap-2">
              <span className="w-16 text-[11.5px] text-faint">数据库</span>
              <code className="font-mono text-[11.5px] break-all text-fg">{db?.path ?? "…"}</code>
              {db && <Badge tone={db.portable ? "run" : "default"}>{db.portable ? "便携模式" : "APPDATA"}</Badge>}
              {db && <Badge tone={db.writable ? "ok" : "err"}>{db.writable ? "可写" : "不可写"}</Badge>}
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <span className="w-16 text-[11.5px] text-faint">备份目录</span>
              <code className="font-mono text-[11.5px] break-all text-muted">
                {backups.data?.directory ?? "…"}
              </code>
            </div>
            <p className="text-[11px] text-faint">数据库与备份都在本机，不会上传到任何服务器。</p>
          </div>
        </Panel>

        <Panel title="自动备份" hint="每天一次，保留最近几份">
          {!snapshot ? (
            <Skeleton className="h-16 w-full" />
          ) : (
            <div className="space-y-3">
              <div className="flex items-center gap-3">
                <div className="min-w-0 flex-1">
                  <p className="text-[12.5px] text-fg">开启自动备份</p>
                  <p className="text-[11px] text-faint">备份写在数据库同级目录，手动备份不受影响。</p>
                </div>
                <StatusSwitch
                  checked={backupEnabled}
                  disabled={update.isPending}
                  aria-label="启用自动备份"
                  onCheckedChange={(enabled) => saveSetting("backup.enabled", enabled, "自动备份")}
                />
              </div>
              <div className="flex flex-wrap items-center gap-3">
                <span className="text-[11.5px] text-muted">保留</span>
                <Stepper
                  value={backupKeep}
                  min={1}
                  max={30}
                  disabled={update.isPending || !backupEnabled}
                  onChange={(next) => saveSetting("backup.keep", next, "备份份数")}
                />
                <span className="text-[11.5px] text-muted">份</span>
                <span className="ml-2 text-[11.5px] text-muted">每天</span>
                <Select
                  value={String(backupHour)}
                  disabled={update.isPending || !backupEnabled}
                  aria-label="备份时间"
                  className="h-7 text-[12px]"
                  onChange={(event) => saveSetting("backup.hour", Number(event.target.value), "备份时间")}
                >
                  {Array.from({ length: 24 }, (_, hour) => (
                    <option key={hour} value={hour}>
                      {String(hour).padStart(2, "0")}:00
                    </option>
                  ))}
                </Select>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => notify("自动备份按计划执行；需要立刻备份请到「运维」页", "ok")}
                >
                  说明
                </Button>
              </div>
            </div>
          )}
        </Panel>

        <Panel title="旧数据清理" hint="负数表示永久保留">
          {!policy ? (
            <Skeleton className="h-24 w-full" />
          ) : (
            <div>
              <ChoiceRow
                label="原始快照保留"
                hint="行情快照体积最大，建议 30 天"
                value={policy.raw_days}
                disabled={updateRetention.isPending}
                onPick={(days) => saveRetention(days, "原始快照保留")}
                options={[
                  { label: "7 天", days: 7 },
                  { label: "30 天", days: 30 },
                  { label: "90 天", days: 90 },
                  { label: "永久", days: -1 },
                ]}
              />
              <ChoiceRow
                label="新闻保留"
                hint="正文与列表一起清理"
                value={policy.news_days}
                disabled={updateRetention.isPending}
                onPick={(days) => saveRetention(days, "新闻保留")}
                options={[
                  { label: "90 天", days: 90 },
                  { label: "1 年", days: 365 },
                  { label: "永久", days: -1 },
                ]}
              />
              <ChoiceRow
                label="自选股逐笔"
                hint="只影响自选股，全市场逐笔默认永久保留"
                value={policy.ticks_days_watch}
                disabled={updateRetention.isPending}
                onPick={(days) => saveRetention(days, "自选股逐笔")}
                options={[
                  { label: "5 天", days: 5 },
                  { label: "60 天", days: 60 },
                  { label: "永久", days: -1 },
                ]}
              />
            </div>
          )}
        </Panel>

        <Panel title="访问">
          <div className="space-y-2 text-[12.5px]">
            <div className="flex flex-wrap items-center gap-2">
              <span className="h-2 w-2 rounded-full bg-down" />
              <span className="text-fg">仅本机</span>
              <code className="font-mono text-[11.5px] text-muted">{window.location.origin}</code>
            </div>
            <p className="text-[11.5px] text-muted">
              浏览器模式每次启动都会生成临时令牌，登录后通过 HttpOnly Cookie 记住；桌面窗口不需要令牌。
            </p>
            <p className="text-[11.5px] text-faint">局域网访问与持久令牌尚未开放。</p>
          </div>
        </Panel>
      </div>
    </div>
  );
}
