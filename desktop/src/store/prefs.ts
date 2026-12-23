// 前端本地偏好持久化（localStorage 安全读写，兼容受限存储环境）

import type { AppView, FilterState, ThemeMode } from "../types/domain";

const KEYS = {
  rail: "diting.rail",
  theme: "diting.theme",
  dense: "diting.dense",
  defaultExpanded: "diting.defaultExpanded",
  market: "diting.market",
  view: "diting.view",
  filter: "diting.filter",
  groupFold: "diting.groupFold",
  collapsed: "diting.collapsed",
  lastSeenKey: "diting.lastSeenKey",
  dividerTime: "diting.dividerTime",
  zoom: "diting.zoom",
} as const;

export const UI_ZOOM_MIN = 75;
export const UI_ZOOM_MAX = 150;
export const UI_ZOOM_STEP = 5;
export const UI_ZOOM_PRESETS = [80, 90, 100, 110, 125, 140] as const;

export function clampUiZoom(pct: number): number {
  if (!Number.isFinite(pct) || pct <= 0) return 100;
  return Math.max(UI_ZOOM_MIN, Math.min(UI_ZOOM_MAX, Math.round(pct)));
}

export function loadWebZoom(): number {
  return clampUiZoom(readJson<number>(KEYS.zoom, 100));
}

export function saveWebZoom(pct: number): void {
  writeJson(KEYS.zoom, clampUiZoom(pct));
}

export function applyWebZoom(pct: number): void {
  const clamped = clampUiZoom(pct);
  document.documentElement.style.zoom = clamped === 100 ? "" : `${clamped}%`;
}

export const THEME_MODES: readonly ThemeMode[] = ["system", "light", "dark"];

export const THEME_LABELS: Record<ThemeMode, string> = {
  system: "跟随系统",
  light: "浅色",
  dark: "深色",
};

function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

function writeJson(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // 忽略受限环境写入失败
  }
}

export function loadRail(): boolean {
  const saved = readJson<boolean | null>(KEYS.rail, null);
  if (saved === null) {
    return typeof window !== "undefined" ? window.innerWidth < 900 : false;
  }
  return Boolean(saved);
}

export function saveRail(rail: boolean): void {
  writeJson(KEYS.rail, rail);
}

export function loadTheme(): ThemeMode {
  const saved = readJson<string>(KEYS.theme, "system");
  return THEME_MODES.includes(saved as ThemeMode) ? (saved as ThemeMode) : "system";
}

export function saveTheme(theme: ThemeMode): void {
  writeJson(KEYS.theme, theme);
}

export function applyTheme(theme: ThemeMode): void {
  const root = document.documentElement;
  if (theme === "light" || theme === "dark") {
    root.setAttribute("data-theme", theme);
  } else {
    root.removeAttribute("data-theme");
  }
}

export function nextTheme(current: ThemeMode): ThemeMode {
  const idx = THEME_MODES.indexOf(current);
  return THEME_MODES[(idx + 1) % THEME_MODES.length];
}

export function isDarkNow(theme: ThemeMode): boolean {
  if (theme === "dark") return true;
  if (theme === "light") return false;
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-color-scheme: dark)").matches
  );
}

export function loadDense(): boolean {
  return Boolean(readJson<boolean>(KEYS.dense, false));
}

export function saveDense(dense: boolean): void {
  writeJson(KEYS.dense, dense);
}

export function loadDefaultExpanded(): boolean {
  return Boolean(readJson<boolean>(KEYS.defaultExpanded, false));
}

export function saveDefaultExpanded(expanded: boolean): void {
  writeJson(KEYS.defaultExpanded, expanded);
}

export function loadShowMarket(): boolean {
  return Boolean(readJson<boolean>(KEYS.market, true));
}

export function saveShowMarket(show: boolean): void {
  writeJson(KEYS.market, show);
}

interface StoredFilter {
  user?: string | null;
  group?: string | null;
  kindOff?: string[];
}

export function loadFilter(): FilterState {
  const f = readJson<StoredFilter>(KEYS.filter, {});
  return {
    user: f?.user || null,
    group: f?.group || null,
    kindOff: new Set(Array.isArray(f?.kindOff) ? f.kindOff : []),
  };
}

export function saveFilter(filter: FilterState): void {
  writeJson(KEYS.filter, {
    user: filter.user,
    group: filter.group,
    kindOff: [...filter.kindOff],
  });
}

export function loadGroupFold(): Set<string> {
  const list = readJson<string[]>(KEYS.groupFold, []);
  return new Set(Array.isArray(list) ? list : []);
}

export function saveGroupFold(folded: Set<string>): void {
  writeJson(KEYS.groupFold, [...folded]);
}

export function loadCollapsedDates(): Map<string, boolean> {
  const raw = readJson<Record<string, boolean>>(KEYS.collapsed, {});
  return new Map(Object.entries(raw || {}));
}

export function saveCollapsedDates(toggled: Map<string, boolean>, todayDate: string): void {
  const out: Record<string, boolean> = {};
  for (const [d, v] of toggled.entries()) {
    if (d !== todayDate) out[d] = v;
  }
  writeJson(KEYS.collapsed, out);
}

export function loadLastSeenKey(): string | null {
  const v = readJson<string | null>(KEYS.lastSeenKey, null);
  return typeof v === "string" && v ? v : null;
}

export function saveLastSeenKey(key: string | null): void {
  writeJson(KEYS.lastSeenKey, key);
}

export function loadDividerTime(): string | null {
  const v = readJson<string | null>(KEYS.dividerTime, null);
  return typeof v === "string" && v ? v : null;
}

export function saveDividerTime(time: string | null): void {
  writeJson(KEYS.dividerTime, time);
}

export function loadView(): AppView {
  const v = readJson<string>(KEYS.view, "feed");
  return v === "summary" || v === "mine" ? v : "feed";
}

export function saveView(view: AppView): void {
  writeJson(KEYS.view, view);
}
