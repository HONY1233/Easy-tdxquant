// 自选与选股：研究分组只存本机 localStorage，和行情大屏的实时自选池分开。
// 不写 SQLite、不触网、不调用外部模型；选股条件只过滤本地已落库投影。

export interface ResearchWatchItem {
  code: string;
  name: string | null;
}

export interface ResearchWatchGroup {
  id: string;
  name: string;
  items: ResearchWatchItem[];
  createdAt: string;
}

export const RESEARCH_WATCHLIST_KEY = "etdx.research.watchlist.v1";

export function newResearchGroupId(now = Date.now()): string {
  return `group-${now.toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

export function makeWatchGroup(
  name: string,
  now = Date.now(),
  id = newResearchGroupId(now),
): ResearchWatchGroup {
  return {
    id,
    name: name.trim() || "未命名分组",
    items: [],
    createdAt: new Date(now).toISOString(),
  };
}

export function defaultResearchGroups(): ResearchWatchGroup[] {
  return [makeWatchGroup("核心观察", Date.now(), "core")];
}

function normalizeItem(raw: unknown): ResearchWatchItem | null {
  if (!raw || typeof raw !== "object") return null;
  const value = raw as { code?: unknown; name?: unknown };
  if (typeof value.code !== "string" || !value.code.trim()) return null;
  return {
    code: value.code.trim(),
    name: typeof value.name === "string" && value.name.trim() ? value.name.trim() : null,
  };
}

function normalizeGroups(raw: unknown): ResearchWatchGroup[] {
  if (!Array.isArray(raw)) return [];
  const out: ResearchWatchGroup[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object") continue;
    const value = item as Record<string, unknown>;
    if (typeof value.id !== "string" || typeof value.name !== "string") continue;
    const items = Array.isArray(value.items)
      ? value.items.map(normalizeItem).filter((entry): entry is ResearchWatchItem => entry !== null)
      : [];
    out.push({
      id: value.id,
      name: value.name.trim() || "未命名分组",
      items,
      createdAt: typeof value.createdAt === "string" ? value.createdAt : new Date(0).toISOString(),
    });
  }
  return out;
}

export function loadResearchGroups(): ResearchWatchGroup[] {
  try {
    const raw = window.localStorage.getItem(RESEARCH_WATCHLIST_KEY);
    if (!raw) return defaultResearchGroups();
    const parsed = normalizeGroups(JSON.parse(raw));
    return parsed.length > 0 ? parsed : defaultResearchGroups();
  } catch {
    return defaultResearchGroups();
  }
}

export function saveResearchGroups(groups: ResearchWatchGroup[]) {
  try {
    window.localStorage.setItem(RESEARCH_WATCHLIST_KEY, JSON.stringify(groups));
  } catch {
    // 配额不足或隐私模式禁写：当前页面状态仍可用，不伪造“已保存”。
  }
}

export function addResearchGroup(
  groups: ResearchWatchGroup[],
  name: string,
  now = Date.now(),
): ResearchWatchGroup[] {
  const trimmed = name.trim();
  if (!trimmed) return groups;
  if (groups.some((group) => group.name === trimmed)) return groups;
  return [...groups, makeWatchGroup(trimmed, now)];
}

export function removeResearchGroup(groups: ResearchWatchGroup[], id: string): ResearchWatchGroup[] {
  const next = groups.filter((group) => group.id !== id);
  return next.length > 0 ? next : defaultResearchGroups();
}

export function addResearchItem(
  groups: ResearchWatchGroup[],
  groupId: string,
  item: ResearchWatchItem,
): ResearchWatchGroup[] {
  const code = item.code.trim();
  if (!code) return groups;
  return groups.map((group) => {
    if (group.id !== groupId) return group;
    if (group.items.some((entry) => entry.code.toLowerCase() === code.toLowerCase())) return group;
    return {
      ...group,
      items: [...group.items, { code, name: item.name?.trim() || null }],
    };
  });
}

export function removeResearchItem(
  groups: ResearchWatchGroup[],
  groupId: string,
  code: string,
): ResearchWatchGroup[] {
  return groups.map((group) =>
    group.id === groupId
      ? { ...group, items: group.items.filter((entry) => entry.code !== code) }
      : group,
  );
}
