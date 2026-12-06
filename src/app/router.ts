import type { AppRoute } from "./plugin-registry";
import type { Page } from "./types";

export const homeSections = [
  ["观测", ["overview", "sessions", "requests", "projects"]],
  ["供给与连接", ["agents", "providers", "model-services"]],
] as const;

export type HomeSection = (typeof homeSections)[number][1][number];

export interface NavigationState {
  hash: string;
  sectionSearch: Partial<Record<Page, string>>;
  resourceTitle?: string;
}

export interface NavigationHistory {
  entries: string[];
  index: number;
}

export const defaultHash = "#/overview";

export function queryString(hash: string): string {
  const index = hash.indexOf("?");
  return index >= 0 ? hash.slice(index + 1) : "";
}

export function normalizeHash(href: string): string {
  if (!href) return defaultHash;
  if (href.startsWith("#/")) return href;
  if (href.startsWith("#")) return `#/${href.slice(1)}`;
  if (href.startsWith("/")) return `#${href}`;
  return `#/${href}`;
}

export function sectionForPage(page: Page): Page {
  if (page === "mcp") return "requests";
  if (page === "lan-gateway") return "model-services";
  if (page === "iam") return "settings";
  return page;
}

export function isDetailRoute(route: AppRoute): boolean {
  return Boolean(route.objectId || route.extensionPlugin);
}

export function initialNavigation(hash: string): NavigationState {
  return {
    hash: normalizeHash(hash),
    sectionSearch: {},
  };
}

export function navigateState(
  state: NavigationState,
  href: string,
  route: AppRoute,
  title?: string,
): NavigationState {
  const hash = normalizeHash(href);
  const search = queryString(hash);
  const nextSearch =
    !isDetailRoute(route) && !route.defaultEntry
      ? { ...state.sectionSearch, [route.page]: search }
      : state.sectionSearch;
  if (
    state.hash === hash &&
    state.resourceTitle === title &&
    state.sectionSearch === nextSearch
  ) {
    return state;
  }
  return {
    hash,
    sectionSearch: nextSearch,
    resourceTitle: isDetailRoute(route) ? title : undefined,
  };
}

export function collectionHash(
  state: NavigationState,
  page: Page,
  defaultSearch?: string,
): string {
  const saved = state.sectionSearch[page];
  const search = saved || defaultSearch;
  return `#/${page}${search ? `?${search}` : ""}`;
}

export function createHistory(hash: string): NavigationHistory {
  return { entries: [normalizeHash(hash)], index: 0 };
}

export function pushHistory(
  history: NavigationHistory,
  hash: string,
  maxEntries = 48,
): NavigationHistory {
  const normalized = normalizeHash(hash);
  if (history.entries[history.index] === normalized) return history;
  const sliced = history.entries.slice(0, history.index + 1);
  const entries = [...sliced, normalized].slice(-maxEntries);
  return { entries, index: entries.length - 1 };
}

export function replaceHistory(
  history: NavigationHistory,
  hash: string,
): NavigationHistory {
  const normalized = normalizeHash(hash);
  if (history.entries[history.index] === normalized) return history;
  return {
    entries: history.entries.map((entry, idx) =>
      idx === history.index ? normalized : entry,
    ),
    index: history.index,
  };
}

export function stepHistoryEntry(
  history: NavigationHistory,
  delta: -1 | 1,
): { history: NavigationHistory; target?: string } {
  const nextIndex = history.index + delta;
  const target = history.entries[nextIndex];
  if (!target) return { history };
  return {
    history: { ...history, index: nextIndex },
    target,
  };
}
