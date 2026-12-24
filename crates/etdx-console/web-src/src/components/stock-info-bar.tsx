import { useState } from "react";
import { Star } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ProvenanceTag } from "@/components/provenance-tag";
import { notify } from "@/components/toast";
import { useLocalQuote, staleDays } from "@/api/stock-workbench";
import { useAddWatchCode, useRemoveWatchCode, useWatchlist } from "@/api/watchlist";
import {
  addResearchItem,
  loadResearchGroups,
  saveResearchGroups,
} from "@/api/research-watchlist";
import type { StockProfile } from "@/api/stocks";
import { formatDateTime } from "@/lib/format";
import { errorText } from "@/lib/errors";

const STALE_F10_DAYS = 7;

function changePercent(price: number | null | undefined, preClose: number | null | undefined): number | null {
  if (price === null || price === undefined || preClose === null || preClose === undefined || preClose <= 0) {
    return null;
  }
  return ((price - preClose) / preClose) * 100;
}

function toneOf(value: number | null): "text-up" | "text-down" | "text-muted" {
  if (value === null || value === 0) return "text-muted";
  return value > 0 ? "text-up" : "text-down";
}

export function StockInfoBar({
  code,
  name,
  profile,
}: {
  code: string;
  name?: string | null;
  profile: StockProfile | null;
}) {
  const quote = useLocalQuote(code);
  const watchlist = useWatchlist();
  const addWatch = useAddWatchCode();
  const removeWatch = useRemoveWatchCode();
  const [researchAdded, setResearchAdded] = useState(() =>
    loadResearchGroups().some((group) =>
      group.items.some((item) => item.code.toLowerCase() === code.toLowerCase()),
    ),
  );

  const addResearch = () => {
    const groups = loadResearchGroups();
    const target = groups[0];
    if (!target) return;
    if (target.items.some((item) => item.code.toLowerCase() === code.toLowerCase())) {
      setResearchAdded(true);
      notify(`已在研究自选「${target.name}」中`, "ok");
      return;
    }
    saveResearchGroups(
      addResearchItem(groups, target.id, { code, name: profile?.name ?? name ?? null }),
    );
    setResearchAdded(true);
    notify(`已加入研究自选「${target.name}」`, "ok");
  };

  const quoteRow = quote.data ?? null;
  const change = changePercent(quoteRow?.price, quoteRow?.pre_close);
  const watched = (watchlist.data?.codes ?? []).some(
    (item) => item.code.toLowerCase() === code.toLowerCase(),
  );
  const profileAge = staleDays(profile?.fetched_at);
  const f10Stale = profileAge !== null && profileAge > STALE_F10_DAYS;
  const themes = (profile?.themes ?? []).slice(0, 2);
  const displayName = profile?.name ?? name ?? "名称未知";

  const toggleWatch = () => {
    if (watched) {
      removeWatch.mutate(code, {
        onSuccess: () => notify(`已从行情自选移除 ${code}`, "ok"),
        onError: (error) => notify(errorText(error), "err"),
      });
      return;
    }
    addWatch.mutate(
      { code },
      {
        onSuccess: () => notify(`已加入行情自选 ${code}`, "ok"),
        onError: (error) => notify(errorText(error), "err"),
      },
    );
  };

  return (
    <section
      aria-label="个股抬头"
      className="rounded-[4px] border border-line bg-panel px-4 py-3.5"
    >
      <div className="flex flex-wrap items-baseline gap-x-3 gap-y-2">
        <h2 className="font-display text-[28px] leading-tight font-semibold tracking-[-0.015em] text-fg">
          {displayName}
        </h2>
        <span className="font-mono text-[12px] text-faint">{code}</span>
        <span className={`font-display text-[22px] font-semibold tabular-nums ${toneOf(change)}`}>
          {quoteRow?.price === null || quoteRow?.price === undefined
            ? "—"
            : quoteRow.price.toFixed(2)}
        </span>
        <span className={`font-mono text-[12.5px] tabular-nums ${toneOf(change)}`}>
          {change === null ? "—" : `${change > 0 ? "+" : ""}${change.toFixed(2)}%`}
        </span>
        <span className="font-mono text-[10.5px] text-faint">
          {quoteRow ? `行情 ${formatDateTime(quoteRow.ts)}` : "本地暂无最新快照"}
        </span>
      </div>

      <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
        {profile?.market && <Badge>{profile.market}</Badge>}
        {profile?.stock_type && <Badge>{profile.stock_type}</Badge>}
        {profile?.industry_name && <Badge>{profile.industry_name}</Badge>}
        {themes.map((theme) => (
          <Badge key={`${theme.topic_id}-${theme.topic_name}`}>{theme.topic_name}</Badge>
        ))}
        {!profile && <Badge tone="warn">本地无 F10 画像</Badge>}
        {profile && f10Stale && <Badge tone="warn">F10 较旧 &gt;7天</Badge>}
        {watched && <Badge tone="ok">已在行情自选</Badge>}
      </div>

      <div className="mt-2.5 flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          variant={watched ? "outline" : "primary"}
          disabled={addWatch.isPending || removeWatch.isPending}
          onClick={toggleWatch}
        >
          <Star size={13} fill={watched ? "currentColor" : "none"} />
          {watched ? "移出行情自选" : "加入行情自选"}
        </Button>
        <Button
          size="sm"
          variant="outline"
          onClick={addResearch}
        >
          {researchAdded ? "已在研究自选" : "加入研究自选"}
        </Button>
        {profile ? (
          <ProvenanceTag
            source={profile.source}
            fetchedAt={profile.fetched_at}
            stale={f10Stale}
          />
        ) : (
          <span className="text-[11px] text-faint">
            画像未入库；不会自动触网补数，去采集 F10 后再查看。
          </span>
        )}
        {profileAge !== null && (
          <span className="font-mono text-[10.5px] text-faint">
            F10 抓取距今 {profileAge} 天
          </span>
        )}
        <a
          href={`#/sectors?q=${encodeURIComponent(profile?.industry_name ?? displayName)}`}
          className="text-[11px] text-muted hover:text-primary hover:underline"
        >
          查所属板块 →
        </a>
        <a
          href={`#/cninfo?code=${encodeURIComponent(code)}&from=data`}
          className="text-[11px] text-muted hover:text-primary hover:underline"
        >
          巨潮公告 →
        </a>
      </div>
    </section>
  );
}
