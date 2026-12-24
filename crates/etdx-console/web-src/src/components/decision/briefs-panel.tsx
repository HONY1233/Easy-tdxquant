import { useState } from "react";
import { EmptyState, ErrorLine, Panel } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { StatusSwitch } from "@/components/status";
import { notify } from "@/components/toast";
import { useBriefList, useCreateBrief } from "@/api/decision";
import type { BriefKind, DecisionBrief } from "@/api/decision";
import { settingValue, useSettings, useUpdateSettings } from "@/api/settings";
import { AiProviderBar } from "@/components/decision/ai-provider-bar";
import { formatDateTime } from "@/lib/format";
import { parseStockCodes } from "@/lib/decision";

function kindLabel(kind: BriefKind): string {
  return kind === "post_close" ? "盘后复盘" : "盘前简报";
}

function providerLabel(provider: string): string {
  return provider === "local_deterministic" ? "本地确定性" : provider;
}

function citationLabel(raw: string): string {
  if (raw.startsWith("rule:")) return `规则 ${raw.slice(5)}`;
  if (raw.startsWith("field:")) return `字段 ${raw.slice(6)}`;
  if (raw.startsWith("gate:")) return `硬门 ${raw.slice(5)}`;
  if (raw.startsWith("skipped:")) return `跳过 ${raw.slice(8)}`;
  if (raw.startsWith("news:")) return `新闻 #${raw.slice(5)}`;
  if (raw.startsWith("market:")) return `市场 ${raw.slice(7)}`;
  if (raw.startsWith("sector:")) return `板块 ${raw.slice(7)}`;
  if (raw.startsWith("stock:")) {
    const [, code, section] = raw.split(":");
    return `个股 ${code ?? ""} ${section ?? ""}`.trim();
  }
  return raw;
}

function settingHour(value: unknown, fallback: number): number {
  const parsed = Number(value);
  return Number.isInteger(parsed) && parsed >= 0 && parsed <= 23 ? parsed : fallback;
}

function BriefRow({
  brief,
  active,
  onSelect,
}: {
  brief: DecisionBrief;
  active: boolean;
  onSelect: () => void;
}) {
  return (
    <li>
      <button
        type="button"
        onClick={onSelect}
        aria-pressed={active}
        className={`w-full rounded-[3px] border px-2.5 py-2 text-left text-[11.5px] transition-colors ${
          active
            ? "border-primary bg-primary/10 text-fg"
            : "border-line-soft bg-raised/30 text-muted hover:border-line hover:text-fg"
        }`}
      >
        <span className="flex flex-wrap items-center gap-2">
          <Badge tone={brief.kind === "post_close" ? "run" : "default"}>
            {kindLabel(brief.kind)}
          </Badge>
          <span className="font-mono text-[11px] text-fg">{brief.brief_date}</span>
          <span className="ml-auto font-mono text-[10.5px] text-faint">#{brief.id}</span>
        </span>
        <span className="mt-1 block truncate text-[11.5px] text-fg">{brief.title}</span>
        <span className="mt-0.5 block font-mono text-[10.5px] text-faint">
          基准交易日 {brief.decision_trade_date} · {formatDateTime(brief.created_at)}
        </span>
      </button>
    </li>
  );
}

function BriefDetail({ brief }: { brief: DecisionBrief }) {
  return (
    <Panel
      title={brief.title}
      hint={`${kindLabel(brief.kind)} · 基准交易日 ${brief.decision_trade_date}`}
      actions={
        <Badge tone={brief.provider === "local_deterministic" ? "run" : "warn"}>
          {providerLabel(brief.provider)}
        </Badge>
      }
    >
      <div className="space-y-3">
        <div className="rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
          {brief.disclaimer}
        </div>
        <p className="text-[11px] text-faint">
          简报日期 <span className="font-mono text-muted">{brief.brief_date}</span> · 生成时间{" "}
          <span className="font-mono text-muted">{formatDateTime(brief.created_at)}</span> · 规则{" "}
          <span className="font-mono text-muted">{brief.rule_version}</span> / 参数{" "}
          <span className="font-mono text-muted">{brief.param_version}</span> · Provider{" "}
          <span className="font-mono text-muted">{brief.provider}</span>
        </p>
        {brief.citations.length > 0 && (
          <div className="flex flex-wrap gap-1">
            {brief.citations.map((citation) => (
              <span
                key={citation}
                title={citation}
                className="inline-flex rounded-[2px] border border-line-soft px-1.5 font-mono text-[10.5px] text-muted"
              >
                {citationLabel(citation)}
              </span>
            ))}
          </div>
        )}
        <pre className="rounded-[3px] border border-line-soft bg-raised/25 px-3 py-2.5 font-sans text-[12px] leading-relaxed whitespace-pre-wrap text-fg">
          {brief.body}
        </pre>
      </div>
    </Panel>
  );
}

export function BriefsPanel({ date }: { date: string }) {
  const list = useBriefList();
  const create = useCreateBrief();
  const settings = useSettings();
  const updateSettings = useUpdateSettings();
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [useExternalModel, setUseExternalModel] = useState(false);
  const [includeNews, setIncludeNews] = useState(false);
  const [includeMarket, setIncludeMarket] = useState(false);
  const [includeSectors, setIncludeSectors] = useState(false);
  const [includeStock, setIncludeStock] = useState(false);
  const [stockCodesInput, setStockCodesInput] = useState("");
  const stockCodes = parseStockCodes(stockCodesInput);
  const activeId = selectedId ?? list.data?.items[0]?.id ?? null;
  const active = list.data?.items.find((item) => item.id === activeId) ?? null;

  const postEnabled = Boolean(settingValue(settings.data, "decision.brief.post_close_enabled"));
  const preEnabled = Boolean(settingValue(settings.data, "decision.brief.pre_open_enabled"));
  const postHour = settingHour(settingValue(settings.data, "decision.brief.post_close_hour"), 16);
  const preHour = settingHour(settingValue(settings.data, "decision.brief.pre_open_hour"), 8);
  const scheduledProvider =
    settingValue(settings.data, "decision.brief.provider") === "openai_compatible"
      ? "openai_compatible"
      : "local_deterministic";

  const saveSetting = (key: string, value: unknown, label: string) => {
    updateSettings.mutate(
      { [key]: value },
      {
        onSuccess: () => notify(`${label}已保存`, "ok"),
        onError: () => notify(`${label}保存失败`, "err"),
      },
    );
  };

  const generate = (kind: BriefKind) => {
    create.mutate(
      {
        kind,
        date: date || undefined,
        ...(useExternalModel
          ? {
              provider: "openai_compatible" as const,
              ...(includeNews ? { include_news: true } : {}),
              ...(includeMarket ? { include_market: true } : {}),
              ...(includeSectors ? { include_sectors: true } : {}),
              ...(includeStock
                ? {
                    include_stock: true,
                    ...(stockCodes.length > 0 ? { stock_codes: stockCodes } : {}),
                  }
                : {}),
            }
          : {}),
      },
      {
        onSuccess: (result) => {
          setSelectedId(result.brief.id);
          if (result.fallback) notify("外部模型不可用，已按本地确定性生成", "err");
          else if (result.reused) notify("同日同版本简报已存在，复用既有记录", "ok");
        },
      },
    );
  };

  return (
    <div className="space-y-4">
      <Panel title="盘后复盘 / 盘前简报" hint="默认本地确定性；可选外部模型增强；定时失败自动回退本地">
        <div className="mb-3 rounded-[3px] border border-primary-dim bg-primary/5 px-3 py-2 text-[11.5px] leading-relaxed text-primary">
          简报只复述确定性规则输出与证据缺口，并追加保存；外部模型补充必须通过引用与政策校验，不改规则/参数/门控，
          不预测行情、不构成投资建议、不提供交易指令。定时生成默认关闭。
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            onClick={() => generate("post_close")}
            disabled={create.isPending}
          >
            {create.isPending ? "生成中…" : "生成盘后复盘"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            onClick={() => generate("pre_open")}
            disabled={create.isPending}
          >
            生成盘前简报
          </Button>
          <label className="flex items-center gap-1.5 text-[11px] text-muted">
            <input
              type="checkbox"
              checked={useExternalModel}
              onChange={(event) => setUseExternalModel(event.target.checked)}
              disabled={create.isPending}
            />
            使用外部模型（失败不回退）
          </label>
          <label className="flex items-center gap-1.5 text-[11px] text-muted">
            <input
              type="checkbox"
              checked={includeNews}
              onChange={(event) => setIncludeNews(event.target.checked)}
              disabled={create.isPending || !useExternalModel}
            />
            附本地新闻
          </label>
          <label className="flex items-center gap-1.5 text-[11px] text-muted">
            <input
              type="checkbox"
              checked={includeMarket}
              onChange={(event) => setIncludeMarket(event.target.checked)}
              disabled={create.isPending || !useExternalModel}
            />
            附市场缓存
          </label>
          <label className="flex items-center gap-1.5 text-[11px] text-muted">
            <input
              type="checkbox"
              checked={includeSectors}
              onChange={(event) => setIncludeSectors(event.target.checked)}
              disabled={create.isPending || !useExternalModel}
            />
            简报附本地板块事实
          </label>
          <label className="flex items-center gap-1.5 text-[11px] text-muted">
            <input
              type="checkbox"
              checked={includeStock}
              onChange={(event) => setIncludeStock(event.target.checked)}
              disabled={create.isPending || !useExternalModel}
            />
            简报附本地个股事实
          </label>
          <Input
            aria-label="简报个股代码（最多 3 个）"
            value={stockCodesInput}
            onChange={(event) => setStockCodesInput(event.target.value)}
            disabled={create.isPending || !useExternalModel || !includeStock}
            maxLength={40}
            placeholder="代码，如 000034"
            className="h-7 w-[150px] font-mono text-[11px]"
          />
          <span className="text-[10.5px] text-faint">
            {date ? `目标/基准交易日 ${date}` : "未指定时取最新可用交易日"}
          </span>
        </div>
        <AiProviderBar className="mt-2" />

        <div className="mt-3 space-y-2 rounded-[3px] border border-line-soft px-3 py-2">
          <div className="flex flex-wrap items-center gap-2">
            <div className="min-w-0 flex-1">
              <p className="text-[12px] text-fg">自动盘后复盘</p>
              <p className="text-[10.5px] text-faint">
                交易日到点后生成；要求当日市场事实已落库，最多每天一条。
              </p>
            </div>
            <Select
              value={String(postHour)}
              disabled={updateSettings.isPending || !postEnabled}
              aria-label="盘后简报时间"
              className="h-7 text-[12px]"
              onChange={(event) =>
                saveSetting(
                  "decision.brief.post_close_hour",
                  Number(event.target.value),
                  "盘后简报时间",
                )
              }
            >
              {Array.from({ length: 24 }, (_, hour) => (
                <option key={hour} value={hour}>
                  {String(hour).padStart(2, "0")}:00
                </option>
              ))}
            </Select>
            <StatusSwitch
              checked={postEnabled}
              disabled={updateSettings.isPending || settings.isLoading}
              aria-label="启用自动盘后复盘"
              onCheckedChange={(enabled) =>
                saveSetting("decision.brief.post_close_enabled", enabled, "自动盘后复盘")
              }
            />
          </div>
          <div className="flex flex-wrap items-center gap-2 border-t border-line-soft pt-2">
            <div className="min-w-0 flex-1">
              <p className="text-[12px] text-fg">自动盘前简报</p>
              <p className="text-[10.5px] text-faint">
                仅上午 00:00–14:59 区间按点生成；使用最近可用基准交易日，不预测竞价。
              </p>
            </div>
            <Select
              value={String(preHour)}
              disabled={updateSettings.isPending || !preEnabled}
              aria-label="盘前简报时间"
              className="h-7 text-[12px]"
              onChange={(event) =>
                saveSetting(
                  "decision.brief.pre_open_hour",
                  Number(event.target.value),
                  "盘前简报时间",
                )
              }
            >
              {Array.from({ length: 24 }, (_, hour) => (
                <option key={hour} value={hour}>
                  {String(hour).padStart(2, "0")}:00
                </option>
              ))}
            </Select>
            <StatusSwitch
              checked={preEnabled}
              disabled={updateSettings.isPending || settings.isLoading}
              aria-label="启用自动盘前简报"
              onCheckedChange={(enabled) =>
                saveSetting("decision.brief.pre_open_enabled", enabled, "自动盘前简报")
              }
            />
          </div>
          <div className="flex flex-wrap items-center gap-2 border-t border-line-soft pt-2">
            <div className="min-w-0 flex-1">
              <p className="text-[12px] text-fg">定时简报生成方式</p>
              <p className="text-[10.5px] text-faint">
                外部模型不可用、未就绪或被校验拒绝时，自动回退本地确定性草稿。
              </p>
            </div>
            <Select
              value={scheduledProvider}
              disabled={updateSettings.isPending}
              aria-label="定时简报生成方式"
              className="h-7 text-[12px]"
              onChange={(event) =>
                saveSetting(
                  "decision.brief.provider",
                  event.target.value,
                  "定时简报生成方式",
                )
              }
            >
              <option value="local_deterministic">本地规则（默认）</option>
              <option value="openai_compatible">外部模型（失败回退本地）</option>
            </Select>
          </div>
          <p className="text-[10.5px] leading-relaxed text-faint">
            按 Asia/Shanghai 时间检查；仅跳过周末，不含交易所节假日历；调度器每 60 秒检查一次并去重。
          </p>
          {updateSettings.isError && <ErrorLine error={updateSettings.error} />}
        </div>
      </Panel>

      {create.isError && (
        <Panel title="生成简报失败">
          <ErrorLine error={create.error} />
        </Panel>
      )}

      {list.isError && (
        <Panel title="简报列表加载失败">
          <ErrorLine error={list.error} />
          <div className="mt-2">
            <Button size="sm" variant="ghost" onClick={() => void list.refetch()}>
              重试
            </Button>
          </div>
        </Panel>
      )}

      <div className="grid gap-4 xl:grid-cols-[300px_minmax(0,1fr)]">
        <Panel title="既有简报" hint={list.data ? `${list.data.total} 份` : undefined}>
          {list.isLoading ? (
            <div className="space-y-2">
              {Array.from({ length: 3 }).map((_, index) => (
                <Skeleton key={index} className="h-14 w-full" />
              ))}
            </div>
          ) : list.data && list.data.items.length === 0 ? (
            <EmptyState
              title="尚无本地简报"
              hint="点击「生成盘后复盘」或「生成盘前简报」；也可开启自动简报，由调度器按时追加。"
            />
          ) : list.data ? (
            <ul className="space-y-1.5">
              {list.data.items.map((brief) => (
                <BriefRow
                  key={brief.id}
                  brief={brief}
                  active={activeId === brief.id}
                  onSelect={() => setSelectedId(brief.id)}
                />
              ))}
            </ul>
          ) : null}
        </Panel>
        <div className="min-w-0">
          {active ? (
            <BriefDetail brief={active} />
          ) : list.data && list.data.items.length > 0 ? (
            <Panel title="简报详情">
              <EmptyState title="选择一份简报" hint="从左侧选择盘后复盘或盘前简报查看正文。" />
            </Panel>
          ) : null}
        </div>
      </div>
    </div>
  );
}
