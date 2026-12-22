import { useEffect, useState } from "react";
import { ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useDecisionAlerts } from "@/api/decision";
import type { DecisionAlertSeverity } from "@/api/decision";
import { shortDigest } from "@/lib/decision";

const ENABLED_KEY = "etdx.decision.alerts.notify";
const LAST_NOTIFIED_KEY = "etdx.decision.alerts.last_notified";

type NotifyPermission = NotificationPermission | "unsupported";

function severityLabel(severity: DecisionAlertSeverity): string {
  switch (severity) {
    case "critical":
      return "严重";
    case "warning":
      return "提醒";
    case "info":
      return "事件";
  }
}

function severityTone(severity: DecisionAlertSeverity): "default" | "err" | "warn" | "run" {
  if (severity === "critical") return "err";
  if (severity === "warning") return "warn";
  return "run";
}

function citationLabel(raw: string): string {
  if (raw.startsWith("rule:")) return `规则 ${raw.slice(5)}`;
  if (raw.startsWith("field:")) return `字段 ${raw.slice(6)}`;
  if (raw.startsWith("gate:")) return `硬门 ${raw.slice(5)}`;
  if (raw.startsWith("hint:")) return `提示 ${raw.slice(5)}`;
  if (raw.startsWith("skipped:")) return `跳过 ${raw.slice(8)}`;
  if (raw === "manual:red_lines") return "人工红线（未编码）";
  return raw;
}

function readStorage(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStorage(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Storage can be disabled; notification opt-in then lasts for this mount only.
  }
}

function currentPermission(): NotifyPermission {
  if (typeof Notification === "undefined") return "unsupported";
  return Notification.permission;
}

export function AlertsPanel({ date }: { date: string }) {
  const alerts = useDecisionAlerts(date || undefined);
  const [enabled, setEnabled] = useState(() => readStorage(ENABLED_KEY) === "1");
  const [permission, setPermission] = useState<NotifyPermission>(currentPermission);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    const data = alerts.data;
    if (!enabled || !data || data.alerts.length === 0) return;
    if (typeof Notification === "undefined" || Notification.permission !== "granted") return;
    const key = `${data.trade_date}:${data.decision_digest}`;
    if (readStorage(LAST_NOTIFIED_KEY) === key) return;
    try {
      const titles = data.alerts
        .slice(0, 3)
        .map((alert) => alert.title)
        .join("；");
      new Notification(`交易决策台提醒 · ${data.trade_date}（${data.counts.total} 条）`, {
        body: `${titles}。仅本地规则事件，不构成交易指令。`,
        tag: key,
      });
      writeStorage(LAST_NOTIFIED_KEY, key);
    } catch {
      // Some WebViews expose Notification but block construction; keep the list usable.
    }
  }, [alerts.data, enabled]);

  const enableNotifications = () => {
    setEnabled(true);
    writeStorage(ENABLED_KEY, "1");
    setNotice("已开启浏览器通知（仅本页打开时生效）");
  };

  const toggleNotifications = () => {
    if (permission === "unsupported" || typeof Notification === "undefined") return;
    if (enabled) {
      setEnabled(false);
      writeStorage(ENABLED_KEY, "0");
      setNotice("已关闭浏览器通知（页面内提醒仍保留）");
      return;
    }
    if (Notification.permission === "denied") {
      setNotice("浏览器已拒绝通知权限，请在站点设置中允许后重试");
      return;
    }
    if (Notification.permission === "granted") {
      enableNotifications();
      return;
    }
    void Promise.resolve(Notification.requestPermission())
      .then((result) => {
        setPermission(result);
        if (result === "granted") {
          enableNotifications();
        } else {
          setNotice("未授予通知权限，仅保留页面内提醒");
        }
      })
      .catch(() => setNotice("无法请求浏览器通知权限"));
  };

  const data = alerts.data;
  const buttonLabel =
    permission === "unsupported"
      ? "浏览器通知不可用"
      : enabled
        ? "关闭浏览器通知"
        : "开启浏览器通知";

  return (
    <Panel
      title="本地规则提醒"
      hint="P3 · 只读派生 · 页面内提醒"
      actions={
        <Button
          size="sm"
          variant="ghost"
          onClick={toggleNotifications}
          disabled={permission === "unsupported"}
        >
          {buttonLabel}
        </Button>
      }
    >
      <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
        提醒由确定性规则输出与前一交易日切换信息只读派生；不调用外部模型、不改事实/规则/参数/门控、不构成交易指令。
        不含远程推送、Webhook 或系统托盘；浏览器通知仅在用户授权且本页打开时生效。
      </div>
      {notice && <p className="mt-1.5 text-[11px] text-muted">{notice}</p>}

      {alerts.isLoading && (
        <div className="mt-3">
          <Skeleton className="h-16 w-full" />
        </div>
      )}
      {alerts.isError && (
        <div className="mt-3">
          <ErrorLine error={alerts.error} />
        </div>
      )}

      {!alerts.isLoading && !alerts.isError && data && (
        <>
          <div className="mt-3 flex flex-wrap items-center gap-1.5">
            <Badge tone={data.counts.critical > 0 ? "err" : "default"}>
              严重 {data.counts.critical}
            </Badge>
            <Badge tone={data.counts.warning > 0 ? "warn" : "default"}>
              提醒 {data.counts.warning}
            </Badge>
            <Badge tone="default">事件 {data.counts.info}</Badge>
            <span className="ml-auto font-mono text-[10.5px] text-faint">
              {data.trade_date} · {data.counts.total} 条
            </span>
          </div>

          {data.alerts.length === 0 ? (
            <p className="mt-2 text-[12px] text-muted">
              当日无规则切换、硬门或数据缺口提醒。
            </p>
          ) : (
            <ul className="mt-2 space-y-1.5">
              {data.alerts.map((alert, index) => (
                <li
                  key={`${alert.code}-${index}`}
                  className="rounded-[3px] border border-line-soft bg-raised/25 px-2.5 py-2"
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <Badge tone={severityTone(alert.severity)}>
                      {severityLabel(alert.severity)}
                    </Badge>
                    <span className="text-[12px] font-medium text-fg">{alert.title}</span>
                    {alert.rule_id && (
                      <span className="ml-auto font-mono text-[10.5px] text-faint">
                        {alert.rule_id}
                      </span>
                    )}
                  </div>
                  <p className="mt-1 text-[11.5px] leading-relaxed text-muted">{alert.body}</p>
                  <div className="mt-1 flex flex-wrap items-center gap-1">
                    <span className="font-mono text-[10px] text-faint">{alert.code}</span>
                    {alert.citations.map((citation) => (
                      <span
                        key={citation}
                        title={citation}
                        className="inline-flex rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-muted"
                      >
                        {citationLabel(citation)}
                      </span>
                    ))}
                  </div>
                </li>
              ))}
            </ul>
          )}

          <p className="mt-2 text-[10.5px] leading-relaxed text-faint">{data.disclaimer}</p>
          <p className="mt-1 font-mono text-[10px] text-faint">
            决策摘要 <span title={data.decision_digest}>{shortDigest(data.decision_digest)}</span> ·
            只读，不写审计
          </p>
        </>
      )}
    </Panel>
  );
}
