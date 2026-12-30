import type { Acct, Work } from "./money";

export const ACCT_LAYOUT_KEY = "acct.layout.v1";
export const UNGROUPED_ID = "__ungrouped__";

export type AccountsViewMode = "all" | "holdings" | "accounts" | "live-feed";
export type AccountsModeFilter = "all" | "live" | "paper";
export type AccountsSortBy = "custom" | "broker" | "value-desc" | "live-first";

export interface AccountSection {
  id: string;
  title: string;
  collapsed: boolean;
  hidden: boolean;
  accountKeys: string[];
}

export interface AccountsLayoutPrefs {
  sections: AccountSection[];
  ungroupedTitle: string;
  ungroupedCollapsed: boolean;
  ungroupedOrder: string[];
  /** Hidden in this browser before Setup's switch was the only one; the Accounts page moves them there. */
  hiddenAccounts: string[];
  brokerFilter: string; // "ALL" or exact broker name
  modeFilter: AccountsModeFilter;
  hideZero: boolean;
  compact: boolean;
  sortBy: AccountsSortBy;
  viewMode: AccountsViewMode;
  organize: boolean;
  nextSectionSeq: number;
}

export function defaultAccountsLayout(): AccountsLayoutPrefs {
  return {
    sections: [],
    ungroupedTitle: "Other Accounts",
    ungroupedCollapsed: false,
    ungroupedOrder: [],
    hiddenAccounts: [],
    brokerFilter: "ALL",
    modeFilter: "all",
    hideZero: false,
    compact: false,
    sortBy: "custom",
    viewMode: "all",
    organize: false,
    nextSectionSeq: 1,
  };
}

function sanitizeStrArray(v: unknown, max = 200): string[] {
  if (!Array.isArray(v)) return [];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const x of v) {
    if (typeof x === "string" && x.trim() && !seen.has(x)) {
      seen.add(x);
      out.push(x);
      if (out.length >= max) break;
    }
  }
  return out;
}

export function loadAccountsLayout(): AccountsLayoutPrefs {
  const def = defaultAccountsLayout();
  try {
    const raw = JSON.parse(localStorage.getItem(ACCT_LAYOUT_KEY) ?? "null");
    if (!raw || typeof raw !== "object") return def;
    const sections: AccountSection[] = [];
    const seenIds = new Set<string>();
    if (Array.isArray(raw.sections)) {
      for (const s of raw.sections.slice(0, 40)) {
        if (!s || typeof s.id !== "string" || !s.id.trim() || s.id === UNGROUPED_ID || seenIds.has(s.id)) continue;
        seenIds.add(s.id);
        const title = typeof s.title === "string" && s.title.trim() ? s.title.trim().slice(0, 60) : "Untitled";
        sections.push({
          id: s.id,
          title,
          collapsed: s.collapsed === true,
          hidden: s.hidden === true,
          accountKeys: sanitizeStrArray(s.accountKeys),
        });
      }
    }
    const modeFilter: AccountsModeFilter =
      raw.modeFilter === "live" || raw.modeFilter === "paper" ? raw.modeFilter : "all";
    const sortBy: AccountsSortBy =
      raw.sortBy === "broker" || raw.sortBy === "value-desc" || raw.sortBy === "live-first" ? raw.sortBy : "custom";
    const viewMode: AccountsViewMode =
      raw.viewMode === "holdings" || raw.viewMode === "accounts" || raw.viewMode === "live-feed" ? raw.viewMode : "all";
    const seq = Number.isInteger(raw.nextSectionSeq) && raw.nextSectionSeq >= 1 ? raw.nextSectionSeq : sections.length + 1;
    return {
      sections,
      ungroupedTitle: typeof raw.ungroupedTitle === "string" && raw.ungroupedTitle.trim() ? raw.ungroupedTitle.trim().slice(0, 60) : def.ungroupedTitle,
      ungroupedCollapsed: raw.ungroupedCollapsed === true,
      ungroupedOrder: sanitizeStrArray(raw.ungroupedOrder),
      hiddenAccounts: sanitizeStrArray(raw.hiddenAccounts),
      brokerFilter: typeof raw.brokerFilter === "string" && raw.brokerFilter.trim() ? raw.brokerFilter : "ALL",
      modeFilter,
      hideZero: raw.hideZero === true,
      compact: raw.compact === true,
      sortBy,
      viewMode,
      organize: raw.organize === true,
      nextSectionSeq: Math.max(seq, sections.length + 1),
    };
  } catch {
    return def;
  }
}

export function saveAccountsLayout(prefs: AccountsLayoutPrefs): void {
  try {
    localStorage.setItem(ACCT_LAYOUT_KEY, JSON.stringify(prefs));
  } catch {
    // browser storage unavailable
  }
}

export function resetAccountsLayout(): AccountsLayoutPrefs {
  const def = defaultAccountsLayout();
  try {
    localStorage.removeItem(ACCT_LAYOUT_KEY);
  } catch {
    // ignore
  }
  return def;
}

export function addSection(prefs: AccountsLayoutPrefs, title: string): AccountsLayoutPrefs {
  const clean = title.trim().slice(0, 60);
  if (!clean) return prefs;
  let seq = prefs.nextSectionSeq;
  const existing = new Set(prefs.sections.map((s) => s.id));
  while (existing.has(`sec-${seq}`)) seq++;
  const id = `sec-${seq}`;
  return {
    ...prefs,
    sections: [...prefs.sections, { id, title: clean, collapsed: false, hidden: false, accountKeys: [] }],
    nextSectionSeq: seq + 1,
  };
}

export function renameSection(prefs: AccountsLayoutPrefs, id: string, title: string): AccountsLayoutPrefs {
  const clean = title.trim().slice(0, 60);
  if (!clean) return prefs;
  if (id === UNGROUPED_ID) return { ...prefs, ungroupedTitle: clean };
  return {
    ...prefs,
    sections: prefs.sections.map((s) => (s.id === id ? { ...s, title: clean } : s)),
  };
}

export function deleteSection(prefs: AccountsLayoutPrefs, id: string): AccountsLayoutPrefs {
  const victim = prefs.sections.find((s) => s.id === id);
  if (!victim) return prefs;
  const extra = victim.accountKeys.filter((k) => !prefs.ungroupedOrder.includes(k));
  return {
    ...prefs,
    sections: prefs.sections.filter((s) => s.id !== id),
    ungroupedOrder: [...prefs.ungroupedOrder, ...extra],
  };
}

export function moveSection(prefs: AccountsLayoutPrefs, id: string, dir: -1 | 1): AccountsLayoutPrefs {
  const idx = prefs.sections.findIndex((s) => s.id === id);
  const next = idx + dir;
  if (idx < 0 || next < 0 || next >= prefs.sections.length) return prefs;
  const copy = [...prefs.sections];
  const [item] = copy.splice(idx, 1);
  copy.splice(next, 0, item);
  return { ...prefs, sections: copy };
}

export function toggleSectionCollapsed(prefs: AccountsLayoutPrefs, id: string): AccountsLayoutPrefs {
  if (id === UNGROUPED_ID) return { ...prefs, ungroupedCollapsed: !prefs.ungroupedCollapsed };
  return {
    ...prefs,
    sections: prefs.sections.map((s) => (s.id === id ? { ...s, collapsed: !s.collapsed } : s)),
  };
}

export function toggleSectionHidden(prefs: AccountsLayoutPrefs, id: string): AccountsLayoutPrefs {
  if (id === UNGROUPED_ID) return prefs;
  return {
    ...prefs,
    sections: prefs.sections.map((s) => (s.id === id ? { ...s, hidden: !s.hidden } : s)),
  };
}

function stripKey(prefs: AccountsLayoutPrefs, acctKey: string): AccountsLayoutPrefs {
  return {
    ...prefs,
    sections: prefs.sections.map((s) => ({ ...s, accountKeys: s.accountKeys.filter((k) => k !== acctKey) })),
    ungroupedOrder: prefs.ungroupedOrder.filter((k) => k !== acctKey),
  };
}

export function assignAccountToSection(
  prefs: AccountsLayoutPrefs,
  acctKey: string,
  sectionId: string | null,
): AccountsLayoutPrefs {
  const stripped = stripKey(prefs, acctKey);
  if (!sectionId || sectionId === UNGROUPED_ID || !stripped.sections.some((s) => s.id === sectionId)) {
    return { ...stripped, ungroupedOrder: [...stripped.ungroupedOrder, acctKey] };
  }
  return {
    ...stripped,
    sections: stripped.sections.map((s) =>
      s.id === sectionId ? { ...s, accountKeys: [...s.accountKeys, acctKey] } : s,
    ),
  };
}

export function reorderAccountInSection(
  prefs: AccountsLayoutPrefs,
  sectionId: string | null,
  acctKey: string,
  dir: -1 | 1,
  visibleOrderKeys?: string[],
): AccountsLayoutPrefs {
  const targetId = !sectionId || sectionId === UNGROUPED_ID ? null : sectionId;
  const currentKeys = targetId
    ? prefs.sections.find((s) => s.id === targetId)?.accountKeys ?? []
    : prefs.ungroupedOrder;
  const base = visibleOrderKeys?.length ? [...visibleOrderKeys] : [...currentKeys];
  if (!base.includes(acctKey)) base.push(acctKey);
  const idx = base.indexOf(acctKey);
  const next = idx + dir;
  if (idx < 0 || next < 0 || next >= base.length) return prefs;
  [base[idx], base[next]] = [base[next], base[idx]];
  // Preserve any keys not currently visible at the end.
  for (const k of currentKeys) {
    if (!base.includes(k)) base.push(k);
  }
  if (!targetId) return { ...prefs, ungroupedOrder: base };
  return {
    ...prefs,
    sections: prefs.sections.map((s) => (s.id === targetId ? { ...s, accountKeys: base } : s)),
  };
}

export function moveAccountBefore(
  prefs: AccountsLayoutPrefs,
  draggedKey: string,
  targetKey: string,
  targetSectionId: string | null,
): AccountsLayoutPrefs {
  if (draggedKey === targetKey) return prefs;
  const stripped = stripKey(prefs, draggedKey);
  const targetId = !targetSectionId || targetSectionId === UNGROUPED_ID ? null : targetSectionId;
  const insert = (list: string[]) => {
    const out = [...list];
    const idx = out.indexOf(targetKey);
    if (idx < 0) {
      out.push(targetKey);
      out.splice(out.length - 1, 0, draggedKey);
    } else {
      out.splice(idx, 0, draggedKey);
    }
    return out;
  };
  if (!targetId) return { ...stripped, ungroupedOrder: insert(stripped.ungroupedOrder) };
  return {
    ...stripped,
    sections: stripped.sections.map((s) => (s.id === targetId ? { ...s, accountKeys: insert(s.accountKeys) } : s)),
  };
}

export function groupByBrokerPreset(prefs: AccountsLayoutPrefs, accts: Acct[]): AccountsLayoutPrefs {
  const brokers: string[] = [];
  for (const a of accts) {
    if (!brokers.includes(a.broker)) brokers.push(a.broker);
  }
  let seq = prefs.nextSectionSeq;
  const sections: AccountSection[] = brokers.map((broker) => ({
    id: `sec-${seq++}`,
    title: broker,
    collapsed: false,
    hidden: false,
    accountKeys: accts.filter((a) => a.broker === broker).map((a) => a.key),
  }));
  return {
    ...prefs,
    sections,
    ungroupedOrder: [],
    sortBy: "custom",
    nextSectionSeq: seq,
  };
}

/** True when all reported balances/available are 0 or absent AND no positions/working orders exist. */
export function isZeroAccount(a: Acct): boolean {
  if (!a.read) return false;
  if ((a.positions ?? []).length > 0) return false;
  if ((a.working ?? []).length > 0) return false;
  if ((a.orders?.working ?? 0) > 0) return false;
  const availZero = typeof a.available !== "number" || Math.abs(a.available) < 0.005;
  const cashZero = typeof a.cash !== "number" || Math.abs(a.cash) < 0.005;
  const figsZero = a.figures.every((f) => typeof f.value !== "number" || Math.abs(f.value) < 0.005);
  return availZero && cashZero && figsZero;
}

export function filterAccounts(
  accts: Acct[],
  prefs: AccountsLayoutPrefs,
): Acct[] {
  const hiddenSet = new Set(prefs.hiddenAccounts);
  return accts.filter((a) => {
    if (a.hidden || hiddenSet.has(a.key)) return false;
    if (prefs.brokerFilter !== "ALL" && a.broker !== prefs.brokerFilter) return false;
    if (prefs.modeFilter === "live" && !a.live) return false;
    if (prefs.modeFilter === "paper" && a.live) return false;
    if (prefs.hideZero && isZeroAccount(a)) return false;
    return true;
  });
}

function accountSortValue(a: Acct): number {
  if (typeof a.available === "number" && Number.isFinite(a.available)) return a.available;
  const eq = a.figures.find((f) => f.key === "equity" || f.key === "portfolio_value");
  if (eq && Number.isFinite(eq.value)) return eq.value;
  return -Infinity;
}

function sortAccounts(list: Acct[], prefs: AccountsLayoutPrefs, customOrder: string[]): Acct[] {
  const copy = [...list];
  if (prefs.sortBy === "broker") {
    return copy.sort((a, b) => a.broker.localeCompare(b.broker) || a.label.localeCompare(b.label));
  }
  if (prefs.sortBy === "value-desc") {
    return copy.sort((a, b) => accountSortValue(b) - accountSortValue(a) || a.label.localeCompare(b.label));
  }
  if (prefs.sortBy === "live-first") {
    return copy.sort((a, b) => Number(b.live) - Number(a.live) || a.broker.localeCompare(b.broker) || a.label.localeCompare(b.label));
  }
  const order = new Map(customOrder.map((k, i) => [k, i]));
  return copy.sort((a, b) => (order.get(a.key) ?? 1e9) - (order.get(b.key) ?? 1e9));
}

export interface GroupedSectionView {
  id: string;
  title: string;
  isCustom: boolean;
  collapsed: boolean;
  hidden: boolean;
  accounts: Acct[];
}

export interface GroupedResult {
  sections: GroupedSectionView[];
}

export function buildGroupedSections(
  allAccts: Acct[],
  prefs: AccountsLayoutPrefs,
): GroupedResult {
  const filtered = filterAccounts(allAccts, prefs);
  const byKey = new Map(filtered.map((a) => [a.key, a]));
  const assigned = new Set<string>();

  const sections: GroupedSectionView[] = [];

  for (const sec of prefs.sections) {
    if (sec.hidden) {
      // Still mark keys as assigned so hidden headers don't dump their cards into Other Accounts.
      for (const k of sec.accountKeys) assigned.add(k);
      // Organize is where a header is put back: its name, without its cards.
      if (prefs.organize) sections.push({ id: sec.id, title: sec.title, isCustom: true, collapsed: true, hidden: true, accounts: [] });
      continue;
    }
    const items: Acct[] = [];
    for (const k of sec.accountKeys) {
      if (assigned.has(k)) continue;
      assigned.add(k);
      const a = byKey.get(k);
      if (a) items.push(a);
    }
    const sorted = sortAccounts(items, prefs, sec.accountKeys);
    if (!sorted.length && !prefs.organize && prefs.brokerFilter !== "ALL") continue;
    sections.push({
      id: sec.id,
      title: sec.title,
      isCustom: true,
      collapsed: sec.collapsed,
      hidden: false,
      accounts: sorted,
    });
  }

  const ungroupedItems = filtered.filter((a) => !assigned.has(a.key));
  const sortedUngrouped = sortAccounts(ungroupedItems, prefs, prefs.ungroupedOrder);
  if (sortedUngrouped.length || prefs.sections.length === 0) {
    sections.push({
      id: UNGROUPED_ID,
      title: prefs.ungroupedTitle,
      isCustom: false,
      collapsed: prefs.ungroupedCollapsed,
      hidden: false,
      accounts: sortedUngrouped,
    });
  }

  return { sections };
}

export interface HoldingRow {
  acct: Acct;
  acctKey: string;
  broker: string;
  label: string;
  mode: string;
  live: boolean;
  symbol: string;
  qty: number;
  avg: number | null;
  price: number | null;
  value: number | null;
  /** Dollars paid, as the server counts an option's contracts. */
  cost: number | null;
  pl: number | null;
  plPct: number | null;
  src: string;
}

export interface WorkingRow {
  acctKey: string;
  broker: string;
  label: string;
  mode: string;
  live: boolean;
  order: Work;
  src: string;
}

export interface ModeTotal {
  positions: number;
  working: number;
  value: number;
  pl: number | null;
  plPct: number | null;
  unpriced: number;
}

export interface AggregatedHoldings {
  positions: HoldingRow[];
  working: WorkingRow[];
  live: ModeTotal;
  paper: ModeTotal;
}

function summarize(rows: HoldingRow[], workingCount: number): ModeTotal {
  let value = 0;
  let plSum = 0;
  let costSum = 0;
  let hasPl = false;
  let unpriced = 0;
  for (const r of rows) {
    if (typeof r.value === "number" && Number.isFinite(r.value)) value += r.value;
    if (typeof r.pl === "number" && Number.isFinite(r.pl)) {
      plSum += r.pl;
      hasPl = true;
      costSum += r.cost ?? 0;
    } else {
      unpriced++;
    }
  }
  return {
    positions: rows.length,
    working: workingCount,
    value,
    pl: hasPl ? plSum : null,
    plPct: hasPl && costSum > 0 ? (plSum / costSum) * 100 : null,
    unpriced,
  };
}

export function aggregateHoldings(accts: Acct[]): AggregatedHoldings {
  const positions: HoldingRow[] = [];
  const working: WorkingRow[] = [];
  for (const a of accts) {
    for (const p of a.positions ?? []) {
      const q = typeof p.qty === "number" && Number.isFinite(p.qty) ? p.qty : 0;
      const avg = typeof p.avg === "number" && Number.isFinite(p.avg) ? p.avg : null;
      const px = typeof p.price === "number" && Number.isFinite(p.price) ? p.price : null;
      const value = typeof p.value === "number" && Number.isFinite(p.value) ? p.value : px !== null ? px * q : null;
      // A null from the server means it cannot tell: working it out here would guess the unit.
      const pl = typeof p.pl === "number" && Number.isFinite(p.pl) ? p.pl : p.pl === undefined && avg !== null && px !== null ? (px - avg) * q : null;
      const cost = typeof p.cost === "number" && Number.isFinite(p.cost) ? Math.abs(p.cost) : p.cost === undefined && avg !== null && q !== 0 ? Math.abs(avg * q) : null;
      const plPct = pl !== null && cost ? (pl / cost) * 100 : null;
      positions.push({
        acct: a,
        acctKey: a.key,
        broker: a.broker,
        label: a.label,
        mode: a.mode,
        live: a.live,
        symbol: String(p.symbol ?? ""),
        qty: q,
        avg,
        price: px,
        value,
        cost,
        pl,
        plPct,
        src: a.positions_src || `${a.broker} positions`,
      });
    }
    for (const o of a.working ?? []) {
      working.push({
        acctKey: a.key,
        broker: a.broker,
        label: a.label,
        mode: a.mode,
        live: a.live,
        order: o,
        src: a.working_src || `${a.broker} working orders`,
      });
    }
  }
  const livePos = positions.filter((r) => r.live);
  const paperPos = positions.filter((r) => !r.live);
  const liveWork = working.filter((w) => w.live).length;
  const paperWork = working.filter((w) => !w.live).length;
  return {
    positions,
    working,
    live: summarize(livePos, liveWork),
    paper: summarize(paperPos, paperWork),
  };
}
