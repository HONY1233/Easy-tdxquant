// 设置：只放真正会生效的项。每个控件都对应一个已实现的端点，
// 不展示"看起来能改、其实没接上"的开关。
import { useEffect, useState } from "react";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { StatusSwitch } from "@/components/status";
import { notify } from "@/components/toast";
import { useHealth } from "@/api/session";
import { useBackups, useCreateBackup, useRestoreBackup } from "@/api/maintenance";
import { settingValue, useRestartConsole, useSettings, useUpdateSettings, type SettingsSnapshot } from "@/api/settings";
import { useLlmCallLogs, useLlmStatus, useTestLlmConnection } from "@/api/decision";
import { useRetention, useUpdateRetention } from "@/api/platform";
import { useRotateToken, useSecurity, useSetRemote } from "@/api/security";
import { useSelfCheck, useSelfCheckFix } from "@/api/selfcheck";
import { formatBytes, formatDateTime } from "@/lib/format";

function consoleBase(port: number) {
  return `${window.location.protocol}//${window.location.hostname}:${port}`;
}

/// 重启会先关掉端口再重新绑定，中间这几秒 fetch 必然失败，属于预期。
async function waitForConsole(port: number, timeoutMs = 20_000): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`${consoleBase(port)}/api/health`, { cache: "no-store" });
      if (response.ok) return true;
    } catch {
      // 端口还没起来，继续等。
    }
    await new Promise((resolve) => setTimeout(resolve, 400));
  }
  return false;
}

function copyText(text: string) {
  if (navigator.clipboard && window.isSecureContext) {
    navigator.clipboard
      .writeText(text)
      .then(() => notify("已复制", "ok"))
      .catch(() => notify("复制失败，请手动选择", "err"));
    return;
  }
  notify("当前环境不支持一键复制，请手动选择", "err");
}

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

function ClsNumberRow({
  label,
  hint,
  value,
  options,
  onPick,
  disabled,
}: {
  label: string;
  hint: string;
  value: number;
  options: { value: number; label: string }[];
  onPick: (value: number) => void;
  disabled: boolean;
}) {
  const merged = options.some((option) => option.value === value)
    ? options
    : [...options, { value, label: `${value}` }].sort((left, right) => left.value - right.value);
  return (
    <div className="flex flex-wrap items-center gap-2 border-b border-line-soft py-2 last:border-b-0">
      <div className="min-w-0 flex-1">
        <p className="text-[12.5px] text-fg">{label}</p>
        <p className="text-[11px] text-faint">{hint}</p>
      </div>
      <Select
        value={String(value)}
        disabled={disabled}
        aria-label={label}
        className="h-7 text-[12px]"
        onChange={(event) => onPick(Number(event.target.value))}
      >
        {merged.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </Select>
    </div>
  );
}

function ClsTextRow({
  label,
  hint,
  value,
  placeholder,
  onSave,
  disabled,
}: {
  label: string;
  hint: string;
  value: string;
  placeholder: string;
  onSave: (value: string) => void;
  disabled: boolean;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => {
    setDraft(value);
  }, [value]);
  const commit = () => {
    const next = draft.trim();
    if (next !== value) onSave(next);
  };
  return (
    <div className="flex flex-wrap items-center gap-2 border-b border-line-soft py-2 last:border-b-0">
      <div className="min-w-0 flex-1">
        <p className="text-[12.5px] text-fg">{label}</p>
        <p className="text-[11px] text-faint">{hint}</p>
      </div>
      <Input
        aria-label={label}
        value={draft}
        placeholder={placeholder}
        disabled={disabled}
        className="h-7 w-[240px] font-mono text-[12px]"
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") commit();
        }}
      />
    </div>
  );
}

type RateOption = { value: number; label: string };

const JITTER_OPTIONS: RateOption[] = [
  { value: 0, label: "关闭" },
  { value: 10, label: "10%" },
  { value: 15, label: "15%（推荐）" },
  { value: 25, label: "25%" },
];
const RETRY_OPTIONS: RateOption[] = [
  { value: 0, label: "不重试" },
  { value: 1, label: "1 次" },
  { value: 2, label: "2 次（推荐）" },
  { value: 3, label: "3 次" },
];
const RETRY_DELAY_OPTIONS: RateOption[] = [
  { value: 500, label: "0.5 秒" },
  { value: 1000, label: "1.0 秒" },
  { value: 2000, label: "2.0 秒（推荐）" },
  { value: 4000, label: "4.0 秒" },
];
const COOLDOWN_OPTIONS: RateOption[] = [
  { value: 300, label: "5 分钟" },
  { value: 600, label: "10 分钟" },
  { value: 900, label: "15 分钟（推荐）" },
  { value: 1800, label: "30 分钟" },
];
const TIMEOUT_OPTIONS: RateOption[] = [
  { value: 3000, label: "3 秒" },
  { value: 5000, label: "5 秒" },
  { value: 8000, label: "8 秒（推荐）" },
  { value: 15000, label: "15 秒" },
  { value: 30000, label: "30 秒" },
];

interface NewsRatePanelConfig {
  prefix: "news.cls" | "news.sina";
  title: string;
  panelHint: string;
  labels: {
    minInterval: string;
    jitter: string;
    maxRetries: string;
    retryBaseDelay: string;
    cooldown: string;
    timeout: string;
    proxy: string;
  };
  hints: {
    minInterval: string;
    jitter: string;
    maxRetries: string;
    retryBaseDelay: string;
    cooldown: string;
    timeout: string;
    proxy: string;
  };
  saveLabels: {
    minInterval: string;
    jitter: string;
    maxRetries: string;
    retryBaseDelay: string;
    cooldown: string;
    timeout: string;
    proxy: string;
  };
  minIntervalOptions: RateOption[];
}

const CLS_RATE_CONFIG: NewsRatePanelConfig = {
  prefix: "news.cls",
  title: "财联社 7×24",
  panelHint: "公网接口限流，修改后需重启控制台生效",
  labels: {
    minInterval: "请求最小间隔",
    jitter: "随机抖动",
    maxRetries: "失败重试次数",
    retryBaseDelay: "重试基础延迟",
    cooldown: "错误冷却时间",
    timeout: "请求超时",
    proxy: "HTTP 代理",
  },
  hints: {
    minInterval: "相邻请求至少间隔；抖动只会在此基础上增加，不会缩短",
    jitter: "在最小间隔上增加 0–N% 的随机延迟，避免固定节奏",
    maxRetries: "仅对超时、连接失败和 5xx 重试；429/签名错误直接进入冷却",
    retryBaseDelay: "第 N 次重试等待基础延迟 × 2^N，并叠加限流间隔",
    cooldown: "签名错误、403、429 或重试耗尽后，该时间内不再请求",
    timeout: "单次请求的连接与读取总超时；超时后按重试策略处理",
    proxy: "可选，如 http://127.0.0.1:7890；留空直连，保存后重启控制台生效",
  },
  saveLabels: {
    minInterval: "电报请求间隔",
    jitter: "电报请求抖动",
    maxRetries: "电报重试次数",
    retryBaseDelay: "电报重试延迟",
    cooldown: "电报冷却时间",
    timeout: "电报请求超时",
    proxy: "电报代理地址",
  },
  minIntervalOptions: [
    { value: 1000, label: "1.0 秒" },
    { value: 1200, label: "1.2 秒（推荐）" },
    { value: 1500, label: "1.5 秒" },
    { value: 2000, label: "2.0 秒" },
    { value: 3000, label: "3.0 秒" },
  ],
};

const SINA_RATE_CONFIG: NewsRatePanelConfig = {
  prefix: "news.sina",
  title: "新浪财经 7×24",
  panelHint: "独立限流配置，修改后需重启控制台生效",
  labels: {
    minInterval: "新浪请求最小间隔",
    jitter: "新浪随机抖动",
    maxRetries: "新浪失败重试次数",
    retryBaseDelay: "新浪重试基础延迟",
    cooldown: "新浪错误冷却时间",
    timeout: "新浪请求超时",
    proxy: "新浪 HTTP 代理",
  },
  hints: {
    minInterval: "与财联社独立计限；相邻请求至少间隔，抖动只会在此基础上增加",
    jitter: "在最小间隔上增加 0–N% 的随机延迟，避免固定节奏",
    maxRetries: "仅对超时、连接失败和 5xx 重试；429/403 直接进入冷却",
    retryBaseDelay: "第 N 次重试等待基础延迟 × 2^N，并叠加新浪独立限流间隔",
    cooldown: "403、429 或重试耗尽后，该时间内不再请求；与财联社冷却互不影响",
    timeout: "单次请求的连接与读取总超时；超时后按重试策略处理",
    proxy: "可选，如 http://127.0.0.1:7890；留空直连，保存后重启控制台生效",
  },
  saveLabels: {
    minInterval: "新浪请求间隔",
    jitter: "新浪请求抖动",
    maxRetries: "新浪重试次数",
    retryBaseDelay: "新浪重试延迟",
    cooldown: "新浪冷却时间",
    timeout: "新浪请求超时",
    proxy: "新浪代理地址",
  },
  minIntervalOptions: [
    { value: 800, label: "0.8 秒（最低）" },
    { value: 1000, label: "1.0 秒" },
    { value: 1200, label: "1.2 秒（推荐）" },
    { value: 2000, label: "2.0 秒" },
    { value: 3000, label: "3.0 秒" },
  ],
};

function NewsRatePanel({
  config,
  snapshot,
  disabled,
  onSave,
}: {
  config: NewsRatePanelConfig;
  snapshot: SettingsSnapshot | undefined;
  disabled: boolean;
  onSave: (key: string, value: unknown, label: string) => void;
}) {
  const { prefix, labels, hints, saveLabels } = config;
  const key = (field: string) => `${prefix}.${field}`;
  return (
    <Panel
      id={config.prefix === "news.cls" ? "settings-cls-rate" : "settings-sina-rate"}
      title={config.title}
      hint={config.panelHint}
    >
      {!snapshot ? (
        <Skeleton className="h-24 w-full" />
      ) : (
        <div>
          <ClsNumberRow
            label={labels.minInterval}
            hint={hints.minInterval}
            value={Number(settingValue(snapshot, key("min_interval_ms")) ?? 1200)}
            disabled={disabled}
            options={config.minIntervalOptions}
            onPick={(value) =>
              onSave(key("min_interval_ms"), value, saveLabels.minInterval)
            }
          />
          <ClsNumberRow
            label={labels.jitter}
            hint={hints.jitter}
            value={Number(settingValue(snapshot, key("jitter_percent")) ?? 15)}
            disabled={disabled}
            options={JITTER_OPTIONS}
            onPick={(value) => onSave(key("jitter_percent"), value, saveLabels.jitter)}
          />
          <ClsNumberRow
            label={labels.maxRetries}
            hint={hints.maxRetries}
            value={Number(settingValue(snapshot, key("max_retries")) ?? 2)}
            disabled={disabled}
            options={RETRY_OPTIONS}
            onPick={(value) => onSave(key("max_retries"), value, saveLabels.maxRetries)}
          />
          <ClsNumberRow
            label={labels.retryBaseDelay}
            hint={hints.retryBaseDelay}
            value={Number(settingValue(snapshot, key("retry_base_delay_ms")) ?? 2000)}
            disabled={disabled}
            options={RETRY_DELAY_OPTIONS}
            onPick={(value) =>
              onSave(key("retry_base_delay_ms"), value, saveLabels.retryBaseDelay)
            }
          />
          <ClsNumberRow
            label={labels.cooldown}
            hint={hints.cooldown}
            value={Number(settingValue(snapshot, key("cooldown_seconds")) ?? 900)}
            disabled={disabled}
            options={COOLDOWN_OPTIONS}
            onPick={(value) => onSave(key("cooldown_seconds"), value, saveLabels.cooldown)}
          />
          <ClsNumberRow
            label={labels.timeout}
            hint={hints.timeout}
            value={Number(settingValue(snapshot, key("timeout_ms")) ?? 8000)}
            disabled={disabled}
            options={TIMEOUT_OPTIONS}
            onPick={(value) => onSave(key("timeout_ms"), value, saveLabels.timeout)}
          />
          <ClsTextRow
            label={labels.proxy}
            hint={hints.proxy}
            value={String(settingValue(snapshot, key("proxy")) ?? "")}
            placeholder="留空直连"
            disabled={disabled}
            onSave={(value) => onSave(key("proxy"), value, saveLabels.proxy)}
          />
        </div>
      )}
    </Panel>
  );
}


function CninfoRatePanel({
  snapshot,
  disabled,
  onSave,
}: {
  snapshot: SettingsSnapshot | undefined;
  disabled: boolean;
  onSave: (key: string, value: unknown, label: string) => void;
}) {
  return (
    <Panel
      id="settings-cninfo-rate"
      title="巨潮资讯"
      hint="公告、互动易、数据中心与 PDF 共用巨潮独立限流；默认 5 秒间隔、30 分钟冷却，修改后需重启控制台生效"
    >
      {!snapshot ? (
        <Skeleton className="h-24 w-full" />
      ) : (
        <div>
          <ClsNumberRow
            label="巨潮请求最小间隔"
            hint="相邻请求至少间隔；抖动只会在此基础上增加，不会缩短"
            value={Number(settingValue(snapshot, "cninfo.min_interval_ms") ?? 5000)}
            disabled={disabled}
            options={[
              { value: 1000, label: "1.0 秒" },
              { value: 3000, label: "3.0 秒" },
              { value: 5000, label: "5.0 秒（推荐）" },
              { value: 10000, label: "10.0 秒" },
              { value: 30000, label: "30.0 秒" },
            ]}
            onPick={(value) => onSave("cninfo.min_interval_ms", value, "巨潮请求间隔")}
          />
          <ClsNumberRow
            label="巨潮随机抖动"
            hint="在最小间隔上增加 0–N% 随机延迟，避免固定节奏"
            value={Number(settingValue(snapshot, "cninfo.jitter_percent") ?? 20)}
            disabled={disabled}
            options={[
              { value: 0, label: "关闭" },
              { value: 10, label: "10%" },
              { value: 20, label: "20%（推荐）" },
              { value: 30, label: "30%" },
            ]}
            onPick={(value) => onSave("cninfo.jitter_percent", value, "巨潮请求抖动")}
          />
          <ClsNumberRow
            label="巨潮失败重试次数"
            hint="仅对超时、连接失败和 5xx 重试；403/429/风控页直接进入冷却"
            value={Number(settingValue(snapshot, "cninfo.max_retries") ?? 1)}
            disabled={disabled}
            options={[
              { value: 0, label: "不重试" },
              { value: 1, label: "1 次（推荐）" },
              { value: 2, label: "2 次" },
            ]}
            onPick={(value) => onSave("cninfo.max_retries", value, "巨潮重试次数")}
          />
          <ClsNumberRow
            label="巨潮重试基础延迟"
            hint="第 N 次重试等待基础延迟 × 2^N，并叠加限流间隔"
            value={Number(settingValue(snapshot, "cninfo.retry_base_delay_ms") ?? 5000)}
            disabled={disabled}
            options={[
              { value: 1000, label: "1.0 秒" },
              { value: 5000, label: "5.0 秒（推荐）" },
              { value: 10000, label: "10.0 秒" },
            ]}
            onPick={(value) => onSave("cninfo.retry_base_delay_ms", value, "巨潮重试延迟")}
          />
          <ClsNumberRow
            label="巨潮错误冷却时间"
            hint="403、429、风控页或重试耗尽后，该时间内不再请求"
            value={Number(settingValue(snapshot, "cninfo.cooldown_seconds") ?? 1800)}
            disabled={disabled}
            options={[
              { value: 300, label: "5 分钟" },
              { value: 900, label: "15 分钟" },
              { value: 1800, label: "30 分钟（推荐）" },
              { value: 3600, label: "60 分钟" },
            ]}
            onPick={(value) => onSave("cninfo.cooldown_seconds", value, "巨潮冷却时间")}
          />
          <ClsNumberRow
            label="巨潮公告请求超时"
            hint="单次公告查询的连接与读取总超时"
            value={Number(settingValue(snapshot, "cninfo.timeout_ms") ?? 15000)}
            disabled={disabled}
            options={[
              { value: 8000, label: "8 秒" },
              { value: 15000, label: "15 秒（推荐）" },
              { value: 30000, label: "30 秒" },
            ]}
            onPick={(value) => onSave("cninfo.timeout_ms", value, "巨潮请求超时")}
          />
          <ClsNumberRow
            label="巨潮 PDF 超时"
            hint="单次 PDF 下载的连接与读取总超时；仅按需下载"
            value={Number(settingValue(snapshot, "cninfo.pdf_timeout_ms") ?? 30000)}
            disabled={disabled}
            options={[
              { value: 15000, label: "15 秒" },
              { value: 30000, label: "30 秒（推荐）" },
              { value: 60000, label: "60 秒" },
            ]}
            onPick={(value) => onSave("cninfo.pdf_timeout_ms", value, "巨潮 PDF 超时")}
          />
          <ClsNumberRow
            label="巨潮每日请求预算"
            hint="预留的每日请求上限；定时采集与手动请求共用同一限流器"
            value={Number(settingValue(snapshot, "cninfo.daily_request_budget") ?? 200)}
            disabled={disabled}
            options={[
              { value: 50, label: "50 次" },
              { value: 100, label: "100 次" },
              { value: 200, label: "200 次（推荐）" },
              { value: 500, label: "500 次" },
              { value: 1000, label: "1000 次" },
            ]}
            onPick={(value) => onSave("cninfo.daily_request_budget", value, "巨潮每日请求预算")}
          />
          <ClsNumberRow
            label="单次查询最大页数"
            hint="手动同步与定时任务默认最多翻多少页；每页最多 30 条"
            value={Number(settingValue(snapshot, "cninfo.max_pages_per_query") ?? 5)}
            disabled={disabled}
            options={[
              { value: 1, label: "1 页" },
              { value: 3, label: "3 页" },
              { value: 5, label: "5 页（推荐）" },
              { value: 10, label: "10 页" },
            ]}
            onPick={(value) => onSave("cninfo.max_pages_per_query", value, "巨潮单次最大页数")}
          />
          <ClsTextRow
            label="巨潮 HTTP 代理"
            hint="可选，如 http://127.0.0.1:7890；留空直连，保存后重启控制台生效"
            value={String(settingValue(snapshot, "cninfo.proxy") ?? "")}
            placeholder="留空直连"
            disabled={disabled}
            onSave={(value) => onSave("cninfo.proxy", value, "巨潮代理地址")}
          />
        </div>
      )}
    </Panel>
  );
}

function SectorRatePanel({
  snapshot,
  disabled,
  onSave,
}: {
  snapshot: SettingsSnapshot | undefined;
  disabled: boolean;
  onSave: (key: string, value: unknown, label: string) => void;
}) {
  return (
    <Panel
      id="settings-sector"
      title="板块中心"
      hint="默认 5 秒串行、抖动、1 次重试、30 分钟冷却；修改需重启控制台生效；仅显式刷新/采集任务访问上游"
    >
      {!snapshot ? (
        <Skeleton className="h-24 w-full" />
      ) : (
        <div>
          <ClsNumberRow
            label="板块请求最小间隔"
            hint="相邻上游请求至少间隔；抖动只会在此基础上增加，不会缩短"
            value={Number(settingValue(snapshot, "sector.min_interval_ms") ?? 5000)}
            disabled={disabled}
            options={[
              { value: 5000, label: "5.0 秒（推荐）" },
              { value: 10000, label: "10.0 秒" },
              { value: 15000, label: "15.0 秒" },
              { value: 30000, label: "30.0 秒" },
            ]}
            onPick={(value) => onSave("sector.min_interval_ms", value, "板块请求间隔")}
          />
          <ClsNumberRow
            label="板块随机抖动"
            hint="在最小间隔上增加 0–N% 随机延迟，避免固定节奏"
            value={Number(settingValue(snapshot, "sector.jitter_percent") ?? 20)}
            disabled={disabled}
            options={[
              { value: 0, label: "关闭" },
              { value: 10, label: "10%" },
              { value: 20, label: "20%（推荐）" },
              { value: 30, label: "30%" },
            ]}
            onPick={(value) => onSave("sector.jitter_percent", value, "板块请求抖动")}
          />
          <ClsNumberRow
            label="板块失败重试次数"
            hint="仅对超时、连接失败和 5xx 重试；403/429/风控直接进入冷却"
            value={Number(settingValue(snapshot, "sector.max_retries") ?? 1)}
            disabled={disabled}
            options={[
              { value: 0, label: "不重试" },
              { value: 1, label: "1 次（推荐）" },
              { value: 2, label: "2 次" },
            ]}
            onPick={(value) => onSave("sector.max_retries", value, "板块重试次数")}
          />
          <ClsNumberRow
            label="板块重试基础延迟"
            hint="第 N 次重试等待基础延迟，并叠加限流间隔"
            value={Number(settingValue(snapshot, "sector.retry_base_delay_ms") ?? 2000)}
            disabled={disabled}
            options={[
              { value: 1000, label: "1.0 秒" },
              { value: 2000, label: "2.0 秒（推荐）" },
              { value: 5000, label: "5.0 秒" },
            ]}
            onPick={(value) => onSave("sector.retry_base_delay_ms", value, "板块重试延迟")}
          />
          <ClsNumberRow
            label="板块错误冷却时间"
            hint="403、429、风控页或重试耗尽后，该时间内不再请求"
            value={Number(settingValue(snapshot, "sector.cooldown_seconds") ?? 1800)}
            disabled={disabled}
            options={[
              { value: 300, label: "5 分钟" },
              { value: 900, label: "15 分钟" },
              { value: 1800, label: "30 分钟（推荐）" },
              { value: 3600, label: "60 分钟" },
            ]}
            onPick={(value) => onSave("sector.cooldown_seconds", value, "板块冷却时间")}
          />
          <ClsNumberRow
            label="板块请求超时"
            hint="单次上游请求的连接与读取总超时"
            value={Number(settingValue(snapshot, "sector.timeout_ms") ?? 15000)}
            disabled={disabled}
            options={[
              { value: 8000, label: "8 秒" },
              { value: 15000, label: "15 秒（推荐）" },
              { value: 30000, label: "30 秒" },
            ]}
            onPick={(value) => onSave("sector.timeout_ms", value, "板块请求超时")}
          />
          <ClsNumberRow
            label="板块单次操作预算"
            hint="单次手动刷新或采集任务的总时间上限；超限后停止继续请求"
            value={Number(settingValue(snapshot, "sector.operation_budget_ms") ?? 90000)}
            disabled={disabled}
            options={[
              { value: 30000, label: "30 秒" },
              { value: 60000, label: "60 秒" },
              { value: 90000, label: "90 秒（推荐）" },
              { value: 180000, label: "180 秒" },
            ]}
            onPick={(value) =>
              onSave("sector.operation_budget_ms", value, "板块单次操作预算")
            }
          />
          <ClsNumberRow
            label="单次最多板块数"
            hint="单次采集任务处理的板块上限，避免无限翻页"
            value={Number(settingValue(snapshot, "sector.max_sectors_per_run") ?? 20)}
            disabled={disabled}
            options={[
              { value: 10, label: "10 个" },
              { value: 20, label: "20 个（推荐）" },
              { value: 50, label: "50 个" },
              { value: 100, label: "100 个" },
            ]}
            onPick={(value) => onSave("sector.max_sectors_per_run", value, "单次最多板块数")}
          />
        </div>
      )}
    </Panel>
  );
}


function LlmPanel({
  snapshot,
  disabled,
  onSave,
}: {
  snapshot: SettingsSnapshot | undefined;
  disabled: boolean;
  onSave: (key: string, value: unknown, label: string) => void;
}) {
  const status = useLlmStatus();
  const test = useTestLlmConnection();
  const calls = useLlmCallLogs(8);
  const enabled = Boolean(settingValue(snapshot, "decision.llm.enabled"));
  return (
    <Panel
      id="settings-llm"
      title="LLM 增强（可选）"
      hint="OpenAI 兼容接口；默认关闭；API Key 只从环境变量读取"
    >
      {!snapshot ? (
        <Skeleton className="h-28 w-full" />
      ) : (
        <div>
          <div className="flex items-center gap-3 border-b border-line-soft py-2">
            <div className="min-w-0 flex-1">
              <p className="text-[12.5px] text-fg">启用外部模型</p>
              <p className="text-[11px] text-faint">
                用于研判稿与只读问答；关闭时全部保持本地确定性，不产生外部请求。
              </p>
            </div>
            <StatusSwitch
              checked={enabled}
              disabled={disabled}
              aria-label="启用外部模型"
              onCheckedChange={(next) => onSave("decision.llm.enabled", next, "LLM 增强")}
            />
          </div>
          <ClsTextRow
            label="模型地址（base_url）"
            hint="如 https://api.openai.com/v1 或本地 http://127.0.0.1:11434/v1；不含查询参数"
            value={String(settingValue(snapshot, "decision.llm.base_url") ?? "")}
            placeholder="https://api.openai.com/v1"
            disabled={disabled}
            onSave={(value) => onSave("decision.llm.base_url", value, "模型地址")}
          />
          <ClsTextRow
            label="模型名称"
            hint="如 gpt-4o-mini、deepseek-chat、qwen2.5；以服务商文档为准"
            value={String(settingValue(snapshot, "decision.llm.model") ?? "")}
            placeholder="gpt-4o-mini"
            disabled={disabled}
            onSave={(value) => onSave("decision.llm.model", value, "模型名称")}
          />
          <ClsNumberRow
            label="模型请求超时"
            hint="单次模型请求的连接与读取总超时；推理模型常超过 30 秒，建议 120 秒"
            value={Number(settingValue(snapshot, "decision.llm.timeout_ms") ?? 120000)}
            disabled={disabled}
            options={[
              { value: 15000, label: "15 秒" },
              { value: 30000, label: "30 秒" },
              { value: 60000, label: "60 秒" },
              { value: 120000, label: "120 秒（推荐）" },
            ]}
            onPick={(value) => onSave("decision.llm.timeout_ms", value, "模型请求超时")}
          />
          <ClsNumberRow
            label="最大输出 tokens"
            hint="限制单次回答长度；推理/多角色模型会先用一部分额度思考，建议 8192"
            value={Number(settingValue(snapshot, "decision.llm.max_tokens") ?? 8192)}
            disabled={disabled}
            options={[
              { value: 1024, label: "1024" },
              { value: 2048, label: "2048" },
              { value: 4096, label: "4096" },
              { value: 8192, label: "8192（推荐）" },
              { value: 16384, label: "16384" },
            ]}
            onPick={(value) => onSave("decision.llm.max_tokens", value, "最大输出 tokens")}
          />
          <ClsNumberRow
            label="模型请求最小间隔"
            hint="相邻模型请求至少间隔；与新闻/市场限流独立"
            value={Number(settingValue(snapshot, "decision.llm.min_interval_ms") ?? 1200)}
            disabled={disabled}
            options={[
              { value: 1200, label: "1.2 秒（推荐）" },
              { value: 2000, label: "2.0 秒" },
              { value: 3000, label: "3.0 秒" },
              { value: 5000, label: "5.0 秒" },
            ]}
            onPick={(value) => onSave("decision.llm.min_interval_ms", value, "模型请求间隔")}
          />
          <ClsNumberRow
            label="模型失败重试次数"
            hint="仅对 429、5xx、超时与连接失败重试；鉴权/参数错误不重试"
            value={Number(settingValue(snapshot, "decision.llm.max_retries") ?? 1)}
            disabled={disabled}
            options={[
              { value: 0, label: "不重试" },
              { value: 1, label: "1 次（推荐）" },
              { value: 2, label: "2 次" },
              { value: 3, label: "3 次" },
            ]}
            onPick={(value) => onSave("decision.llm.max_retries", value, "模型重试次数")}
          />
          <ClsTextRow
            label="模型 HTTP 代理"
            hint="可选，如 http://127.0.0.1:7890；留空直连"
            value={String(settingValue(snapshot, "decision.llm.proxy") ?? "")}
            placeholder="留空直连"
            disabled={disabled}
            onSave={(value) => onSave("decision.llm.proxy", value, "模型代理地址")}
          />
          <ClsNumberRow
            label="每日调用上限"
            hint="按 Asia/Shanghai 自然日统计；达到上限后当日不再发起模型请求"
            value={Number(settingValue(snapshot, "decision.llm.daily_call_limit") ?? 100)}
            disabled={disabled}
            options={[
              { value: 20, label: "20 次" },
              { value: 50, label: "50 次" },
              { value: 100, label: "100 次（推荐）" },
              { value: 200, label: "200 次" },
              { value: 500, label: "500 次" },
            ]}
            onPick={(value) => onSave("decision.llm.daily_call_limit", value, "每日调用上限")}
          />
          <ClsNumberRow
            label="每日 token 上限"
            hint="依据模型响应 usage 统计；推理/多角色调用 token 较多，建议 1M"
            value={Number(settingValue(snapshot, "decision.llm.daily_token_limit") ?? 1000000)}
            disabled={disabled}
            options={[
              { value: 100000, label: "100k" },
              { value: 500000, label: "500k" },
              { value: 1000000, label: "1M（推荐）" },
              { value: 5000000, label: "5M" },
            ]}
            onPick={(value) => onSave("decision.llm.daily_token_limit", value, "每日 token 上限")}
          />
          <ClsNumberRow
            label="失败冷却时间"
            hint="模型返回 429/5xx/超时/连接失败后，短时间内不再自动重试"
            value={Number(settingValue(snapshot, "decision.llm.cooldown_seconds") ?? 60)}
            disabled={disabled}
            options={[
              { value: 15, label: "15 秒" },
              { value: 30, label: "30 秒" },
              { value: 60, label: "60 秒（推荐）" },
              { value: 300, label: "300 秒" },
            ]}
            onPick={(value) => onSave("decision.llm.cooldown_seconds", value, "失败冷却时间")}
          />
          <ClsNumberRow
            label="上下文最大字符数"
            hint="研判/问答附带的本地新闻与市场缓存总长度上限；超出时返回 llm_context_too_large"
            value={Number(settingValue(snapshot, "decision.llm.context_max_chars") ?? 6000)}
            disabled={disabled}
            options={[
              { value: 3000, label: "3000" },
              { value: 6000, label: "6000（推荐）" },
              { value: 10000, label: "10000" },
              { value: 20000, label: "20000" },
            ]}
            onPick={(value) => onSave("decision.llm.context_max_chars", value, "上下文最大字符数")}
          />
          <ClsNumberRow
            label="单次附带新闻条数"
            hint="只读取已落库的本地新闻，不触发新闻采集或外部请求"
            value={Number(settingValue(snapshot, "decision.llm.news_max_items") ?? 8)}
            disabled={disabled}
            options={[
              { value: 4, label: "4 条" },
              { value: 8, label: "8 条（推荐）" },
              { value: 15, label: "15 条" },
              { value: 30, label: "30 条" },
            ]}
            onPick={(value) => onSave("decision.llm.news_max_items", value, "单次附带新闻条数")}
          />
          <div className="mt-2 flex flex-wrap items-center gap-2 text-[11px]">
            <Badge tone={status.data?.ready ? "ok" : "warn"}>
              {status.data?.ready ? "已就绪" : "未就绪"}
            </Badge>
            <Badge tone={status.data?.api_key_configured ? "ok" : "default"}>
              {status.data?.api_key_configured ? "API Key 已配置" : "API Key 未配置"}
            </Badge>
            <span className="text-faint">
              密钥环境变量：
              <code className="font-mono">{status.data?.api_key_env ?? "ETDX_LLM_API_KEY"}</code>
            </span>
            {status.data?.provider && (
              <span className="font-mono text-[10.5px] text-faint">{status.data.provider}</span>
            )}
            <Button
              size="sm"
              variant="ghost"
              disabled={test.isPending || !status.data?.ready}
              onClick={() =>
                test.mutate(undefined, {
                  onSuccess: (result) =>
                    notify(`连接成功：${result.model} · ${result.latency_ms} ms`, "ok"),
                  onError: () => notify("连接测试失败", "err"),
                })
              }
            >
              {test.isPending ? "测试中…" : "测试连接"}
            </Button>
          </div>
          {status.data?.usage_today && (
            <p className="mt-1 text-[11px] text-faint">
              今日用量：{status.data.usage_today.calls} / {status.data.usage_today.daily_call_limit} 次 ·{" "}
              {status.data.usage_today.total_tokens} / {status.data.usage_today.daily_token_limit} tokens
              {(status.data.cooldown_remaining_seconds ?? 0) > 0 &&
                ` · 冷却剩余 ${status.data.cooldown_remaining_seconds}s`}
              {status.data.budget_exhausted ? " · 今日预算已用尽" : ""}
            </p>
          )}
          {test.isError && <ErrorLine error={test.error} />}
          {status.data?.error && (
            <p className="mt-1 text-[11px] text-warn">{status.data.error}</p>
          )}
          {calls.data?.items && calls.data.items.length > 0 && (
            <div className="mt-3 rounded-[3px] border border-line-soft px-3 py-2">
              <p className="text-[11px] font-medium text-fg">最近模型调用（仅元数据）</p>
              <ul className="mt-1.5 space-y-1">
                {calls.data.items.map((call) => (
                  <li
                    key={call.id}
                    className="flex flex-wrap items-center gap-2 font-mono text-[10.5px] text-muted"
                  >
                    <Badge tone={call.status === "ok" ? "ok" : "err"}>{call.status}</Badge>
                    <span className="text-fg">{call.task}</span>
                    <span>{call.model}</span>
                    <span>
                      {call.total_tokens} tokens · {call.duration_ms} ms
                    </span>
                    {call.error_code && <span className="text-warn">{call.error_code}</span>}
                    <span className="ml-auto text-faint">{call.created_at}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
          <p className="mt-1 text-[11px] leading-relaxed text-faint">
            密钥不会写入数据库或日志；请在启动控制台前设置环境变量（可由启动脚本或系统环境注入，例如加载被忽略的 .env；控制台不会自动读取 .env 文件）。
            模型输出仍需通过引用与政策校验，不改变本地规则、事实、门控或下单边界；调用日志只记录任务、模型、token 与耗时，不保存提示词、密钥或响应正文。
          </p>
        </div>
      )}
    </Panel>
  );
}

export function SettingsView() {
  const health = useHealth();
  const backups = useBackups();
  const settings = useSettings();
  const update = useUpdateSettings();
  const retention = useRetention();
  const updateRetention = useUpdateRetention();
  const security = useSecurity();
  const setRemote = useSetRemote();
  const rotate = useRotateToken();
  const restart = useRestartConsole();
  const [revealed, setRevealed] = useState<string | null>(null);
  const [restarting, setRestarting] = useState(false);
  /** 待恢复的备份文件；非空时展示二次确认，不直接覆盖数据库。 */
  const [restoreTarget, setRestoreTarget] = useState<string | null>(null);
  const createBackup = useCreateBackup();
  const restoreBackup = useRestoreBackup();
  const selfcheck = useSelfCheck();
  const selfcheckFix = useSelfCheckFix();

  useEffect(() => {
    const scrollToSection = () => {
      const hash = window.location.hash;
      const index = hash.indexOf("?");
      if (index < 0) return;
      const section = new URLSearchParams(hash.slice(index + 1)).get("section");
      if (!section) return;
      const target = document.getElementById(section);
      if (!target) return;
      const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
      target.scrollIntoView({ behavior: reduced ? "auto" : "smooth", block: "start" });
    };
    scrollToSection();
    window.addEventListener("hashchange", scrollToSection);
    return () => window.removeEventListener("hashchange", scrollToSection);
  }, []);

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

  const restartConsole = () => {
    setRestarting(true);
    restart.mutate(undefined, {
      onSuccess: (result) => {
        notify("正在重启控制台，页面会自动恢复…", "ok");
        void (async () => {
          if (await waitForConsole(result.port)) {
            // Cookie 不区分端口：端口没变就刷新，变了就带过去。
            if (result.port === Number(window.location.port)) {
              window.location.reload();
            } else {
              window.location.assign(`${consoleBase(result.port)}/`);
            }
            return;
          }
          setRestarting(false);
          notify("控制台没有在预期时间内回来，请查看终端输出", "err");
        })();
      },
      onError: (error) => {
        setRestarting(false);
        notify(String(error), "err");
      },
    });
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="08 / 设置"
        title="设置"
        note="全部点选，不用手填。改完即时生效，标注“重启”的除外。"
        actions={
          <div className="flex items-center gap-2">
            {snapshot?.restart_pending && <Badge tone="warn">有设置等待重启</Badge>}
            <Button size="sm" variant="ghost" disabled={restarting} onClick={restartConsole}>
              {restarting ? "重启中…" : "重启控制台"}
            </Button>
          </div>
        }
      />

      <ErrorLine error={settings.isError ? settings.error : null} />
      <ErrorLine error={retention.isError ? retention.error : null} />
      <ErrorLine error={update.isError ? update.error : null} />
      <ErrorLine error={updateRetention.isError ? updateRetention.error : null} />
      <ErrorLine error={security.isError ? security.error : null} />

      <div className="flex flex-wrap items-center gap-2 rounded-[4px] border border-line bg-panel px-3 py-2">
        <span className="font-mono text-[10px] tracking-[0.14em] text-faint uppercase">设置分区</span>
        {[
          ["数据与通用", "settings-general"],
          ["新闻限流", "settings-cls-rate"],
          ["市场雷达", "settings-market"],
          ["巨潮限流", "settings-cninfo-rate"],
          ["板块中心", "settings-sector"],
          ["LLM 增强", "settings-llm"],
          ["备份恢复", "settings-backup"],
          ["运行自检", "settings-selfcheck"],
        ].map(([label, id]) => (
          <button
            key={id}
            type="button"
            onClick={() => document.getElementById(id)?.scrollIntoView({ behavior: "smooth", block: "start" })}
            className="rounded-full border border-line px-2.5 py-1 text-[11px] text-muted transition-colors hover:border-primary hover:bg-primary/5 hover:text-fg"
          >
            {label}
          </button>
        ))}
        <span className="ml-auto text-[11px] text-faint">修改后即时保存；标注重启项的需重启控制台</span>
      </div>

      <div id="settings-general" className="grid scroll-mt-4 grid-cols-2 gap-4 max-xl:grid-cols-1">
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
                  onClick={() => notify("自动备份按计划执行；需要立刻备份请用下方「备份与恢复」", "ok")}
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

        <Panel title="访问" hint="默认只允许本机">
          {!security.data ? (
            <Skeleton className="h-24 w-full" />
          ) : (
            <div className="space-y-3">
              <div className="flex items-center gap-3">
                <div className="min-w-0 flex-1">
                  <p className="text-[12.5px] text-fg">允许局域网访问</p>
                  <p className="text-[11px] text-faint">
                    打开后，同一网络的设备可以用浏览器访问；必须先有访问令牌。
                  </p>
                </div>
                <StatusSwitch
                  checked={security.data.remote}
                  disabled={setRemote.isPending}
                  aria-label="允许局域网访问"
                  onCheckedChange={(remote) =>
                    setRemote.mutate(remote, {
                      onSuccess: (result) => {
                        if (result.token) setRevealed(result.token);
                        notify(remote ? "已保存，重启后生效" : "已关闭局域网，重启后生效", "ok");
                      },
                      onError: (error) => notify(String(error), "err"),
                    })
                  }
                />
              </div>

              <div className="flex flex-wrap items-center gap-2 text-[11.5px]">
                <Badge tone={security.data.active_remote ? "run" : "default"}>
                  {security.data.active_remote ? "当前已对局域网开放" : "当前仅本机"}
                </Badge>
                {security.data.requires_restart && <Badge tone="warn">重启后生效</Badge>}
                <span className="text-faint">端口 {security.data.port}</span>
                <span className="text-faint">{security.data.token_set ? "令牌已设置" : "还没有令牌"}</span>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={rotate.isPending}
                  onClick={() =>
                    rotate.mutate(undefined, {
                      onSuccess: (result) => {
                        setRevealed(result.token);
                        notify("已生成新令牌，旧令牌立即失效", "ok");
                      },
                      onError: (error) => notify(String(error), "err"),
                    })
                  }
                >
                  重新生成令牌
                </Button>
              </div>

              {revealed && (
                <div className="rounded-[3px] border border-primary/40 bg-primary/5 p-2">
                  <p className="text-[11px] text-primary">令牌只显示一次，请立即保存：</p>
                  <div className="mt-1 flex items-center gap-2">
                    <code className="min-w-0 flex-1 truncate font-mono text-[11px] text-fg">
                      {revealed}
                    </code>
                    <Button size="sm" variant="ghost" onClick={() => copyText(revealed)}>
                      复制
                    </Button>
                  </div>
                  <p className="mt-1 text-[10.5px] break-all text-faint">
                    首次访问：http://本机局域网IP:{security.data.port}/?token={revealed}
                  </p>
                </div>
              )}

              <p className="text-[11px] text-faint">
                局域网模式通过 etdx console 启动生效；桌面窗口仍只监听本机。
              </p>
            </div>
          )}
        </Panel>
        <NewsRatePanel
          config={CLS_RATE_CONFIG}
          snapshot={snapshot}
          disabled={update.isPending}
          onSave={saveSetting}
        />
        <NewsRatePanel
          config={SINA_RATE_CONFIG}
          snapshot={snapshot}
          disabled={update.isPending}
          onSave={saveSetting}
        />
        <Panel
          id="settings-market"
          title="市场雷达"
          hint="情绪/板块/涨跌停池/人气榜/开盘啦/财联社风口/东财异动共用同一限流器，修改后需重启控制台生效"
        >
          {!snapshot ? (
            <Skeleton className="h-24 w-full" />
          ) : (
            <div>
              <ClsNumberRow
                label="市场雷达请求最小间隔"
                hint="财联社、东方财富、同花顺共用；相邻请求至少间隔，抖动只会在此基础上增加"
                value={Number(settingValue(snapshot, "market.min_interval_ms") ?? 1200)}
                disabled={update.isPending}
                options={[
                  { value: 800, label: "0.8 秒" },
                  { value: 1000, label: "1.0 秒" },
                  { value: 1200, label: "1.2 秒（推荐）" },
                  { value: 1500, label: "1.5 秒" },
                  { value: 2000, label: "2.0 秒" },
                  { value: 3000, label: "3.0 秒" },
                ]}
                onPick={(value) =>
                  saveSetting("market.min_interval_ms", value, "市场雷达请求间隔")
                }
              />
              <ClsNumberRow
                label="市场雷达随机抖动"
                hint="在最小间隔上增加 0–N% 的随机延迟，避免固定节奏"
                value={Number(settingValue(snapshot, "market.jitter_percent") ?? 15)}
                disabled={update.isPending}
                options={[
                  { value: 0, label: "关闭" },
                  { value: 10, label: "10%" },
                  { value: 15, label: "15%（推荐）" },
                  { value: 25, label: "25%" },
                ]}
                onPick={(value) =>
                  saveSetting("market.jitter_percent", value, "市场雷达请求抖动")
                }
              />
              <ClsNumberRow
                label="市场雷达失败重试次数"
                hint="仅对超时、连接失败和 5xx 重试；429/403 直接进入冷却"
                value={Number(settingValue(snapshot, "market.max_retries") ?? 2)}
                disabled={update.isPending}
                options={[
                  { value: 0, label: "不重试" },
                  { value: 1, label: "1 次" },
                  { value: 2, label: "2 次（推荐）" },
                  { value: 3, label: "3 次" },
                ]}
                onPick={(value) =>
                  saveSetting("market.max_retries", value, "市场雷达重试次数")
                }
              />
              <ClsNumberRow
                label="市场雷达重试基础延迟"
                hint="第 N 次重试等待基础延迟 × 2^N，并叠加限流间隔"
                value={Number(settingValue(snapshot, "market.retry_base_delay_ms") ?? 2000)}
                disabled={update.isPending}
                options={[
                  { value: 500, label: "0.5 秒" },
                  { value: 1000, label: "1.0 秒" },
                  { value: 2000, label: "2.0 秒（推荐）" },
                  { value: 4000, label: "4.0 秒" },
                ]}
                onPick={(value) =>
                  saveSetting("market.retry_base_delay_ms", value, "市场雷达重试延迟")
                }
              />
              <ClsNumberRow
                label="市场雷达错误冷却时间"
                hint="403、429 或重试耗尽后，该时间内不再请求"
                value={Number(settingValue(snapshot, "market.cooldown_seconds") ?? 900)}
                disabled={update.isPending}
                options={[
                  { value: 300, label: "5 分钟" },
                  { value: 600, label: "10 分钟" },
                  { value: 900, label: "15 分钟（推荐）" },
                  { value: 1800, label: "30 分钟" },
                ]}
                onPick={(value) =>
                  saveSetting("market.cooldown_seconds", value, "市场雷达冷却时间")
                }
              />
              <ClsNumberRow
                label="市场雷达请求超时"
                hint="单次请求的连接与读取总超时；超时后按重试策略处理"
                value={Number(settingValue(snapshot, "market.timeout_ms") ?? 8000)}
                disabled={update.isPending}
                options={[
                  { value: 3000, label: "3 秒" },
                  { value: 5000, label: "5 秒" },
                  { value: 8000, label: "8 秒（推荐）" },
                  { value: 15000, label: "15 秒" },
                  { value: 30000, label: "30 秒" },
                ]}
                onPick={(value) =>
                  saveSetting("market.timeout_ms", value, "市场雷达请求超时")
                }
              />
              <ClsTextRow
                label="市场雷达 HTTP 代理"
                hint="可选，如 http://127.0.0.1:7890；留空直连，保存后重启控制台生效"
                value={String(settingValue(snapshot, "market.proxy") ?? "")}
                placeholder="留空直连"
                disabled={update.isPending}
                onSave={(value) => saveSetting("market.proxy", value, "市场雷达代理地址")}
              />
            </div>
          )}
        </Panel>
      </div>

      <CninfoRatePanel
        snapshot={snapshot}
        disabled={update.isPending}
        onSave={saveSetting}
      />
      <SectorRatePanel
        snapshot={snapshot}
        disabled={update.isPending}
        onSave={saveSetting}
      />
      <LlmPanel
        snapshot={snapshot}
        disabled={update.isPending}
        onSave={saveSetting}
      />

      <Panel
        id="settings-backup"
        title="备份与恢复"
        hint={backups.data ? `${backups.data.backups.length} 份` : "恢复会用备份覆盖当前数据库"}
        actions={
          <Button
            size="sm"
            variant="outline"
            disabled={createBackup.isPending}
            onClick={() => createBackup.mutate("")}
          >
            {createBackup.isPending ? "备份中…" : "立即备份"}
          </Button>
        }
        bodyClassName="p-0"
      >
        <ErrorLine
          error={createBackup.isError ? createBackup.error : backups.isError ? backups.error : null}
        />

        {restoreTarget && (
          <div className="border-b border-up/30 bg-up/5 px-3.5 py-2">
            <p className="text-[11.5px] text-fg">
              将用 <span className="font-mono">{restoreTarget}</span> 覆盖当前数据库；恢复前会自动再备份一份，但之后写入的数据会丢失。
            </p>
            <div className="mt-1.5 flex items-center gap-2">
              <Button
                size="sm"
                variant="danger"
                disabled={restoreBackup.isPending}
                onClick={() =>
                  restoreBackup.mutate(restoreTarget, {
                    onSuccess: () => setRestoreTarget(null),
                  })
                }
              >
                {restoreBackup.isPending ? "恢复中…" : "确认恢复"}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setRestoreTarget(null)}>
                取消
              </Button>
            </div>
          </div>
        )}

        {backups.isLoading && <Skeleton className="mx-3.5 my-3 h-5" />}
        {backups.data?.backups.length === 0 && (
          <p className="px-3.5 py-4 text-[12px] text-muted">
            还没有备份。点右上角「立即备份」先存一份。
          </p>
        )}
        {backups.data && backups.data.backups.length > 0 && (
          <>
            <div className="divide-y divide-line-soft/60">
              {backups.data.backups.slice(0, 6).map((file) => (
                <div key={file.name} className="flex items-center gap-3 px-3.5 py-1.5">
                  <div className="min-w-0 flex-1">
                    <p className="truncate font-mono text-[12px] text-fg">{file.name}</p>
                    <p className="font-mono text-[10.5px] text-faint">
                      {formatBytes(file.bytes)} ·{" "}
                      {formatDateTime(new Date(file.modified * 1000).toISOString())}
                    </p>
                  </div>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={restoreBackup.isPending}
                    onClick={() => setRestoreTarget(file.name)}
                  >
                    恢复
                  </Button>
                </div>
              ))}
            </div>
            {backups.data.backups.length > 6 && (
              <p className="px-3.5 py-2 text-[11px] text-faint">
                只显示最近 6 份，完整列表在「运维与日志」页。
              </p>
            )}
          </>
        )}

        <ErrorLine error={restoreBackup.isError ? restoreBackup.error : null} />
      </Panel>

      <Panel
        id="settings-selfcheck"
        title="运行自检"
        hint={
          selfcheck.data
            ? selfcheck.data.ok
              ? "全部正常"
              : "有问题可以一键修复"
            : "检查数据库、数据源与备份"
        }
        actions={
          <Button
            size="sm"
            variant="ghost"
            disabled={selfcheck.isFetching}
            onClick={() => selfcheck.refetch()}
          >
            {selfcheck.isFetching ? "检查中…" : "重新检查"}
          </Button>
        }
        bodyClassName="p-0"
      >
        <ErrorLine error={selfcheck.isError ? selfcheck.error : null} />
        {selfcheck.isLoading && <Skeleton className="mx-3.5 my-3 h-5" />}
        {selfcheck.data?.items.map((item) => (
          <div
            key={item.id}
            className="flex flex-wrap items-center gap-2 border-b border-line-soft/60 px-3.5 py-2 text-[12px] last:border-b-0"
          >
            <Badge tone={item.status === "ok" ? "ok" : item.status === "warn" ? "warn" : "err"}>
              {item.status === "ok" ? "正常" : item.status === "warn" ? "提醒" : "异常"}
            </Badge>
            <span className="text-fg">{item.label}</span>
            <span className="text-muted">{item.detail}</span>
            {item.hint && <span className="text-[11px] text-faint">{item.hint}</span>}
            {item.fix && (
              <Button
                size="sm"
                variant="ghost"
                className="ml-auto"
                disabled={selfcheckFix.isPending}
                onClick={() =>
                  selfcheckFix.mutate(item.fix!, {
                    onSuccess: (result) => notify(result.message, "ok"),
                    onError: (error) => notify(String(error), "err"),
                  })
                }
              >
                修复
              </Button>
            )}
          </div>
        ))}
        <ErrorLine error={selfcheckFix.isError ? selfcheckFix.error : null} />
      </Panel>
    </div>
  );
}
