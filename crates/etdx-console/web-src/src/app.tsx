import { HashRouter, Navigate, Route, Routes } from "react-router";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  Compass,
  Cpu,
  Database,
  Home,
  Layers,
  LayoutGrid,
  Lock,
  Menu,
  Moon,
  Newspaper,
  Radar,
  Radio,
  Search,
  Settings,
  Share2,
  ShieldCheck,
  Star,
  Sun,
  Terminal,
  X,
  type LucideIcon,
} from "lucide-react";
import { useHealth } from "@/api/session";
import { useOverview } from "@/api/collect";
import { settingValue, useSettings, useUpdateSettings } from "@/api/settings";
import { useSecurity } from "@/api/security";
import { cn } from "@/components/ui/utils";
import { StatusDot, type PipelinePhase } from "@/components/status";
import { NoticeBar } from "@/components/toast";
import { OverviewView } from "@/views/overview";
import { CollectView } from "@/views/collect";
import { DataView } from "@/views/data";
import { WatchlistView } from "@/views/watchlist";
import { DecisionView } from "@/views/decision";
import { MarketView } from "@/views/market";
import { SectorsView } from "@/views/sectors";
import { TelegraphView } from "@/views/telegraph";
import { CninfoView } from "@/views/cninfo";
import { EgressView } from "@/views/egress";
import { McpView } from "@/views/mcp";
import { AuditView } from "@/views/audit";
import { QuotesView } from "@/views/quotes";
import { CatalogView } from "@/views/catalog";
import { OpsView } from "@/views/ops";
import { SettingsView } from "@/views/settings";
import { RpcConsole } from "@/views/rpc-console";
import { SqlConsole } from "@/views/sql-console";

// 值班台导航：值守 / 研究 / 决策 / 情报 / 数据；系统与高级工具收在底部。
// 路由保持既有深链，只按投研动线重排信息架构，不改变页面读写边界。
interface NavItem {
  path: string;
  label: string;
  code: string;
  icon: LucideIcon;
  desc?: string;
  keywords?: string;
  section?: string;
}

const NAV_GROUPS: { label: string; items: NavItem[] }[] = [
  {
    label: "值守",
    items: [
      { path: "/overview", label: "首页", code: "01", icon: Home, desc: "今天的数据底座状态与下一步" },
      { path: "/market", label: "市场雷达", code: "02", icon: Radar, desc: "市场阶段、题材梯队与诊断", keywords: "market radar" },
      { path: "/sectors", label: "板块中心", code: "02b", icon: Layers, desc: "板块目录、七日总览、资金流与观察列表", keywords: "sector 板块 资金流 七日 观察" },
    ],
  },
  {
    label: "研究",
    items: [
      { path: "/stock", label: "个股工作台", code: "02c", icon: Activity, desc: "个股行情、F10 投影、板块、快讯与只读诊断", keywords: "stock 个股 工作台 F10" },
      { path: "/watchlist", label: "自选与选股", code: "02d", icon: Star, desc: "本地自选分组与条件筛选", keywords: "watchlist 自选 选股 筛选" },
    ],
  },
  {
    label: "决策",
    items: [
      { path: "/decision", label: "决策台", code: "03", icon: Compass, desc: "今日规则、研判、历史、组合、规则与数据", keywords: "decision research llm" },
    ],
  },
  {
    label: "情报",
    items: [
      { path: "/telegraph", label: "电报", code: "04", icon: Radio, desc: "财联社与新浪 7×24 实时电报", keywords: "news telegraph" },
      { path: "/cninfo", label: "巨潮", code: "04b", icon: Newspaper, desc: "巨潮资讯官方公告与 PDF", keywords: "cninfo 巨潮 公告 disclosure" },
    ],
  },
  {
    label: "数据",
    items: [
      { path: "/collect", label: "采集", code: "05", icon: Layers, desc: "采集任务与运行记录", keywords: "collect" },
      { path: "/data", label: "我的数据", code: "06", icon: Database, desc: "股票覆盖、数据完整度与导出", keywords: "stock data" },
      { path: "/egress", label: "接出", code: "07", icon: Share2, desc: "CSV、REST 与 MCP 只读接出", keywords: "export rest" },
    ],
  },
];

const FOOT_NAV: NavItem = {
  path: "/settings",
  label: "设置",
  code: "08",
  icon: Settings,
  desc: "通用、限流、数据、安全与 LLM 增强",
  keywords: "settings llm 限流",
};

const ADVANCED_NAV: NavItem[] = [
  { path: "/ops", label: "运维与日志", code: "09", icon: Terminal, desc: "运行记录、失败堆栈与调度器心跳", keywords: "ops log" },
  { path: "/quotes", label: "行情大屏", code: "10", icon: Activity, desc: "自选池与实时推送，确认通道是否活着", keywords: "quote stream" },
  { path: "/mcp", label: "MCP", code: "11", icon: Cpu, desc: "给 AI 助手提供只读工具清单与启停", keywords: "mcp" },
  { path: "/audit", label: "操作审计", code: "12", icon: ShieldCheck, desc: "设置变更、恢复与写入动作的审计记录", keywords: "audit" },
  { path: "/catalog", label: "接口目录", code: "13", icon: LayoutGrid, desc: "浏览网关方法与只读路由", keywords: "catalog api" },
  { path: "/rpc", label: "RPC 控制台", code: "14", icon: Terminal, desc: "临时调用网关方法，检查原始返回", keywords: "rpc" },
  { path: "/sql", label: "SQL 查询", code: "15", icon: Database, desc: "只读查询本地 SQLite 数据表", keywords: "sql" },
];

const ALL_NAV: NavItem[] = [
  ...NAV_GROUPS.flatMap((group) => group.items),
  FOOT_NAV,
  ...ADVANCED_NAV,
];

const SETTINGS_JUMPS: NavItem[] = [
  { path: "/settings", section: "settings-general", label: "设置 · 数据与通用", code: "08", icon: Settings, desc: "数据位置、自动备份、旧数据清理与访问范围" },
  { path: "/settings", section: "settings-cls-rate", label: "设置 · 财联社限流", code: "08", icon: Settings, desc: "电报请求间隔、抖动、重试、冷却与代理" },
  { path: "/settings", section: "settings-sina-rate", label: "设置 · 新浪限流", code: "08", icon: Settings, desc: "新浪 7×24 独立限流与重试设置" },
  { path: "/settings", section: "settings-market", label: "设置 · 市场雷达限流", code: "08", icon: Settings, desc: "市场雷达请求间隔、缓存与冷却设置" },
  { path: "/settings", section: "settings-cninfo-rate", label: "设置 · 巨潮限流", code: "08", icon: Settings, desc: "巨潮公告请求间隔、重试、冷却与缓存设置" },
  { path: "/settings", section: "settings-sector", label: "设置 · 板块中心限流", code: "08", icon: Settings, desc: "板块中心 5 秒串行、抖动、重试、冷却与预算设置", keywords: "sector 板块 限流" },
  { path: "/settings", section: "settings-llm", label: "设置 · LLM 增强", code: "08", icon: Settings, desc: "可选外部模型、预算、冷却与本地边界", keywords: "LLM AI 模型 增强" },
  { path: "/settings", section: "settings-backup", label: "设置 · 备份恢复", code: "08", icon: Settings, desc: "手动备份、恢复确认与历史备份" },
  { path: "/settings", section: "settings-selfcheck", label: "设置 · 运行自检", code: "08", icon: Settings, desc: "检查数据库、数据源、配置并修复" },
];

const COMMAND_ITEMS: NavItem[] = [...ALL_NAV, ...SETTINGS_JUMPS];

function currentPath() {
  return window.location.hash.slice(1).split("?")[0] || "/overview";
}

function labelFor(path: string) {
  return ALL_NAV.find((item) => path === item.path || path.startsWith(`${item.path}/`))?.label ?? "首页";
}

function storedTheme(): "dark" | "light" {
  try {
    return window.localStorage.getItem("etdx.theme") === "light" ? "light" : "dark";
  } catch {
    return "dark";
  }
}

// 控制台只监听本机回环，无登录体系；打开即用。
export function App() {
  return (
    <HashRouter>
      <ConsoleShell />
    </HashRouter>
  );
}

function ConsoleShell() {
  const health = useHealth();
  const settings = useSettings();
  const updateSettings = useUpdateSettings();
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [mobileOpen, setMobileOpen] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [theme, setTheme] = useState<"dark" | "light">(storedTheme);
  const [path, setPath] = useState(currentPath);
  const menuButtonRef = useRef<HTMLButtonElement>(null);

  // 首屏从设置里恢复展开状态；之后本地点一下立即生效并回写设置。
  const storedAdvanced = settingValue(settings.data, "ui.advanced_mode") === true;
  useEffect(() => {
    if (storedAdvanced) setAdvancedOpen(true);
  }, [storedAdvanced]);

  useEffect(() => {
    const onHash = () => {
      setPath(currentPath());
      setMobileOpen(false);
      setPaletteOpen(false);
    };
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    try {
      window.localStorage.setItem("etdx.theme", theme);
    } catch {
      // 本地存储不可用时只影响主题记忆，不影响功能。
    }
  }, [theme]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        setPaletteOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!mobileOpen) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMobileOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [mobileOpen]);

  const toggleAdvanced = () => {
    const next = !advancedOpen;
    setAdvancedOpen(next);
    updateSettings.mutate({ "ui.advanced_mode": next });
  };

  const pageLabel = labelFor(path);

  if (health.isError) {
    return (
      <div className="grid min-h-dvh place-items-center px-6">
        <div className="max-w-md rounded-[4px] border border-up/40 bg-panel p-5">
          <p className="font-display text-[19px] text-fg">控制台服务没有响应</p>
          <p className="mt-1.5 text-[12.5px] text-muted">
            检查 etdx 进程是否在运行，或本机端口是否被占用。
          </p>
          <p className="mt-2 font-mono text-[11px] text-up">{String(health.error)}</p>
        </div>
      </div>
    );
  }

  return (
    <div className="flex h-dvh overflow-hidden bg-bg">
      {mobileOpen && (
        <button
          type="button"
          aria-label="关闭导航"
          className="fixed inset-0 z-40 bg-black/60 lg:hidden"
          onClick={() => setMobileOpen(false)}
        />
      )}
      <Sidebar
        path={path}
        advanced={advancedOpen}
        onToggleAdvanced={toggleAdvanced}
        mobileOpen={mobileOpen}
        onMobileClose={() => setMobileOpen(false)}
      />

      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        {/* 顶栏：布局即信息——管线心跳常驻，不占主区 */}
        <header className="flex h-[46px] flex-none items-center gap-3.5 border-b border-line bg-bg px-6 max-lg:px-4">
          <button
            ref={menuButtonRef}
            type="button"
            aria-label="打开导航"
            aria-controls="sidebar"
            aria-expanded={mobileOpen}
            onClick={() => setMobileOpen(true)}
            className="hidden h-8 w-8 place-items-center rounded-[2px] border border-transparent text-muted transition-colors hover:border-line hover:bg-raised hover:text-fg max-lg:inline-grid"
          >
            <Menu size={17} strokeWidth={1.7} />
          </button>
          <div className="flex min-w-0 items-center gap-2 font-mono text-[10.5px] tracking-[0.08em] whitespace-nowrap text-faint">
            <span className="max-sm:hidden">LOCAL / 值班台</span>
            <span className="max-sm:hidden">/</span>
            <span className="overflow-hidden text-ellipsis text-muted">{pageLabel}</span>
          </div>

          <div className="ml-auto flex min-w-0 items-center gap-2.5">
            <PipelineHeartbeat />
            <span className="h-4 w-px bg-line max-md:hidden" />
            <span className="font-mono text-[11px] whitespace-nowrap text-faint max-md:hidden">
              v{health.data?.version ?? "…"} · schema v{health.data?.schema_version ?? "…"}
            </span>
            <button
              type="button"
              aria-label="搜索或跳转页面"
              onClick={() => setPaletteOpen(true)}
              className="inline-flex h-[30px] items-center gap-2 rounded-[2px] border border-line bg-panel px-2.5 text-[11.5px] whitespace-nowrap text-faint transition-colors hover:border-line hover:text-muted"
            >
              <Search size={13} strokeWidth={1.7} />
              <span className="max-sm:hidden">搜索或跳转</span>
              <kbd className="rounded-[2px] border border-line bg-bg px-1.5 py-1 font-mono text-[10px] leading-none text-faint max-md:hidden">
                Ctrl K
              </kbd>
            </button>
            <button
              type="button"
              aria-label="切换浅色或深色主题"
              title="切换主题"
              onClick={() => setTheme((value) => (value === "dark" ? "light" : "dark"))}
              className="inline-grid h-[30px] w-[30px] place-items-center rounded-[2px] border border-transparent text-muted transition-colors hover:border-line hover:bg-raised hover:text-fg"
            >
              {theme === "dark" ? <Moon size={15} strokeWidth={1.7} /> : <Sun size={15} strokeWidth={1.7} />}
            </button>
            <span className="font-mono text-[12px] tracking-[0.04em] whitespace-nowrap text-fg tabular-nums">
              <LiveClock />
            </span>
          </div>
        </header>

        <main className="min-h-0 flex-1 overflow-y-auto px-7 pt-[26px] pb-[72px] max-lg:px-4 max-lg:pt-5">
          <div className="mx-auto w-full max-w-[1440px]">
            <Routes>
              <Route path="/overview" element={<OverviewView />} />
              <Route path="/decision" element={<DecisionView />} />
              <Route path="/market" element={<MarketView />} />
              <Route path="/sectors" element={<SectorsView />} />
              <Route path="/telegraph" element={<TelegraphView />} />
              <Route path="/cninfo" element={<CninfoView />} />
              <Route path="/collect" element={<CollectView />} />
              <Route path="/egress" element={<EgressView />} />
              <Route path="/data" element={<DataView />} />
              <Route path="/stock" element={<DataView workbench />} />
              <Route path="/watchlist" element={<WatchlistView />} />
              <Route path="/mcp" element={<McpView />} />
              <Route path="/audit" element={<AuditView />} />
              <Route path="/quotes" element={<QuotesView />} />
              <Route path="/catalog" element={<CatalogView />} />
              <Route path="/ops" element={<OpsView />} />
              <Route path="/settings" element={<SettingsView />} />
              {/* 高级页：单独路由，刷新/收藏都能直接落到具体工具。 */}
              <Route path="/rpc" element={<RpcConsole />} />
              <Route path="/sql" element={<SqlConsole />} />
              <Route path="*" element={<Navigate to="/overview" replace />} />
            </Routes>
          </div>
        </main>
      </div>

      {paletteOpen && <CommandPalette path={path} onClose={() => setPaletteOpen(false)} />}
      <NoticeBar />
    </div>
  );
}

function Sidebar({
  path,
  advanced,
  onToggleAdvanced,
  mobileOpen,
  onMobileClose,
}: {
  path: string;
  advanced: boolean;
  onToggleAdvanced: () => void;
  mobileOpen: boolean;
  onMobileClose: () => void;
}) {
  const security = useSecurity();

  const link = (item: NavItem, onNavigate?: () => void) => {
    const active = path === item.path || path.startsWith(`${item.path}/`);
    const Icon = item.icon;
    return (
      <a
        key={item.path}
        href={`#${item.path}`}
        aria-current={active ? "page" : undefined}
        onClick={onNavigate}
        className={cn(
          "relative flex min-h-[34px] w-full items-center gap-2.5 rounded-[2px] px-2.5 text-[13px] transition-colors",
          active
            ? "bg-raised font-semibold text-fg shadow-[inset_2px_0_0_var(--color-primary)]"
            : "text-muted hover:bg-raised hover:text-fg",
        )}
      >
        <Icon
          size={16}
          strokeWidth={1.7}
          className={active ? "shrink-0 text-primary" : "shrink-0 opacity-80"}
        />
        <span className="truncate">{item.label}</span>
        <span
          className={cn(
            "ml-auto font-mono text-[10px] font-normal",
            active ? "text-muted" : "text-faint",
          )}
        >
          {item.code}
        </span>
      </a>
    );
  };

  return (
    <aside
      id="sidebar"
      aria-label="主导航"
      className={cn(
        "z-50 flex h-dvh w-[208px] flex-none flex-col overflow-y-auto border-r border-line bg-panel px-3 pt-[18px] pb-3.5",
        "max-lg:fixed max-lg:inset-y-0 max-lg:left-0 max-lg:w-[248px] max-lg:transition-transform max-lg:duration-200",
        mobileOpen
          ? "max-lg:visible max-lg:translate-x-0"
          : "max-lg:invisible max-lg:-translate-x-full",
      )}
    >
      <div className="mb-4 flex items-center gap-2.5 border-b border-line px-2 pt-0.5 pb-[18px]">
        <div
          aria-hidden="true"
          className="grid h-[34px] w-[34px] flex-none place-items-center rounded-[4px] border border-line bg-bg text-muted"
        >
          <svg width="22" height="22" viewBox="0 0 22 22" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
            <path d="M3 17.5h16" opacity=".35" />
            <path d="M5 17V12" />
            <path d="M9.5 17V7.5" />
            <path d="M14 17v-7" />
            <path d="M18.5 17V4.5" />
            <circle cx="18.5" cy="4.5" r="1.6" fill="var(--color-primary)" stroke="none" />
          </svg>
        </div>
        <div className="min-w-0">
          <div className="font-display text-[18px] leading-[1.1] font-semibold tracking-[0.01em] whitespace-nowrap text-fg">
            etdx 数据底座
          </div>
          <div className="mt-[3px] font-mono text-[10px] tracking-[0.16em] text-faint uppercase">
            Local Data Desk
          </div>
        </div>
        <button
          type="button"
          aria-label="关闭导航"
          onClick={onMobileClose}
          className="ml-auto hidden h-8 w-8 place-items-center rounded-[2px] text-muted hover:bg-raised hover:text-fg max-lg:inline-grid"
        >
          <X size={16} strokeWidth={1.7} />
        </button>
      </div>

      <nav className="flex flex-col gap-4" aria-label="页面">
        {NAV_GROUPS.map((group) => (
          <div key={group.label} className="flex flex-col gap-0.5">
            <div className="px-2.5 pb-1.5 font-mono text-[10px] tracking-[0.16em] text-faint uppercase">
              {group.label}
            </div>
            {group.items.map((item) => link(item, onMobileClose))}
          </div>
        ))}
        <div className="flex flex-col gap-0.5 border-t border-line pt-3">
          {link(FOOT_NAV, onMobileClose)}
          <button
            type="button"
            aria-label={advanced ? "隐藏高级页面" : "显示高级页面"}
            aria-expanded={advanced}
            onClick={onToggleAdvanced}
            className="flex min-h-[34px] w-full items-center gap-2.5 rounded-[2px] px-2.5 text-[13px] text-muted transition-colors hover:bg-raised hover:text-fg"
          >
            <LayoutGrid size={16} strokeWidth={1.7} className="shrink-0 opacity-80" />
            <span>高级工具</span>
            <span className="ml-auto font-mono text-[10px] text-faint">
              {advanced ? "收起" : `+${ADVANCED_NAV.length}`}
            </span>
          </button>
          {advanced && (
            <div className="mt-0.5 flex flex-col gap-0.5 border-l border-line pl-2">
              {ADVANCED_NAV.map((item) => link(item, onMobileClose))}
            </div>
          )}
        </div>
      </nav>

      <div className="mt-auto border-t border-line px-2 pt-3.5 text-[11px] leading-[1.7] text-faint">
        <div className="flex items-center gap-1.5">
          <span
            className={cn(
              "inline-block h-1.5 w-1.5 flex-none rounded-full",
              security.data?.active_remote ? "bg-primary" : "bg-down",
            )}
          />
          <span>{security.data?.active_remote ? "已开放局域网访问" : "只监听 127.0.0.1"}</span>
        </div>
        <div className="mt-1 flex items-center gap-1.5">
          <Lock size={12} strokeWidth={1.6} />
          <span>接出始终只读</span>
        </div>
        <div className="mt-2 border-t border-dashed border-line pt-2 leading-relaxed">
          数据写入只走采集任务；本地规则是唯一决策依据。
        </div>
      </div>
    </aside>
  );
}

function CommandPalette({ path, onClose }: { path: string; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const dialogRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const itemRefs = useRef<(HTMLButtonElement | null)[]>([]);

  const items = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return COMMAND_ITEMS;
    return COMMAND_ITEMS.filter((item) =>
      `${item.label} ${item.code} ${item.desc ?? ""} ${item.keywords ?? ""}`.toLowerCase().includes(needle),
    );
  }, [query]);

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    inputRef.current?.focus();
    return () => previous?.focus?.();
  }, []);

  useEffect(() => {
    if (active >= items.length) setActive(0);
  }, [active, items.length]);

  useEffect(() => {
    itemRefs.current[active]?.scrollIntoView?.({ block: "nearest" });
  }, [active]);

  // 简易焦点陷阱：Tab 只在输入框与候选项之间循环，Esc 由输入区处理。
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Tab") return;
      const root = dialogRef.current;
      if (!root) return;
      const nodes = Array.from(
        root.querySelectorAll<HTMLElement>('input, button:not([disabled])'),
      );
      if (nodes.length === 0) return;
      const first = nodes[0];
      const last = nodes[nodes.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const go = (item: NavItem) => {
    window.location.hash = item.section
      ? `${item.path}?section=${encodeURIComponent(item.section)}`
      : item.path;
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-[60] grid place-items-start justify-center bg-black/60 px-4 pt-[12vh]"
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-label="搜索或跳转"
        className="w-full max-w-[540px] overflow-hidden rounded-[6px] border border-line bg-panel shadow-2xl"
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            onClose();
          } else if (event.key === "ArrowDown") {
            event.preventDefault();
            setActive((value) => (items.length ? (value + 1) % items.length : 0));
          } else if (event.key === "ArrowUp") {
            event.preventDefault();
            setActive((value) => (items.length ? (value - 1 + items.length) % items.length : 0));
          } else if (event.key === "Enter") {
            event.preventDefault();
            const item = items[active] ?? items[0];
            if (item) go(item);
          }
        }}
      >
        <div className="flex items-center gap-2.5 border-b border-line px-3.5 py-3">
          <Search size={15} strokeWidth={1.7} className="flex-none text-faint" />
          <input
            ref={inputRef}
            type="search"
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              setActive(0);
            }}
            placeholder="搜索页面或工具，例如：市场雷达、限流、SQL…"
            aria-label="搜索页面或工具"
            autoComplete="off"
            className="min-w-0 flex-1 border-0 bg-transparent text-[13px] text-fg outline-none placeholder:text-faint"
          />
          <span className="rounded-[2px] border border-line bg-bg px-1.5 py-1 font-mono text-[10px] leading-none text-faint">
            Esc
          </span>
        </div>
        <div className="max-h-[360px] overflow-y-auto p-1.5" role="listbox" aria-label="可跳转页面">
          {items.map((item, index) => {
            const Icon = item.icon;
            const isActive = index === active;
            const isCurrent = path === item.path && !item.section;
            return (
              <button
                key={`${item.path}:${item.section ?? ""}`}
                ref={(element) => {
                  itemRefs.current[index] = element;
                }}
                type="button"
                role="option"
                aria-selected={isActive}
                onMouseEnter={() => setActive(index)}
                onClick={() => go(item)}
                className={cn(
                  "flex w-full items-center gap-2.5 rounded-[2px] px-2.5 py-2 text-left text-[12.5px] transition-colors",
                  isActive ? "bg-raised text-fg" : "text-muted",
                )}
              >
                <Icon size={15} strokeWidth={1.7} className="shrink-0 opacity-80" />
                <span className="truncate">
                  {item.label}
                  {item.desc && <span className="ml-2 text-[11px] text-faint">{item.desc}</span>}
                </span>
                <span className="ml-auto flex shrink-0 items-center gap-2 font-mono text-[10px] text-faint">
                  {isCurrent && <span className="text-primary">当前</span>}
                  <span>{item.section ? `/${item.section.replace(/^settings-/, "设置/")}` : `/${item.path.slice(1)}`}</span>
                  <span>{item.code}</span>
                </span>
              </button>
            );
          })}
          {items.length === 0 && (
            <p className="px-3 py-8 text-center text-[12px] text-muted">没有匹配的页面或工具。</p>
          )}
        </div>
      </div>
    </div>
  );
}

// 心跳：运行中任务数 >0 → 脉冲；=0 → 静止；接口失败 → 红点。
function PipelineHeartbeat() {
  const overview = useOverview();
  const running = (overview.data?.runs ?? []).filter((run) => run.status === "running").length;
  const phase: PipelinePhase = overview.isError
    ? "failed"
    : running > 0
      ? "persisting"
      : overview.data
        ? "ok"
        : "idle";
  const label = overview.isError
    ? "调度器离线"
    : running > 0
      ? `${running} 个任务运行中`
      : "调度器就绪";
  return (
    <span className="inline-flex items-center gap-1.5 text-[11px] whitespace-nowrap text-muted max-sm:hidden">
      <StatusDot phase={phase} />
      <span className={running > 0 ? "text-primary" : undefined}>{label}</span>
    </span>
  );
}

function LiveClock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(timer);
  }, []);
  return <>{now.toLocaleTimeString("zh-CN", { hour12: false })}</>;
}
