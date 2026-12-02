// 接出：把“给谁用”放在前面，通道名（REST / WS / MCP）不出现。
// 每个开关对应一个真实设置；关闭后后端该组路由返回 404，不是只改界面。
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { StatusSwitch } from "@/components/status";
import { notify } from "@/components/toast";
import { useEgress, useEgressToggle } from "@/api/egress";

function copyText(text: string) {
  if (navigator.clipboard && window.isSecureContext) {
    navigator.clipboard
      .writeText(text)
      .then(() => notify("已复制，去粘贴吧", "ok"))
      .catch(() => notify("复制失败，请手动选择", "err"));
    return;
  }
  notify("当前环境不支持一键复制，请手动选择", "err");
}

function ChannelCard({
  title,
  note,
  enabled,
  pending,
  onToggle,
  children,
}: {
  title: string;
  note: string;
  enabled: boolean;
  pending: boolean;
  onToggle: (enabled: boolean) => void;
  children: React.ReactNode;
}) {
  return (
    <Panel className={enabled ? undefined : "opacity-75"}>
      <div className="flex items-start gap-2.5">
        <div className="min-w-0 flex-1">
          <h2 className="text-[13px] font-semibold text-fg">{title}</h2>
          <p className="mt-0.5 text-[11.5px] text-muted">{note}</p>
        </div>
        <StatusSwitch
          checked={enabled}
          disabled={pending}
          aria-label={`启用 ${title}`}
          onCheckedChange={onToggle}
        />
      </div>
      <div className="mt-3 space-y-2">{children}</div>
      <div className="mt-3 flex items-center gap-2">
        <Badge tone={enabled ? "ok" : "default"}>{enabled ? "已开启" : "已关闭"}</Badge>
        <span className="text-[11px] text-faint">只读，不会改动数据</span>
      </div>
    </Panel>
  );
}

function Address({ value, enabled }: { value: string; enabled: boolean }) {
  return (
    <div className="flex items-center gap-2 rounded-[3px] border border-line-soft bg-bg px-2 py-1.5">
      <code className="min-w-0 flex-1 truncate font-mono text-[11px] text-muted">{value}</code>
      <Button size="sm" variant="ghost" disabled={!enabled} onClick={() => copyText(value)}>
        复制
      </Button>
    </div>
  );
}

export function EgressView() {
  const egress = useEgress();
  const toggle = useEgressToggle();
  const data = egress.data;

  const enabledCount = data
    ? [data.rest, data.csv, data.stream, data.quotes, data.mcp].filter((channel) => channel.enabled)
        .length
    : 0;

  const change = (channel: "rest" | "csv" | "stream" | "quotes" | "mcp", enabled: boolean) =>
    toggle.mutate(
      { channel, enabled },
      {
        onSuccess: () => notify(enabled ? "接出已开启" : "接出已关闭", "ok"),
        onError: (error) => notify(String(error), "err"),
      },
    );

  const csvBase = data?.csv.base_url ?? "";
  const restBase = data?.rest.base_url ?? "";
  const quoteUrl = data?.quotes.url ?? "";

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="03 / 接出"
        title="把数据交给你的工具"
        note="打开开关，复制地址，粘到你平时用的软件里。接出永远是只读的，不会改动数据，也不会拖慢采集。"
        actions={
          data ? <Badge tone={enabledCount > 0 ? "ok" : "default"}>{enabledCount}/5 已开启</Badge> : undefined
        }
      />

      <ErrorLine error={egress.isError ? egress.error : null} />
      <ErrorLine error={toggle.isError ? toggle.error : null} />

      {!data && !egress.isError && (
        <div className="grid grid-cols-2 gap-4 max-xl:grid-cols-1">
          {[0, 1, 2, 3].map((index) => (
            <Panel key={index}>
              <Skeleton className="h-4 w-40" />
              <Skeleton className="mt-2 h-3 w-56" />
              <Skeleton className="mt-4 h-8 w-full" />
            </Panel>
          ))}
        </div>
      )}

      {data && (
        <div className="grid grid-cols-2 gap-4 max-xl:grid-cols-1">
          <ChannelCard
            title="Excel / WPS 表格"
            note="复制链接，在浏览器打开就是 CSV，直接另存或用表格导入。"
            enabled={data.csv.enabled}
            pending={toggle.isPending}
            onToggle={(enabled) => change("csv", enabled)}
          >
            <Address
              value={`${csvBase}/api/data/klines?code=sh600519&format=csv`}
              enabled={data.csv.enabled}
            />
            <p className="text-[11px] text-faint">完整历史最多 5000 行一次；分页加 offset。</p>
          </ChannelCard>

          <ChannelCard
            title="Python / 自己的程序"
            note="一行 pandas 就能读，返回标准 CSV，不需要额外库。"
            enabled={data.rest.enabled}
            pending={toggle.isPending}
            onToggle={(enabled) => change("rest", enabled)}
          >
            <Address value={`${restBase}/api/data/klines`} enabled={data.rest.enabled} />
            <pre className="overflow-auto rounded-[3px] border border-line-soft bg-bg px-2 py-1.5 font-mono text-[11px] leading-relaxed text-muted">
              {`import pandas as pd\ndf = pd.read_csv("${restBase}/api/data/klines?code=sh600519&format=csv")\nprint(df.tail())`}
            </pre>
          </ChannelCard>

          <ChannelCard
            title="AI 助手（Claude / Cursor）"
            note="把命令填进 AI 工具的 MCP 设置，它就能直接查你的本地数据。"
            enabled={data.mcp.enabled}
            pending={toggle.isPending}
            onToggle={(enabled) => change("mcp", enabled)}
          >
            <Address value="eltdx.exe mcp" enabled={data.mcp.enabled} />
            <p className="text-[11px] text-faint">stdio 方式连接；工具清单在「MCP」页可以逐个启停。</p>
          </ChannelCard>

          <ChannelCard
            title="实时行情大屏"
            note="订阅后行情一有变化就推过来，适合盯盘页面或大屏。"
            enabled={data.quotes.enabled}
            pending={toggle.isPending}
            onToggle={(enabled) => change("quotes", enabled)}
          >
            <Address value={quoteUrl} enabled={data.quotes.enabled} />
            <p className="text-[11px] text-faint">
              最多同时订阅 {data.quotes.capacity ?? 0} 只；关闭后预留连接会自动还给采集。
            </p>
          </ChannelCard>
        </div>
      )}

      <Panel title="访问范围" hint="默认只允许这台电脑">
        <div className="flex flex-wrap items-center gap-2 text-[12.5px]">
          <span className="h-2 w-2 rounded-full bg-down" />
          <span className="text-fg">仅本机</span>
          <code className="font-mono text-[11.5px] text-muted">{restBase || "127.0.0.1"}</code>
          <Badge>局域网访问未开启</Badge>
        </div>
        <p className="mt-2 text-[11.5px] text-muted">
          控制台只监听 127.0.0.1，其他电脑和手机无法访问。需要跨设备时再开局域网访问，并设置令牌。
        </p>
      </Panel>
    </div>
  );
}
