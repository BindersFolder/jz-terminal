export interface Page {
  path: string;
  name: string;
  real?: boolean;
  word?: string;
}

export const PAGES: Page[] = [
  { path: "/", name: "Trade" },
  { path: "/askj", name: "AskJ" },
  { path: "/inplay", name: "In play" },
  { path: "/bots", name: "Bots" },
  { path: "/books", name: "Books" },
  { path: "/accounts", name: "Accounts" },
  { path: "/market", name: "Market" },
  { path: "/replay", name: "Replay" },
  { path: "/options", name: "Options" },
  { path: "/ticket", name: "Ticket" },
  { path: "/strategies", name: "Strategies" },
  { path: "/limits", name: "Limits" },
  { path: "/logs", name: "Logs" },
  { path: "/news", name: "News" },
  { path: "/fills", name: "Missed fill" },
  { path: "/watches", name: "Watches" },
  { path: "/scanner", name: "Scanner" },
  { path: "/ideas", name: "Ideas" },
  { path: "/kalshi", name: "Kalshi" },
  { path: "/research", name: "Research" },
  { path: "/setup", name: "Setup" },
];

/** Add-on pages: listed only while their switch on Setup is on. */
export const ADDON_PAGES: Page[] = [
  { path: "/daytrade", name: "Day trade", word: "daytrade" },
  { path: "/holdings", name: "Holdings", word: "holdings" },
];
const listed = new Set<string>();

/** Fired when a page is listed or taken off. */
export const PAGES_CHANGED = "station:pages";

export function listAddon(path: string, on: boolean) {
  if (listed.has(path) === on) return;
  if (on) listed.add(path);
  else listed.delete(path);
  window.dispatchEvent(new Event(PAGES_CHANGED));
}

export function listedPages(): Page[] {
  return [...PAGES, ...ADDON_PAGES.filter((p) => listed.has(p.path))];
}

export interface PageGroup {
  key: string;
  name: string;
  pages: string[];
  /** Off the rail until one of its pages is open or in real money. */
  hidden?: boolean;
}

export const GROUPS: PageGroup[] = [
  { key: "trade", name: "Trade", pages: ["/", "/ticket", "/options", "/market"] },
  { key: "daytrade", name: "Day trade", pages: ["/daytrade"] },
  { key: "scan", name: "Scan", pages: ["/scanner", "/watches", "/ideas"] },
  { key: "accounts", name: "Accounts", pages: ["/accounts", "/holdings", "/books"] },
  { key: "askj", name: "AskJ", pages: ["/askj", "/inplay", "/bots", "/news"] },
  { key: "kalshi", name: "Kalshi", pages: ["/kalshi"] },
  { key: "review", name: "Review", pages: ["/replay", "/research", "/logs"] },
  { key: "settings", name: "Settings", pages: ["/setup", "/limits"] },
  { key: "bots", name: "Strategies", pages: ["/strategies", "/fills"], hidden: true },
];

export function groupOf(path: string): PageGroup | undefined {
  return GROUPS.find((g) => g.pages.includes(path));
}

/** The group's listed pages, in the group's order. */
export function groupPages(g: PageGroup): Page[] {
  const pages = listedPages();
  return g.pages.flatMap((path) => pages.find((p) => p.path === path) ?? []);
}

export interface FKey {
  key: string;
  label: string;
  path: string | null;
}

export const FKEYS: FKey[] = [
  { key: "F1", label: "TRADE", path: "/" },
  { key: "F2", label: "MARKET", path: "/market" },
  { key: "F3", label: "TICKET", path: "/ticket" },
  { key: "F4", label: "STRATEGIES", path: "/strategies" },
  { key: "F5", label: "LIMITS", path: "/limits" },
  { key: "F6", label: "LOGS", path: "/logs" },
  { key: "F7", label: "NEWS", path: "/news" },
  { key: "F8", label: "WATCHES", path: "/watches" },
  { key: "F9", label: "RESEARCH", path: "/research" },
];

export const SCANNER_KEY: FKey = { key: "F10", label: "SCANNER", path: "/scanner" };

export const COMING: string[] = [
  "Claude's own book",
];

export function pageFor(path: string): Page {
  return [...PAGES, ...ADDON_PAGES].find((p) => p.path === path) ?? PAGES[0];
}

/** The first bots had a page of their own: its address opens Bots, in a window of its own if it was one. */
export function oldBotsPath(path: string, search: string): string | null {
  if (path !== "/oldbots") return null;
  return new URLSearchParams(search).get("w") === "1" ? "/bots?w=1" : "/bots";
}

/** Which of AskJ Studio's tabs was open last. */
export const STUDIO_TAB = "askj.studio.tab";

/** AskJ Studio's old tab "Live Feed & L2" is the page In play now: an address with it opens that, and so does, once, that tab left open the last time. */
export function oldFeedPath(path: string, search: string): string | null {
  if (path !== "/askj" && path !== "/phone/askj") return null;
  const q = new URLSearchParams(search);
  const kept = localStorage.getItem(STUDIO_TAB) === "feed";
  if (kept) localStorage.removeItem(STUDIO_TAB);
  const tab = q.get("tab");
  if (tab ? tab !== "feed" : !kept) return null;
  const symbol = q.get("symbol");
  return symbol ? `/inplay?symbol=${encodeURIComponent(symbol)}` : "/inplay";
}

export function fkeyPath(key: string): string | null {
  return [...FKEYS, SCANNER_KEY].find((f) => f.key === key)?.path ?? null;
}

export function keyFor(path: string): string | null {
  return [...FKEYS, SCANNER_KEY].find((f) => f.path === path)?.key ?? null;
}
