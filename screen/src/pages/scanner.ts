import { FIVE, SOUND_CHOICES, chimes, setSoundChoice, soundChoice, type Sound } from "../sounds";
import { get, getWithin, post, errorOf } from "../api";
import { h, num, note, clear, hint, panel } from "../ui";
import { clock } from "../fmt";
import { openWindow, popOut } from "../windows";
import { alpacaStatus, chartView, moomooStatus, schwabStatus, webullStatus, type ChartView, type ChartState } from "../chart";
import { linkOk, releaseMark } from "../news";
import { onLiveNews, onScannerLive, sameHeadlineMinute, setScannerSymbols, type LiveNewsItem } from "../newsstream";
import { tradeLogPanel } from "./tradelog";
import { reportCardPanel } from "./reportcard";
import { checklistPanel } from "./checklist";
import { haltLinesFor } from "../haltlines";
import { haltChip, haltFact, haltLine, haltList } from "../halts";
import { askjButton, inplayNow } from "../inplay";
import { addButton } from "../picks";
import { rowMore, stockAt } from "../stockmenu";
import { say } from "../notices";
import { tileSend } from "../daytrade/page";
import { hodScannerView, type HodWorkspaceTab } from "../scanner/hodview";
import { atMost, CHIME_MS, healthLight, hearLight } from "../scanner/live";

export const REFRESH_MS = 5000;
/** The kept alerts come live: they are asked for every third refresh only in case the live connection is down. */
const ALERTS_EVERY = 3;
const ALERTS_WAIT_MS = 10_000;
export const PRESETS = ["5 PILLARS", "A QUALITY"];
export const FIVE_PILLARS_DEFAULTS = {
  up_min_pct: 10,
  relvol_min: 5,
  price_min: 2,
  price_max: 20,
  float_max: 20_000_000,
  hours: null,
};
export const SORTS: [string, string][] = [
  ["rank", "RANK"],
  ["met", "MET"],
  ["setup_pct", "SETUP %"],
  ["news_new", "NEWS NEWEST"],
  ["news_old", "NEWS OLDEST"],
  ["volume", "VOL"],
  ["change", "% UP"],
  ["relvol", "REL VOL"],
  ["dollar_vol", "$ VOL"],
  ["spread", "SPREAD"],
  ["pm_vol", "PM %"],
  ["five_min", "5-MIN %"],
  ["gap", "GAP"],
  ["price", "PRICE"],
  ["float", "FLOAT"],
  ["rotation", "ROT"],
  ["atr_mult", "ATR×"],
  ["theme", "THEME"],
  ["body_ratio", "BODY×"],
];
export interface Col {
  id: string;
  label: string;
  sort: string | null;
  num: boolean;
}
export const COLUMNS: Col[] = [
  { id: "symbol", label: "SYMBOL", sort: "rank", num: false },
  { id: "met", label: "MET", sort: "met", num: true },
  { id: "setup_pct", label: "SETUP %", sort: "setup_pct", num: true },
  { id: "up", label: "1 UP", sort: "change", num: true },
  { id: "relvol", label: "2 REL VOL", sort: "relvol", num: true },
  { id: "price", label: "3 PRICE", sort: "price", num: true },
  { id: "float", label: "4 FLOAT", sort: "float", num: true },
  { id: "news", label: "5 NEWS", sort: "news_new", num: false },
  { id: "catalyst", label: "CATALYST", sort: null, num: false },
  { id: "industry", label: "INDUSTRY", sort: null, num: false },
  { id: "country", label: "COUNTRY", sort: null, num: false },
  { id: "vol", label: "VOL", sort: "volume", num: true },
  { id: "dvol", label: "$ VOL", sort: "dollar_vol", num: true },
  { id: "spread", label: "SPREAD", sort: "spread", num: true },
  { id: "pm", label: "PM %", sort: "pm_vol", num: true },
  { id: "five", label: "5-MIN %", sort: "five_min", num: true },
  { id: "gap", label: "GAP", sort: "gap", num: true },
  { id: "rot", label: "ROT", sort: "rotation", num: true },
  { id: "atr", label: "ATR×", sort: "atr_mult", num: true },
  { id: "theme", label: "THEME", sort: "theme", num: false },
  { id: "setup", label: "SETUP", sort: null, num: false },
  { id: "body", label: "BODY×", sort: "body_ratio", num: true },
];
export const colById = (id: string): Col | undefined => COLUMNS.find((c) => c.id === id);

export interface ColPrefs {
  order: string[];
  hidden: string[];
}
const colKey = (preset: string) => `sc.cols.${preset}`;
export function colPrefs(preset: string): ColPrefs {
  const ids = COLUMNS.map((c) => c.id);
  try {
    const p = JSON.parse(localStorage.getItem(colKey(preset)) ?? "null");
    if (p && Array.isArray(p.order) && Array.isArray(p.hidden)) {
      const order = (p.order as unknown[]).map(String).filter((id) => ids.includes(id));
      for (const [i, id] of ids.entries()) {
        if (order.includes(id)) continue;
        const before = ids.slice(0, i).reverse().find((x) => order.includes(x));
        order.splice(before ? order.indexOf(before) + 1 : 0, 0, id);
      }
      return { order, hidden: (p.hidden as unknown[]).map(String).filter((id) => ids.includes(id) && id !== "symbol") };
    }
  } catch {
  }
  return { order: ids, hidden: [] };
}
export function saveColPrefs(preset: string, p: ColPrefs | null) {
  if (p) localStorage.setItem(colKey(preset), JSON.stringify(p));
  else localStorage.removeItem(colKey(preset));
}
export function visibleCols(p: ColPrefs): Col[] {
  return p.order.filter((id) => !p.hidden.includes(id)).map((id) => colById(id)!).filter(Boolean);
}
export function moveCol(p: ColPrefs, from: string, to: string): ColPrefs {
  if (from === to) return p;
  const order = p.order.filter((id) => id !== from);
  order.splice(order.indexOf(to) + (p.order.indexOf(from) < p.order.indexOf(to) ? 1 : 0), 0, from);
  return { ...p, order };
}
const DEFAULT_COLS = (): Col[] => COLUMNS;

const SORT_VALUE: Record<string, (r: any) => unknown> = {
  setup_pct: (r) => r.setup_pct?.pct,
  change: (r) => r.change_pct,
  relvol: (r) => r.relvol,
  dollar_vol: (r) => r.dollar_volume,
  spread: (r) => (typeof r.spread_pct === "number" ? -r.spread_pct : null),
  pm_vol: (r) => r.pm_vol_pct,
  five_min: (r) => r.five_min_relvol,
  price: (r) => (typeof r.price === "number" ? -r.price : null),
  float: (r) => (typeof r.float?.shares === "number" ? -r.float.shares : null),
  rotation: (r) => r.rotation?.times,
  volume: (r) => r.volume,
  gap: (r) => r.gap_pct,
  atr_mult: (r) => r.atr_multiple,
  body_ratio: (r) => r.body_expansion?.best_ratio,
};
export const isDeadRow = (r: any): boolean => r?.dead === true || r?.print_stale === true;
export const rowTier = (r: any): number => (isDeadRow(r) ? 1 : 0);
/** The day's % may be measured across a split. */
export const splitCheck = (r: any): boolean => r?.reverse_split?.check === true;
export const SPLIT_WHY = "Yesterday's close may be from before a split, so the % may be wrong";

export function sortScannerRows(rows: any[], by: string): void {
  const tier = rowTier;
  const pct = (r: any): number | null => (typeof r.change_pct === "number" && Number.isFinite(r.change_pct) ? r.change_pct : null);
  const byPct = (a: any, b: any): number => {
    const x = pct(a);
    const y = pct(b);
    if (x !== null && y !== null) return y - x;
    if (x !== null) return -1;
    if (y !== null) return 1;
    return 0;
  };
  if (by === "met") {
    const m = (r: any): number => (typeof r.score?.met === "number" ? r.score.met : 0);
    rows.sort((a, b) => tier(a) - tier(b) || m(b) - m(a) || byPct(a, b));
    return;
  }
  if (by === "news_new" || by === "news_old") {
    const at = (r: any): number | null => {
      if (r.news?.state !== "found") return null;
      const t = Date.parse(String(r.news?.at ?? ""));
      return Number.isFinite(t) ? t : null;
    };
    rows.sort((a, b) => {
      const u = tier(a) - tier(b);
      if (u !== 0) return u;
      const x = at(a);
      const y = at(b);
      if (x !== null && y !== null) return (by === "news_new" ? y - x : x - y) || byPct(a, b);
      if (x !== null) return -1;
      if (y !== null) return 1;
      return byPct(a, b);
    });
    return;
  }
  const val = SORT_VALUE[by];
  if (!val) {
    rows.sort((a, b) => tier(a) - tier(b));
    return;
  }
  const key = (r: any): number | null => {
    const v = val(r);
    return typeof v === "number" && Number.isFinite(v) ? v : null;
  };
  rows.sort((a, b) => {
    const u = tier(a) - tier(b);
    if (u !== 0) return u;
    const x = key(a);
    const y = key(b);
    if (x !== null && y !== null) return y - x;
    if (x !== null) return -1;
    if (y !== null) return 1;
    return 0;
  });
}
export const OFF_WORDS = "OFF: switch on in Setup";
export const THIN_WORDS = "Under 500,000 shares today: thin.";

const GROUPS: [string, string][] = [
  ["meets_all", "MEETS ALL 5"],
  ["one_short", "ONE SHORT"],
  ["two_or_more", "TWO OR MORE SHORT"],
];

export const millions = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `${(x / 1e6).toFixed(x >= 1e8 ? 0 : 1)}M` : "—");
export const times = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `${x.toFixed(1)}x` : "—");
const RELVOL_BASIS: Record<string, string> = {
  day: "the day's total against the average day: no time-of-day profile yet",
  at_least: "at least this: the normal by this time of day is under 10,000 shares and is counted as 10,000",
};
export const relvolText = (r: any): string => (r.relvol_basis === "at_least" ? "≥" : "") + times(r.relvol);
const oneExchange = (r: any): string => (r.relvol_read?.tape === "one_exchange" ? "one exchange only" : "");
/** Why the pillar has no relative volume to go by; a number that may only be too low is still shown. */
export function relvolWhy(r: any): string {
  const why = r.relvol_read?.why;
  return why ? `${times(r.relvol) === "—" ? "unknown" : "not counted"}: ${String(why)}` : "";
}
/** What a relative volume is measured against, or why there is none. A row saved earlier has the basis at most. */
export function relvolWords(r: any): string {
  const read = r.relvol_read;
  return [
    relvolWhy(r),
    times(r.relvol) === "—" ? "" : (RELVOL_BASIS[r.relvol_basis] ?? "today's volume against the normal by this time of day"),
    read?.source && read.at ? `volume from ${String(read.source)} at ${clock(read.at)}` : "",
  ]
    .filter(Boolean)
    .join("; ");
}
export const volumeWords = (x: unknown): string => {
  if (typeof x !== "number" || !Number.isFinite(x)) return "—";
  return x >= 1e6 ? `${(x / 1e6).toFixed(2)}M` : x >= 1e3 ? `${(x / 1e3).toFixed(0)}K` : String(Math.round(x));
};
const usd = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `$${x.toFixed(2)}` : "—");
export const usdCompact = (x: unknown): string => {
  if (typeof x !== "number" || !Number.isFinite(x)) return "—";
  if (x >= 1e9) return `$${(x / 1e9).toFixed(1)}B`;
  if (x >= 1e6) return `$${(x / 1e6).toFixed(1)}M`;
  if (x >= 1e3) return `$${Math.round(x / 1e3)}k`;
  return `$${Math.round(x)}`;
};
export const spreadWords = (usdVal: unknown, pctVal: unknown): string => {
  if (typeof usdVal !== "number" || !Number.isFinite(usdVal) || typeof pctVal !== "number" || !Number.isFinite(pctVal)) return "—";
  return `$${usdVal.toFixed(2)} (${pctVal.toFixed(1)}%)`;
};
export const pmPctWords = (x: unknown): string => {
  if (typeof x !== "number" || !Number.isFinite(x)) return "—";
  return x < 10 ? `${x.toFixed(1)}%` : `${Math.round(x)}%`;
};
export const pmOffWords = (r: any): string =>
  typeof r.pm_vol_pct === "number" ? `under ${r.pm_valid_min_pct ?? 10}% of 20d avg` : "20d average unknown";
export const ageWords = (secs: number): string => (secs < 90 ? `${Math.max(0, Math.round(secs))} sec old` : `${Math.round(secs / 60)} min old`);

export function marks(r: any): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [p, c] of r?.score?.checks ?? []) out[p] = c;
  return out;
}

const cls = (c: string | undefined) => (c === "pass" ? "ok" : c === "fail" ? "bad" : "warn");
const mark = (c: string | undefined) => (c === "fail" ? " ✕" : c === "unknown" ? " ?" : "");

export function floatCell(f: any): { text: string; title: string } {
  switch (f?.state) {
    case "manual":
      return { text: `${millions(f.shares)} you`, title: `set by you ${f.set_on}` };
    case "known":
      return { text: millions(f.shares), title: `${f.source}, as of ${f.as_of}` };
    case "ceiling":
      return { text: `≤${millions(f.shares)}`, title: `shares outstanding (${f.form}, ${f.as_of}): the float is at most this` };
    case "may_be_stale":
      return { text: `${millions(f.shares)} old?`, title: `may be stale: ${f.why} (${f.source}, ${f.as_of})` };
    default:
      return { text: "unknown", title: String(f?.why ?? "") };
  }
}

export function newsCell(n: any): { text: string; kind: string } {
  switch (n?.state) {
    case "found":
      return { text: `${nowAgo(n.at)}`, kind: "found" };
    case "none_found":
      return { text: "NONE ✕", kind: "none" };
    default:
      return { text: "NOT CHECKED", kind: "unk" };
  }
}

function nowAgo(at: unknown): string {
  const t = Date.parse(String(at ?? ""));
  if (!Number.isFinite(t)) return "—";
  const m = Math.max(0, Math.round((Date.now() - t) / 60000));
  return m < 60 ? `${m}m ago` : `${Math.floor(m / 60)}h ${m % 60}m ago`;
}

function flame(fresh: unknown): HTMLElement | null {
  return typeof fresh === "string" ? h("span", { class: `flame ${fresh}` }) : null;
}

const LANE_LABELS: [string, string][] = [
  ["all", "All"],
  ["fresh", "Fresh news (<24h)"],
  ["older", "Older news"],
  ["none", "No news found"],
];

function laneBadge(nl: any): HTMLElement | null {
  if (!nl || typeof nl.lane !== "string") return null;
  const clsName = nl.lane === "fresh" ? "fresh" : nl.lane === "older" ? "older" : "none";
  const tip = nl.headline
    ? `${nl.label}: ${nl.headline} (${nl.source ?? ""}, ${nl.hours ?? "?"}h ago)`
    : String(nl.why ?? nl.label ?? "");
  return h("span", { class: `lane ${clsName}`, title: tip }, String(nl.label ?? nl.lane));
}

export function listingStrip(l: any, omitRevSplit = false): HTMLElement | null {
  if (!l) return null;
  const badges: HTMLElement[] = [];
  const ex = l.exchange;
  if (ex?.state === "known") {
    const exCls = ex.group === "NASDAQ" ? "ex-nasdaq" : ex.group === "NYSE" || ex.group === "AMEX" ? "ex-warn" : "ex-other";
    const exTip =
      ex.indicative_halts === true
        ? `Indicative halt prices (${ex.source ?? ""})`
        : ex.indicative_halts === false
          ? `No indicative halt prices on NYSE/AMEX (${ex.source ?? ""})`
          : String(ex.source ?? ex.label ?? "");
    badges.push(h("span", { class: `lb ${exCls}`, title: exTip }, String(ex.label ?? ex.group)));
  } else {
    badges.push(h("span", { class: "lb ex-unk", title: "Exchange unknown" }, "EX?"));
  }
  const ctry = l.country;
  if (ctry?.state === "known") {
    const cCls = ctry.high_risk ? "ctry-risk" : ctry.foreign ? "ctry-foreign" : "ctry-us";
    badges.push(h("span", { class: `lb ${cCls}`, title: `${ctry.name} (${ctry.source ?? "SEC"})` }, String(ctry.code ?? ctry.name)));
  } else if (ctry?.why) {
    badges.push(h("span", { class: "lb ex-unk", title: String(ctry.why) }, "CTRY?"));
  }
  for (const ca of l.corporate_actions?.marks ?? []) {
    if (omitRevSplit && ca.code === "reverse_split") continue;
    const caCls = ca.tone === "warn" ? "ca-warn" : "ca-info";
    badges.push(h("span", { class: `lb ${caCls}`, title: `${ca.detail ?? ""} (${ca.source ?? ""})` }, String(ca.label)));
  }
  return h("span", { class: "lb-strip" }, ...badges);
}

const SOURCE_BRANDS: [string, string][] = [
  ["Schwab", "SCHWAB"],
  ["Alpaca", "ALPACA"],
  ["Webull", "WEBULL"],
];
export function sourceBadges(foundBy: unknown): HTMLElement | null {
  const feeds = Array.isArray(foundBy) ? foundBy.map(String) : [];
  const badges = SOURCE_BRANDS.flatMap(([word, label]) => {
    const mine = feeds.filter((f) => f.startsWith(word));
    return mine.length ? [h("span", { class: `lb src src-${label.toLowerCase()}`, title: `Found by ${mine.join(", ")}` }, label)] : [];
  });
  return badges.length ? h("span", { class: "lb-strip src-strip" }, ...badges) : null;
}

export function lastSessionBox(ls: any, pick: (s: string) => void, picked = ""): HTMLElement | null {
  const rows: any[] = ls?.rows ?? [];
  if (!rows.length) return null;
  const selSym = picked.trim().toUpperCase();
  const pct = (x: unknown) => (typeof x === "number" && Number.isFinite(x) ? `${x >= 0 ? "+" : ""}${x.toFixed(1)}%` : "—");
  return h(
    "div",
    { class: "last-session" },
    h("div", { class: "row" }, h("span", { class: "ls-label" }, String(ls.label ?? "last session")), hint(`Last session's gainers (${(ls.from ?? []).join(" and ")}) until today's prints arrive.`, "the last session")),
    h(
      "div",
      { class: "scroll ls-scroll" },
      h(
        "table",
        { class: "dense" },
        h("thead", {}, h("tr", {}, h("th", {}, "SYMBOL"), h("th", { class: "num" }, "% UP"), h("th", { class: "num" }, "PRICE"), h("th", { class: "num" }, "VOL"))),
        h(
          "tbody",
          {},
          ...rows.map((r) => {
            const isSel = Boolean(selSym && String(r.symbol ?? "").toUpperCase() === selSym);
            const tr = h(
              "tr",
              { class: `pick${isSel ? " sel" : ""}`, "data-ls": r.symbol, tabindex: "0" },
              h("td", {}, h("span", { class: "sym" }, r.symbol), rowMore(String(r.symbol)), sourceBadges(r.sources)),
              h("td", { class: "num ok" }, pct(r.change_pct)),
              h("td", { class: "num" }, usd(r.price)),
              h("td", { class: "num" }, volumeWords(r.volume)),
            );
            tr.addEventListener("click", () => pick(r.symbol));
            tr.addEventListener("keydown", (e) => {
              if ((e as KeyboardEvent).key === "Enter") pick(r.symbol);
            });
            return stockAt(tr, String(r.symbol), r.price ?? null);
          }),
        ),
      ),
    ),
  );
}

export function newsLaneBar(
  active: string,
  counts: Record<string, number> | undefined,
  onLane: (lane: string) => void,
  highlightFresh = false,
): HTMLElement {
  return h(
    "div",
    { class: "row lane-bar" },
    h("span", { class: "dim" }, "News lane:"),
    ...LANE_LABELS.map(([key, label]) => {
      const count = typeof counts?.[key] === "number" ? ` (${counts[key]})` : "";
      const freshCls = highlightFresh && key === "fresh" ? " news-fresh" : "";
      const b = h(
        "button",
        { type: "button", class: `chip${active === key ? " on" : ""}${freshCls}`, "data-lane": key, "aria-pressed": String(active === key) },
        `${label}${count}`,
      );
      b.addEventListener("click", () => onLane(key));
      return b;
    }),
  );
}

const ATR_FILTERS: [number | null, string][] = [
  [null, "All"],
  [2, "≥ 2x"],
  [3, "≥ 3x"],
  [5, "≥ 5x"],
];

export function atrFilterBar(active: number | null, onAtr: (v: number | null) => void): HTMLElement {
  return h(
    "div",
    { class: "row lane-bar" },
    h("span", { class: "dim" }, "ATR multiple:"),
    ...ATR_FILTERS.map(([val, label]) => {
      const on = active === val;
      const b = h("button", { type: "button", class: `chip${on ? " on" : ""}`, "data-atr": val === null ? "all" : String(val), "aria-pressed": String(on) }, label);
      b.addEventListener("click", () => onAtr(val));
      return b;
    }),
  );
}

function themeCell(th: any): HTMLElement {
  if (!th || th.state !== "known") {
    return h("span", { class: "dim", title: "SEC sector/SIC not read yet" }, "—");
  }
  const tip = th.size >= 2
    ? `${th.label} · #${th.rank} of ${th.size} (leader ${th.leader_symbol})`
    : `${th.label} · solo mover`;
  const badge = th.role === "leader"
    ? h("span", { class: "lb th-leader", title: `Theme leader for ${th.label}` }, "LEADER")
    : th.role === "laggard"
      ? h("span", { class: "lb th-lag", title: `Laggard behind ${th.leader_symbol}` }, `#${th.rank}`)
      : null;
  return h("span", { class: "th-cell", title: tip }, h("span", { class: "th-name" }, String(th.label ?? "")), badge);
}

function setupCell(st: any): HTMLElement {
  if (!st) return h("span", { class: "dim" }, "—");
  const mc = st.macd ?? {};
  const mcCls = mc.state === "green" ? "st-ok" : mc.state === "red" ? "st-bad" : mc.state === "caution" ? "st-warn" : "st-unk";
  const vw = st.vwap ?? {};
  const vwCls = vw.state === "above" ? "st-ok" : vw.state === "below" ? "st-bad" : "st-unk";
  const vwLabel = vw.state === "above" ? ">VWAP" : vw.state === "below" ? "<VWAP" : "VWAP?";
  const rt = st.retest;
  const rtTip = rt?.held ? `${String(rt.label)} (${usd(rt.level)} · ${rt.level_tests ?? 1} test)` : "";
  return h(
    "span",
    { class: "st-strip" },
    h("span", { class: `lb ${mcCls}`, title: mc.why ? String(mc.why) : `1m MACD ${typeof mc.macd === "number" ? mc.macd.toFixed(3) : ""}` }, String(mc.label ?? "MACD ?")),
    h("span", { class: `lb ${vwCls}`, title: typeof vw.vwap === "number" ? `VWAP ${usd(vw.vwap)}${typeof vw.diff_pct === "number" ? ` (${signed(vw.diff_pct)})` : ""}` : "VWAP unknown" }, vwLabel),
    rt?.held ? h("span", { class: "lb st-retest", title: rtTip }, String(rt.label ?? "RETEST HELD")) : null,
  );
}

function bodyCell(be: any): { text: string; cls: string; title: string } {
  if (!be) return { text: "—", cls: "dim", title: "" };
  const m1 = be.m1;
  const m5 = be.m5;
  const parts = [
    typeof m1?.ratio === "number" ? `1m: ${m1.ratio.toFixed(1)}x${m1.volume_ok ? "" : " (low vol)"}${m1.close_confirmed === false ? " live" : ""}` : null,
    typeof m5?.ratio === "number" ? `5m: ${m5.ratio.toFixed(1)}x${m5.volume_ok ? "" : " (low vol)"}${m5.close_confirmed === false ? " live" : ""}` : null,
  ].filter(Boolean).join(" · ");
  if (typeof be.best_ratio === "number" && be.volume_ok) {
    const cls = be.direction === "bear" ? "bad" : be.best_ratio >= 2 ? "cy" : "ok";
    const conf = be.close_confirmed === false ? " live" : "";
    return { text: `${be.best_ratio.toFixed(1)}x`, cls, title: `${String(be.best_tf ?? "")}${conf} · ${parts}` };
  }
  if (be.raw_expanded_without_vol) {
    return { text: "low vol", cls: "dim", title: `Body expanded without above-average volume · ${parts}` };
  }
  return { text: "—", cls: "dim", title: parts };
}

export function cautionStrip(c: any): HTMLElement | null {
  if (!c || typeof c !== "object") return null;
  const els: HTMLElement[] = [];
  if (c.china_hk?.flagged) {
    els.push(h("span", { class: "lb ca-warn", title: c.china_hk.detail || c.china_hk.why || "China/HK listed issuer" }, c.china_hk.label || "CN/HK CAUTION"));
  }
  if (c.fades_after_hours?.flagged) {
    els.push(h("span", { class: "lb caut-amber", title: c.fades_after_hours.why || "History of fading after hours" }, c.fades_after_hours.label || "FADES AH"));
  }
  if (c.buy_blocked?.flagged) {
    els.push(h("span", { class: "lb ca-warn", title: c.buy_blocked.why || c.buy_blocked.reason || "Liquidate-only / buy blocked" }, c.buy_blocked.label || "BUY BLOCKED"));
  }
  if (c.no_overnight?.flagged) {
    els.push(h("span", { class: "lb caut-amber", title: c.no_overnight.why || "Overnight trading not offered" }, c.no_overnight.label || "NO OVERNIGHT"));
  }
  return els.length ? h("span", { class: "caution-strip" }, ...els) : null;
}

function cautionFact(kind: string, entry: any): Node | string {
  const words = cautionWords(kind, entry);
  return entry?.flagged ? h("span", { class: "warn" }, words) : words;
}

function cautionWords(kind: string, entry: any): string {
  if (!entry || entry.state === "unknown") {
    return entry?.why ? `unknown — ${String(entry.why)}` : "unknown";
  }
  if (kind === "china_hk") {
    if (entry.flagged) return `YES${entry.code ? ` (${String(entry.code)})` : ""}${entry.detail ? ` — ${String(entry.detail)}` : ""}`;
    return entry.why ? `Clear (${String(entry.why)})` : "Clear";
  }
  if (kind === "fades_after_hours") {
    if (entry.flagged) {
      const worst = typeof entry.worst_fade_pct === "number" ? `, worst ${signed(entry.worst_fade_pct)}` : "";
      return `YES (${entry.faded_days ?? 0}/${entry.total_days ?? 0} days${worst})`;
    }
    return typeof entry.total_days === "number" && entry.total_days > 0
      ? `Clear (${entry.faded_days ?? 0}/${entry.total_days} days)`
      : entry.why ? `Clear (${String(entry.why)})` : "Clear";
  }
  if (kind === "buy_blocked") {
    if (entry.flagged) return `YES (liquidate-only${entry.reason ? `: ${String(entry.reason)}` : ""})`;
    return "Clear";
  }
  if (kind === "no_overnight") {
    return entry.flagged ? "Not offered (NO OVERNIGHT)" : "Offered";
  }
  return "unknown";
}

const heat = (n: unknown): string => (typeof n === "number" && n > 0 ? ` h${n}` : "");
export const TICKS: Record<string, string> = { up: "▲", down: "▼", flat: "•" };

export const flagOf = (code: unknown): string =>
  typeof code === "string" && /^[A-Z]{2}$/.test(code) ? String.fromCodePoint(...[...code].map((c) => 0x1f1e6 + c.charCodeAt(0) - 65)) : "";

function countryCell(c: any): HTMLElement {
  if (c?.state !== "known") return h("td", { class: "dim", title: String(c?.why ?? "SEC submissions not read yet; an unknown country is never hidden") }, "?");
  const code = typeof c.code === "string" ? c.code : null;
  const tip = `${c.name} (${c.source ?? "SEC"})${c.foreign_filer ? "; files as a foreign issuer (20-F, 40-F or 6-K)" : ""}`;
  return h(
    "td",
    { class: `ctry${c.high_risk ? " bad" : c.foreign ? " warn" : ""}`, title: tip },
    code ? `${flagOf(code)} ${code}` : String(c.name),
    c.foreign_filer ? h("span", { class: "lb ctry-foreign ff" }, "F") : null,
  );
}

let card: HTMLElement | null = null;
let cardFor: any = null;
let onCard = false;
let leaveTimer: ReturnType<typeof setTimeout> | null = null;
const LEAVE_MS = 200;
function stopLeave(): void {
  if (leaveTimer) clearTimeout(leaveTimer);
  leaveTimer = null;
}
export function hideCatalystCard(): void {
  stopLeave();
  if (card) card.hidden = true;
  cardFor = null;
  onCard = false;
}
export function closeCatalystCard(): void {
  stopLeave();
  card?.remove();
  card = null;
  cardFor = null;
  onCard = false;
}
/** The table's redraw closes the card unless the pointer is on it. */
export function redrawCatalystCard(): void {
  if (!onCard) hideCatalystCard();
}
let outsideWatch = false;
export function showCatalystCard(c: any, at: HTMLElement): HTMLElement {
  stopLeave();
  if (!card || !card.isConnected) {
    card = h("div", { class: "cat-card", role: "dialog", "aria-label": "Catalyst" });
    card.addEventListener("mouseenter", () => {
      stopLeave();
      onCard = true;
    });
    card.addEventListener("mouseleave", () => {
      onCard = false;
      hideCatalystCard();
    });
    document.body.append(card);
  }
  if (!outsideWatch) {
    outsideWatch = true;
    document.addEventListener("pointerdown", (e) => {
      const t = e.target as Element | null;
      if (!card || card.hidden || (t && (card.contains(t) || t.closest?.(".cat")))) return;
      hideCatalystCard();
    });
  }
  const link = linkOk(c?.link) ? c.link : null;
  clear(
    card,
    h("div", { class: "cat-kind" }, String(c?.kind ?? "")),
    h("div", { class: "cat-head" }, String(c?.headline ?? "")),
    h("div", { class: "dim" }, `${String(c?.source ?? "")} · ${c?.at ? clock(c.at, true) : ""}`),
    link ? h("a", { href: link, target: "_blank", rel: "noopener noreferrer" }, "Open ↗") : null,
  );
  const box = at.getBoundingClientRect();
  card.style.left = `${Math.round(box.left + window.scrollX)}px`;
  card.style.top = `${Math.round(box.bottom + window.scrollY + 2)}px`;
  card.hidden = false;
  cardFor = c;
  return card;
}

function catalystCell(c: any): HTMLElement {
  if (c?.state !== "found") {
    const unknown = c?.state !== "none";
    return h("td", { class: "dim", title: unknown ? String(c?.why ?? "news not checked yet") : "no news in the window" }, unknown ? "?" : "none");
  }
  const kind = String(c.kind ?? "OTHER");
  const td = h("td", { class: "cat", tabindex: "0" }, h("span", { class: `lb cat-${kind.toLowerCase()}` }, kind));
  td.addEventListener("mouseenter", () => showCatalystCard(c, td));
  td.addEventListener("mouseleave", () => {
    stopLeave();
    leaveTimer = setTimeout(() => {
      leaveTimer = null;
      if (!onCard) hideCatalystCard();
    }, LEAVE_MS);
  });
  td.addEventListener("click", (e) => {
    e.stopPropagation();
    if (cardFor === c && card && !card.hidden) hideCatalystCard();
    else showCatalystCard(c, td);
  });
  return td;
}

const levelCell = (label: string, v: unknown, tip: string): HTMLElement =>
  h("span", { class: "lvl", title: tip }, h("span", { class: "dim" }, `${label} `), usd(v));

export function top3Rows(rows: any[]): any[] {
  return [0, 1].flatMap((t) => rows.filter((r) => rowTier(r) === t)).filter((r) => r?.collapsed?.flagged !== true).slice(0, 3);
}

export function top3Box(rows: any[], pick: (s: string) => void): HTMLElement | null {
  const top = top3Rows(rows);
  if (!top.length) return null;
  return h(
    "div",
    { class: "top3" },
    h("span", { class: "dim", title: "The first three rows of the table that are not crash bounces; levels are facts, never a buy or sell call" }, "TOP 3"),
    ...top.map((r) => {
      const vw = r.setup?.vwap;
      const pmTip = r.pm_levels_valid ? "pre-market high (scanner bars and prints)" : `pre-market high; chart levels off: ${pmOffWords(r)}`;
      const b = h(
        "span",
        { class: "top3-row", "data-top": r.symbol },
        h("button", { type: "button", class: "mini sym" }, String(r.symbol)),
        levelCell("HIGH", r.high, `day's high (${r.src_line ?? "scanner prints"})`),
        levelCell("VWAP", vw?.vwap, typeof vw?.vwap === "number" ? "session VWAP from the scanner's 1-minute bars" : "1-minute bars not read yet"),
        levelCell("PM HIGH", r.pm_high, pmTip),
        levelCell("OPEN", r.open, `the open (${r.src_line ?? "scanner prints"})`),
      );
      b.querySelector("button")!.addEventListener("click", () => pick(String(r.symbol)));
      return b;
    }),
  );
}

const foldKey = (k: string) => `sc.fold.${k}`;
function fold(key: string, title: string, n: number, body: HTMLElement): HTMLElement {
  const d = h("details", { class: `sc-sub sub-${key}`, ...(localStorage.getItem(foldKey(key)) === "1" ? { open: "" } : {}) }, h("summary", { class: "dim" }, `${title} (${n})`), body) as HTMLDetailsElement;
  d.addEventListener("toggle", () => localStorage.setItem(foldKey(key), d.open ? "1" : "0"));
  return d;
}

export function subLists(d: any, pick: (s: string) => void): HTMLElement[] {
  const outside: any[] = d?.outside_pillars ?? [];
  const dropped: any[] = d?.dropped ?? [];
  const pickRow = (sym: string, ...cells: (Node | string | null)[]) => {
    const tr = h("tr", { class: "pick", "data-s": sym }, ...cells.map((c) => (c instanceof HTMLElement && c.tagName === "TD" ? c : h("td", {}, c))));
    tr.addEventListener("click", () => pick(sym));
    return stockAt(tr, sym);
  };
  const outBody = outside.length
    ? h(
        "table",
        { class: "dense" },
        h("tbody", {}, ...outside.map((r) => pickRow(String(r.symbol), h("td", {}, String(r.symbol), rowMore(String(r.symbol))), h("td", { class: "num" }, signed(r.change_pct)), h("td", { class: "num" }, usd(r.price)), catalystCell(r.catalyst)))),
      )
    : h("p", { class: "dim" }, "None: over the price range, up 15% or more with news in the window, live.");
  const dropBody = dropped.length
    ? h(
        "table",
        { class: "dense" },
        h("tbody", {}, ...dropped.map((r) => pickRow(String(r.symbol), h("td", {}, String(r.symbol), rowMore(String(r.symbol))), h("td", { class: "num" }, signed(r.change_pct)), h("td", { class: "num" }, usd(r.price)), h("td", { class: "dim" }, (r.reasons ?? []).join(", "))))),
      )
    : h("p", { class: "dim" }, "None: every name up past the % line is in the table.");
  return [fold("outside", "OUTSIDE THE PILLARS", outside.length, outBody), fold("dropped", "DROPPED", dropped.length, dropBody)];
}

export function countryFilter(d: any, onSave: (codes: string[]) => void): HTMLElement {
  const hidden: string[] = Array.isArray(d?.hide_countries) ? d.hide_countries.map(String) : [];
  const seen = new Map<string, string>();
  for (const r of d?.rows ?? []) {
    const c = r?.listing?.country;
    if (c?.state === "known" && typeof c.code === "string") seen.set(c.code, String(c.name ?? c.code));
  }
  for (const code of hidden) if (!seen.has(code)) seen.set(code, code);
  const codes = [...seen.keys()].sort();
  const boxes = codes.map((code) => {
    const box = h("input", { type: "checkbox", "data-ctry": code, ...(hidden.includes(code) ? { checked: "" } : {}) }) as HTMLInputElement;
    box.addEventListener("change", () => onSave(boxes.filter((b) => b.checked).map((b) => String(b.dataset.ctry))));
    return box;
  });
  return h(
    "div",
    { class: "row ctry-filter" },
    h("span", { class: "dim" }, "Hide countries", hint("Rows whose SEC country is ticked are hidden; nothing is hidden unless you tick it. A row with an unknown country is never hidden.", "hide countries")),
    ...(codes.length ? codes.map((code, i) => h("label", { class: "sc-chk", title: seen.get(code) ?? code }, boxes[i], ` ${flagOf(code)} ${code}`)) : [h("span", { class: "dim" }, "no countries read yet")]),
  );
}

export function dailyBox(d: any, onSave: (body: Record<string, unknown>) => void): HTMLElement {
  const dl = d?.daily;
  if (!dl) return h("div", {});
  const sw = (label: string, on: boolean, key: string) => {
    const b = h("button", { type: "button", class: `mini${on ? " on" : ""}`, "aria-pressed": String(on), "data-daily": key }, label);
    b.addEventListener("click", () => onSave({ [key]: !on }));
    return b;
  };
  const lines: number[] = Array.isArray(dl.lines) ? dl.lines : [3, 4, 5];
  const line = h("select", { "aria-label": "Daily list line" }, ...lines.map((n) => h("option", { value: String(n), selected: n === dl.line }, `${n}/5`))) as HTMLSelectElement;
  line.addEventListener("change", () => onSave({ daily_line: Number(line.value) }));
  const keep = h("input", { class: "th", type: "number", step: "1", min: "1", max: String(dl.keep_days_max ?? 30), value: String(dl.keep_days ?? 10), "aria-label": "Daily lists kept" }) as HTMLInputElement;
  keep.addEventListener("change", () => {
    const n = Number(keep.value);
    if (Number.isInteger(n) && n >= 1) onSave({ daily_keep: n });
  });
  const copy = String(dl.copy?.words ?? "");
  return h(
    "div",
    { class: "row daily-box" },
    h(
      "span",
      { class: "dim", title: String(dl.src ?? "") },
      `${dl.name} · ${dl.count ?? 0}`,
      hint(
        "Each symbol goes on today's list the first time its row reaches the line (MET at or above it), with a REACHED alert and a Telegram line, once a day each. Names are only added during the day; one you remove by hand is not put back. Rows hidden by country are left out. The last lists are kept (10 to start, a default you can change); older ones are removed. The list is copied to a Webull watchlist of the same name.",
        "daily list",
      ),
    ),
    sw("Daily list", dl.list === true, "daily_list"),
    sw("Alert", dl.alert === true, "daily_alert"),
    sw("Telegram", dl.telegram === true, "daily_telegram"),
    h("label", { class: "dim" }, "Line ", line),
    h("label", { class: "dim" }, "Keep ", keep, " days"),
    dl.words ? h("span", { class: "dim daily-words" }, String(dl.words)) : null,
    copy ? h("span", { class: "dim daily-copy" }, `Webull: ${copy}`) : null,
  );
}

function rowOf(r: any, picked: string, pick: (s: string) => void, cols: Col[]): HTMLElement {
  const m = marks(r);
  const f = floatCell(r.float);
  const n = newsCell(r.news);
  const stale = r.print_stale === true;
  const dimFloor = r.below_floor === true;
  const dead = isDeadRow(r);
  const floorWhy = typeof r.floor_reason === "string" && r.floor_reason ? r.floor_reason : "";
  const momoBadge = r.is_former_momo
    ? h("span", { class: "momo", title: r.former_momo ? `Former momo: +${Math.round(r.former_momo.gain_pct)}% on ${r.former_momo.day} (within ${r.former_momo.window_days}d)` : "Former momo runner (30%+ in 14d)" }, "MOMO")
    : null;
  const microBadge = r.micro_float
    ? h("span", { class: `lb ${r.micro_float.tier === "sub_1m" ? "micro-nano" : "micro-fl"}`, title: `${r.micro_float.at_least_ceiling ? "≤" : ""}${millions(r.micro_float.shares)} float` }, String(r.micro_float.label))
    : null;
  const rgBadge = r.runaway_gap?.flagged
    ? h("span", { class: "lb rgap", title: `Daily low ${usd(r.runaway_gap.today_low)} > prior high ${usd(r.runaway_gap.prior_high)} (+${Number(r.runaway_gap.gap_pct ?? 0).toFixed(1)}%) on volume` }, "RUNAWAY GAP")
    : null;
  const collapsedBadge = r.collapsed?.flagged
    ? h("span", { class: "lb collapsed-tag", title: r.collapsed.why || "Price < 20% of 52-week high or down > 50% over 5 trading days" }, "CRASH BOUNCE")
    : r.collapsed?.state === "unknown"
      ? h("span", { class: "lb st-unk hist-unk", title: "52-week high or 5-day daily bars not read yet" }, "history unknown")
      : null;
  const splitBadge = splitCheck(r)
    ? h("span", { class: "lb caut-amber rev-split-tag", title: r.reverse_split?.detail || SPLIT_WHY }, "split, check")
    : null;
  const bc = bodyCell(r.body_expansion);
  const rot = r.rotation;
  const rotUnknown = r.float_rotation?.state === "unknown" || (!rot && r.float?.state === "unknown");
  const rotText = rot ? `${rot.at_least ? "≥" : ""}${times(rot.times)}` : rotUnknown ? "unknown" : "—";
  const rotCls = rot ? (rot.mark >= 3 ? "cy" : rot.mark >= 2 ? "ok" : rot.mark >= 1 ? "" : "dim") : rotUnknown ? "warn" : "dim";
  const rotTip = rot ? "today's volume over the float" : rotUnknown ? String(r.float_rotation?.why ?? r.float?.why ?? "float unknown") : "";
  const rv = [r.src_line, relvolWords(r) && `relative volume: ${relvolWords(r)}`].filter(Boolean).join("; ");
  const spreadTip = typeof r.bid === "number" && typeof r.ask === "number" ? `bid ${usd(r.bid)} / ask ${usd(r.ask)}` : r.src_line;
  const pmTip = typeof r.pm_vol_pct === "number" && typeof r.pm_volume === "number" ? `PM vol ${volumeWords(r.pm_volume)} (${pmPctWords(r.pm_vol_pct)} of ${volumeWords(r.avg_vol_20d)} 20d avg); chart levels ${r.pm_levels_valid ? "on" : `off: ${pmOffWords(r)}`}` : r.src_line;
  const cells: Record<string, HTMLElement> = {
    symbol: h("td", {}, h("span", { class: "rank" }, `#${r.rank}`), h("span", { class: "sym" }, r.symbol), addButton(String(r.symbol), "row", () => r.price ?? null), askjButton(String(r.symbol), "row"), haltChip(String(r.symbol)), sourceBadges(r.found_by), collapsedBadge, splitBadge, momoBadge, microBadge, rgBadge, listingStrip(r.listing, splitCheck(r)), cautionStrip(r.caution), stale ? h("span", { class: "dim" }, " stale") : null, dimFloor && floorWhy ? h("span", { class: "floor-why" }, floorWhy) : null, r.checklist?.checked > 0 ? h("span", { class: "badge chk-badge", title: "pre-market checklist ticks saved today" }, ` ✓ ${r.checklist.checked}/${r.checklist.total}`) : null),
    vol: h("td", { class: `num${r.low_volume ? " thin" : ""}${heat(r.heat?.volume)}`, title: r.low_volume ? THIN_WORDS : [r.src_line, oneExchange(r)].filter(Boolean).join("; ") }, volumeWords(r.volume)),
    up: h(
      "td",
      { class: `num ${cls(m.up)}${heat(r.heat?.change)}` },
      typeof r.tick === "string" ? h("span", { class: `tick ${r.tick}`, title: "the last print against the one before" }, TICKS[r.tick] ?? "") : null,
      num(typeof r.change_pct === "number" ? `${r.change_pct >= 0 ? "+" : ""}${r.change_pct.toFixed(1)}%` : "—", splitCheck(r) ? SPLIT_WHY : r.src_line, splitCheck(r) ? "warn" : ""),
      mark(m.up),
    ),
    relvol: h("td", { class: `num ${cls(m.rel_vol)}` }, num(relvolText(r), rv), mark(m.rel_vol)),
    dvol: h("td", { class: "num", title: r.src_line }, num(usdCompact(r.dollar_volume), r.src_line)),
    spread: h("td", { class: "num", title: spreadTip }, num(spreadWords(r.spread_usd, r.spread_pct), spreadTip)),
    pm: h("td", { class: `num ${r.pm_levels_valid ? "ok" : "dim"}`, title: pmTip }, num(pmPctWords(r.pm_vol_pct), pmTip)),
    five: h("td", { class: `num${typeof r.five_min_pct === "number" && r.five_min_pct >= 500 ? " cy" : ""}` }, num(dash(r.five_min_pct, (x) => `${Math.round(x)}%`), r.src_line)),
    gap: h("td", { class: "num" }, num(signed(r.gap_pct), `${r.src_line}; the open against yesterday's close`)),
    news: h(
      "td",
      { class: `${n.kind === "found" ? "ok" : n.kind === "none" ? "bad" : "warn"}${r._liveFresh ? " news-fresh" : ""}` },
      r._liveFresh ? h("span", { class: "nt-new" }, "NEW") : null,
      r._liveFresh ? " " : null,
      flame(r.news_fresh),
      n.text,
      laneBadge(r.news_lane),
    ),
    price: h("td", { class: `num ${cls(m.price)}` }, num(usd(r.price), r.src_line), mark(m.price)),
    float: h("td", { class: `num ${cls(m.float)}${heat(r.heat?.float)}` }, num(f.text, f.title || r.src_line), mark(m.float)),
    rot: h("td", { class: `num ${rotCls}`, title: rotTip }, rotText),
    met: h(
      "td",
      { class: "num" },
      h("span", { class: `met ${r.score?.group === "meets_all" ? "all" : r.score?.group === "one_short" ? "near" : "far"}`, title: (r.missing ?? []).join(", ") }, String(r.score?.shown ?? "")),
      r.score?.group === "one_short" && (r.missing ?? []).length ? h("span", { class: "dim" }, ` ${(r.missing as string[])[0]}`) : null,
    ),
    atr: h(
      "td",
      {
        class: `num${typeof r.atr_multiple === "number" ? (r.atr_multiple >= 3 ? " cy" : r.atr_multiple >= 2 ? " ok" : "") : " dim"}`,
        title: typeof r.atr_14 === "number" ? `today's move ${usd(r.today_move)} / 14d ATR ${usd(r.atr_14)}` : r.src_line,
      },
      times(r.atr_multiple),
    ),
    theme: h("td", {}, themeCell(r.theme)),
    setup: h("td", {}, setupCell(r.setup)),
    setup_pct: h("td", { class: "num", title: String(r.setup_pct?.how ?? "") || null }, typeof r.setup_pct?.pct === "number" ? `${Math.round(r.setup_pct.pct)}%` : "—"),
    catalyst: catalystCell(r.catalyst),
    industry: h("td", { class: r.industry ? "ind" : "dim", title: r.industry ? `${r.industry} (SEC submissions)` : "SEC submissions not read yet" }, r.industry ? String(r.industry) : "?"),
    country: countryCell(r.listing?.country),
    body: h("td", { class: `num ${bc.cls}`, title: bc.title || null }, bc.text),
  };
  const tr = h(
    "tr",
    { class: `pick${r.symbol === picked ? " sel" : ""}${stale ? " stale" : ""}${dimFloor ? " dim-floor" : ""}${dead ? " dead-row" : ""}`, "data-s": r.symbol, tabindex: "0", title: floorWhy || null },
    ...cols.map((c) => {
      const td = cells[c.id];
      td.dataset.col = c.id;
      return td;
    }),
  );
  tr.addEventListener("click", () => pick(r.symbol));
  tr.addEventListener("keydown", (e) => {
    if ((e as KeyboardEvent).key === "Enter") pick(r.symbol);
  });
  return stockAt(tr, String(r.symbol), r.price ?? null);
}

type RowMemo = Map<string, { key: string; tr: HTMLElement }>;
const rowMemos = new WeakMap<(s: string) => void, RowMemo>();

/** The last table's rows, by symbol, kept per page; a row whose data, columns, pick and news age are unchanged keeps its <tr>. */
function memoRow(r: any, picked: string, pick: (s: string) => void, cols: Col[], prev: RowMemo | undefined, next: RowMemo): HTMLElement {
  const sym = typeof r?.symbol === "string" ? r.symbol : "";
  if (!sym || next.has(sym)) return rowOf(r, picked, pick, cols);
  const key = `${cols.map((c) => c.id).join(",")}|${sym === picked}|${inplayNow().symbols.includes(sym)}|${r.news?.state === "found" ? nowAgo(r.news.at) : ""}|${JSON.stringify(r)}`;
  const old = prev?.get(sym);
  const tr = old && old.key === key ? old.tr : rowOf(r, picked, pick, cols);
  next.set(sym, { key, tr });
  return tr;
}

export function tableBody(d: any, picked: string, pick: (s: string) => void, grouped = false, byTheme = false, cols: Col[] = DEFAULT_COLS(), limit: number | null = null): HTMLElement[] {
  redrawCatalystCard();
  const out: HTMLElement[] = [];
  const allRows: any[] = d.rows ?? [];
  const ordered: any[] = [0, 1].flatMap((t) => allRows.filter((r) => rowTier(r) === t));
  const rows: any[] = limit === null ? ordered : ordered.slice(0, limit);
  const span = String(cols.length);
  const prev = rowMemos.get(pick);
  const next: RowMemo = new Map();
  rowMemos.set(pick, next);
  const row = (r: any, p: string, k: (s: string) => void) => memoRow(r, p, k, cols, prev, next);
  if (grouped) {
    const liveRows = rows.filter((r) => !isDeadRow(r));
    const deadRows = rows.filter((r) => isDeadRow(r));
    for (const [g, title] of GROUPS) {
      const rs = liveRows.filter((r) => r.score?.group === g);
      if (!rs.length) continue;
      out.push(h("tr", {}, h("td", { colspan: span, class: "sub" }, title)), ...rs.map((r) => row(r, picked, pick)));
    }
    for (const [g, title] of GROUPS) {
      const rs = deadRows.filter((r) => r.score?.group === g);
      if (!rs.length) continue;
      out.push(h("tr", {}, h("td", { colspan: span, class: "sub" }, title)), ...rs.map((r) => row(r, picked, pick)));
    }
  } else if (byTheme) {
    const appendThemes = (subset: any[]) => {
      const order: string[] = [];
      const byKey = new Map<string, { title: string; rs: any[] }>();
      for (const r of subset) {
        const th = r.theme;
        const k = th?.state === "known" ? `k:${String(th.key ?? th.label)}` : "__unknown";
        const title = th?.state === "known"
          ? (th.size >= 2
            ? `${String(th.label).toUpperCase()} (${th.size} · LEADER ${String(th.leader_symbol ?? "")})`
            : `${String(th.label).toUpperCase()} (SOLO)`)
          : "THEME UNKNOWN";
        if (!byKey.has(k)) {
          order.push(k);
          byKey.set(k, { title, rs: [] });
        }
        byKey.get(k)!.rs.push(r);
      }
      for (const k of order) {
        const grp = byKey.get(k)!;
        out.push(h("tr", {}, h("td", { colspan: span, class: "sub" }, grp.title)), ...grp.rs.map((r) => row(r, picked, pick)));
      }
    };
    appendThemes(rows.filter((r) => rowTier(r) === 0));
    appendThemes(rows.filter((r) => rowTier(r) === 1));
  } else out.push(...rows.map((r) => row(r, picked, pick)));
  const ex: any[] = d.excluded_by_checklist ?? [];
  if (ex.length) {
    out.push(h("tr", {}, h("td", { colspan: span, class: "sub" }, "EXCLUDED BY CHECKLIST")));
    for (const e of ex) out.push(h("tr", {}, h("td", { class: "dim" }, e.symbol), h("td", { colspan: String(Math.max(1, cols.length - 1)), class: "dim" }, String(e.line))));
  }
  return out;
}

export function reversalLaneBody(d: any, picked: string, pick: (s: string) => void): HTMLElement[] {
  if (!d?.on) return [h("p", { class: "dim" }, OFF_WORDS)];
  const rows: any[] = d.reversal_lane?.rows ?? [];
  if (!rows.length) {
    return [h("p", { class: "dim" }, "No climax down-moves right now (down ≥ 10% or ≥ 3× ATR with climax volume). View only.")];
  }
  const cols: [string, boolean][] = [
    ["SYMBOL", false],
    ["DROP", true],
    ["PRICE", true],
    ["VOL", true],
    ["REL VOL", true],
    ["ATR×", true],
    ["TURN / NOTE", false],
    ["NEWS", false],
  ];
  return [
    h(
      "table",
      {},
      h("thead", {}, h("tr", {}, ...cols.map(([label, isNum]) => h("th", { class: isNum ? "num" : "" }, label)))),
      h(
        "tbody",
        {},
        ...rows.map((r) => {
          const dm = r.down_move ?? {};
          const n = newsCell(r.news);
          const dimFloor = r.below_floor === true;
          const floorWhy = typeof r.floor_reason === "string" && r.floor_reason ? r.floor_reason : "";
          const microBadge = r.micro_float
            ? h("span", { class: `lb ${r.micro_float.tier === "sub_1m" ? "micro-nano" : "micro-fl"}` }, String(r.micro_float.label))
            : null;
          const turnBadge =
            dm.turn === "2m_break"
              ? h("span", { class: "lb rev-turn break" }, "2M BREAK")
              : h("span", { class: "lb rev-turn flush" }, "FLUSHING");
          const lodNote = typeof dm.off_lod_pct === "number" && dm.off_lod_pct > 0.1 ? ` (+${dm.off_lod_pct.toFixed(1)}% LOD)` : "";
          const tr = h(
            "tr",
            { class: `pick${r.symbol === picked ? " sel" : ""}${dimFloor ? " dim-floor" : ""}`, "data-rev": r.symbol, tabindex: "0", title: floorWhy || null },
            h("td", {}, h("span", { class: "rank" }, `#${r.lane_rank ?? ""}`), h("span", { class: "sym" }, r.symbol), rowMore(String(r.symbol)), haltChip(String(r.symbol)), microBadge, listingStrip(r.listing)),
            h("td", { class: "num bad" }, typeof r.change_pct === "number" ? `${r.change_pct.toFixed(1)}%` : "—"),
            h("td", { class: "num" }, `${usd(r.price)}${lodNote}`),
            h("td", { class: `num${r.low_volume ? " thin" : ""}` }, volumeWords(r.volume)),
            h("td", { class: "num cy" }, times(r.relvol)),
            h("td", { class: "num" }, times(r.atr_multiple)),
            h("td", {}, turnBadge, h("span", { class: "dim" }, ` ${String(r.note ?? "view only")}`)),
            h(
              "td",
              { class: `${n.kind === "found" ? "ok" : n.kind === "none" ? "bad" : "warn"}${r._liveFresh ? " news-fresh" : ""}` },
              r._liveFresh ? h("span", { class: "nt-new" }, "NEW") : null,
              r._liveFresh ? " " : null,
              flame(r.news_fresh),
              n.text,
            ),
          );
          tr.addEventListener("click", () => pick(r.symbol));
          tr.addEventListener("keydown", (e) => {
            if ((e as KeyboardEvent).key === "Enter") pick(r.symbol);
          });
          return stockAt(tr, String(r.symbol), r.price ?? null);
        }),
      ),
    ),
  ];
}

export function sortFor(c: Col, current: string): string | null {
  if (c.id === "news") return current === "news_new" ? "news_old" : "news_new";
  return c.sort;
}

export function headerRow(sort: string, onSort: (key: string) => void, cols: Col[] = DEFAULT_COLS(), onMove?: (from: string, to: string) => void, onDrag?: (on: boolean) => void): HTMLElement {
  return h(
    "tr",
    {},
    ...cols.map((c) => {
      const on = c.id === "news" ? sort === "news_new" || sort === "news_old" : c.sort === sort;
      const arrow = !on ? "" : c.id === "news" ? (sort === "news_old" ? " ▲" : " ▼") : c.sort === "price" || c.sort === "float" ? " ▲" : " ▼";
      let th: HTMLElement;
      if (!c.sort) th = h("th", { class: c.num ? "num" : "" }, c.label);
      else {
        const b = h("button", { type: "button", class: `hd${on ? " on" : ""}`, "data-sort": c.id === "news" ? "news" : c.sort, title: c.id === "news" ? "Sort by news time: newest, then oldest" : `Sort by ${c.label}` }, c.label, arrow);
        b.addEventListener("click", () => onSort(sortFor(c, sort)!));
        th = h("th", { class: c.num ? "num" : "", "aria-sort": on ? (arrow.includes("▲") ? "ascending" : "descending") : "none" }, b);
      }
      th.dataset.col = c.id;
      if (onMove) {
        th.draggable = true;
        th.addEventListener("dragstart", (e) => {
          (e as DragEvent).dataTransfer?.setData("text/plain", c.id);
          onDrag?.(true);
        });
        th.addEventListener("dragend", () => onDrag?.(false));
        th.addEventListener("dragover", (e) => e.preventDefault());
        th.addEventListener("drop", (e) => {
          e.preventDefault();
          onDrag?.(false);
          const from = (e as DragEvent).dataTransfer?.getData("text/plain") ?? "";
          if (from && colById(from)) onMove(from, c.id);
        });
      }
      return th;
    }),
  );
}

export function columnsMenu(p: ColPrefs, onChange: (p: ColPrefs | null) => void, current?: () => ColPrefs): HTMLElement {
  const btn = h("button", { type: "button", class: "mini", "aria-haspopup": "true", "aria-expanded": "false" }, "Columns") as HTMLButtonElement;
  const list = h("div", { class: "cmenu-list col-list", role: "menu", hidden: true });
  const draw = (cur: ColPrefs): void => {
    const items = cur.order
      .filter((id) => id !== "symbol")
      .map((id) => {
        const box = h("input", { type: "checkbox", checked: !cur.hidden.includes(id), "data-col": id }) as HTMLInputElement;
        box.addEventListener("change", () => {
          const base = current ? current() : cur;
          const next = { ...base, hidden: box.checked ? base.hidden.filter((x) => x !== id) : [...base.hidden, id] };
          onChange(next);
          draw(next);
        });
        return h("label", { class: "col-item" }, box, ` ${colById(id)!.label}`);
      });
    const reset = h("button", { type: "button", class: "mini" }, "Reset");
    reset.addEventListener("click", () => {
      onChange(null);
      draw({ order: COLUMNS.map((c) => c.id), hidden: [] });
    });
    clear(list, ...items, reset);
  };
  draw(p);
  btn.addEventListener("click", () => {
    const opening = list.hidden;
    list.hidden = !opening;
    btn.setAttribute("aria-expanded", String(opening));
  });
  const wrap = h("div", { class: "cmenu col-menu" }, btn, list);
  wrap.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      list.hidden = true;
      btn.setAttribute("aria-expanded", "false");
    }
  });
  return wrap;
}

export const emptyWords = (d: any): string | null => (typeof d.empty_words === "string" ? d.empty_words : null);

export const CHART_SIZES = ["10s", "1m", "5m", "1D"];
export const chartState = (size: string): Partial<ChartState> =>
  size === "1D" ? { range: "6M", size: "1D", inds: ["volume"] } : { range: "1D", size: size as ChartState["size"], inds: ["volume", "vwap", "sessions"], ext: true };
export const TAPE_WORDS = "10-second bars from scanner prints (short list, last 20 min) with window VWAP. Shaded = outside regular hours.";

export function tapeSvg(d: any): SVGElement | HTMLElement {
  const bars: any[] = d?.bars ?? [];
  if (!bars.length) return h("p", { class: "dim" }, "No prints read yet for this name: the tape fills while it is on the short list.");
  const W = 600;
  const H = 180;
  const hi = Math.max(...bars.map((b) => b.high));
  const lo = Math.min(...bars.map((b) => b.low));
  const y = (p: number) => (hi === lo ? H / 2 : H - 6 - ((p - lo) / (hi - lo)) * (H - 12));
  const step = W / Math.max(bars.length, 30);
  const ns = "http://www.w3.org/2000/svg";
  const el = (tag: string, a: Record<string, string>) => {
    const e = document.createElementNS(ns, tag);
    for (const [k, v] of Object.entries(a)) e.setAttribute(k, v);
    return e;
  };
  const svg = el("svg", { viewBox: `0 0 ${W} ${H}`, class: "tape", role: "img", "aria-label": `${d.symbol}: 10-second bars` });
  bars.forEach((b, i) => {
    const x = i * step + step / 2;
    if (b.sess !== "regular") svg.append(el("rect", { x: String(i * step), y: "0", width: String(step), height: String(H), class: "sess" }));
    const up = b.close >= b.open;
    svg.append(el("line", { x1: String(x), x2: String(x), y1: String(y(b.high)), y2: String(y(b.low)), class: up ? "up" : "down" }));
    svg.append(el("rect", { x: String(x - step * 0.3), y: String(y(Math.max(b.open, b.close))), width: String(step * 0.6), height: String(Math.max(1, Math.abs(y(b.open) - y(b.close)))), class: up ? "up" : "down" }));
  });
  const pts = bars.flatMap((b, i) => (typeof b.vwap === "number" ? [`${i * step + step / 2},${y(b.vwap)}`] : []));
  if (pts.length > 1) svg.append(el("polyline", { points: pts.join(" "), class: "vwap" }));
  return svg;
}

function fact(k: string, v: Node | string, title?: string): HTMLElement {
  return h("div", { class: "f", title: title ?? null }, h("span", { class: "k" }, k), h("span", { class: "v" }, v));
}

export function quoteBody(q: any, refresh: () => void, msg: HTMLElement): HTMLElement[] {
  const r = q.row;
  const sym = String(q.symbol);
  const out: HTMLElement[] = [];
  if (!q.on) return [note(OFF_WORDS, "warn")];
  out.push(
    h(
      "div",
      { class: "qh" },
      h("span", { class: "big" }, sym),
      h("span", { class: "px" }, usd(r?.price)),
      typeof r?.change_pct === "number" ? h("span", { class: r.change_pct >= 0 ? "ok" : "bad" }, `${r.change_pct >= 0 ? "+" : ""}${r.change_pct.toFixed(1)}%`) : null,
      r ? h("span", { class: `met ${r.score?.group === "meets_all" ? "all" : "near"}`, style: "margin-left:auto" }, String(r.score?.shown ?? "")) : null,
    ),
  );
  if (!q.in_table) out.push(note("Not in the table now: no quote is held for it.", "info"));
  if (r?.below_floor && r?.floor_reason) out.push(note(String(r.floor_reason), "warn"));
  const pr = r?.profile;
  if (pr)
    out.push(
      h(
        "div",
        { class: "co", title: "the SEC's submissions for this company" },
        h("span", { class: "name" }, String(pr.name)),
        pr.country ? h("span", { class: `badge${pr.country === "US" ? "" : " foreign"}`, title: "the business address" }, String(pr.country)) : null,
        pr.exchange ? h("span", { class: "dim" }, ` ${pr.exchange}`) : null,
        pr.sector ? h("div", { class: "dim" }, String(pr.sector)) : null,
      ),
    );
  out.push(
    h(
      "div",
      { class: "row sc-quick-acts" },
      h("button", { type: "button", class: "mini", onclick: () => openWindow(`/w/chart?symbol=${encodeURIComponent(sym)}`) }, "Chart"),
      h("a", { class: "button mini", href: `/ticket?symbol=${encodeURIComponent(sym)}`, "data-nav": "1" }, "Ticket"),
      tileSend(sym),
    ),
  );
  const sym2: any[] = q.sympathy ?? [];
  if (sym2.length) out.push(h("div", { class: "dim", title: "other names in the table in the same SEC industry, up by the preset's line" }, `Same industry, also up: ${sym2.map((x) => `${x.symbol} ${signed(x.change_pct)}`).join(", ")}`));
  const heads: any[] = q.headlines ?? [];
  const ask = (label: string) => {
    const b = h("button", { type: "button", class: "mini" }, label);
    b.addEventListener("click", async () => {
      b.setAttribute("disabled", "");
      const a = await post("/api/scanner/news", { symbol: sym });
      const e = errorOf(a);
      if (e) clear(msg, note(e, "bad"));
      else clear(msg, note(String(a.data.words ?? ""), "good"));
      refresh();
    });
    return b;
  };
  const hlItems: HTMLElement[] = [];
  const state = q.news?.state;
  if (state === "not_checked") hlItems.push(h("div", { class: "hl" }, h("span", { class: "warn" }, "News not checked · "), ask("Check now")));
  if (state === "none_found") hlItems.push(h("div", { class: "hl" }, h("span", { class: "dim" }, `No headline since yesterday's close (asked${q.news.source ? ` ${String(q.news.source)}` : ""} ${clock(q.news.asked_at)}) · `), ask("Look again")));
  for (const x of heads)
    hlItems.push(
      h(
        "div",
        { class: `hl${x._liveFresh ? " news-fresh" : ""}` },
        h(
          "span",
          { class: "t" },
          x._liveFresh ? h("span", { class: "nt-new" }, "NEW") : null,
          x._liveFresh ? " " : null,
          h("span", { class: `flame ${x.fresh}` }),
          clock(x.at),
        ),
        x.release ? releaseMark() : null,
        num(String(x.headline), x.src),
        h("span", { class: "dim" }, ` ${x.source}${x.since_close ? "" : " · before yesterday's close"}`),
      ),
    );
  if (q.ran_before) hlItems.push(h("div", { class: "hl" }, h("span", { class: "t ev fr" }, "RAN BEFORE"), num(`Ran +${Math.round(q.ran_before.gain_pct)}% in one day (${q.ran_before.day})`, q.ran_before.src)));
  const fm = q.former_momo ?? r?.former_momo;
  if (fm) hlItems.push(h("div", { class: "hl" }, h("span", { class: "t ev momo-ev" }, "FORMER MOMO"), num(`Ran +${Math.round(fm.gain_pct)}% within 14 days (${fm.day})`, fm.src ?? "table scanner_hits")));
  // Always here, so a halt shows the moment it is read: the card itself is not drawn again while a button in it has focus.
  out.push(haltLine(sym), haltLinesFor(sym, () => (typeof r?.price === "number" ? r.price : null)));
  if (hlItems.length) out.push(h("div", { class: "sc-headlines" }, ...hlItems));
  const nl = q.news_lane ?? r?.news_lane;
  if (nl) {
    const laneWords = typeof nl.hours === "number" ? `${nl.label} (${nl.hours}h ago)` : nl.why ? `${nl.label} · ${nl.why}` : String(nl.label);
    out.push(fact("News lane", h("span", { class: `lane ${nl.lane}` }, laneWords)));
  }
  const lb = q.listing ?? r?.listing;
  if (lb) {
    const ex = lb.exchange;
    const exWords =
      ex?.state === "known"
        ? `${ex.label}${ex.indicative_halts === true ? " (indicative halt prices)" : ex.indicative_halts === false ? " (no indicative halt prices)" : ""}`
        : "unknown";
    out.push(fact("Exchange", exWords));
    const ctry = lb.country;
    const ctryWords =
      ctry?.state === "known"
        ? ctry.code && ctry.code !== ctry.name
          ? `${ctry.name} (${ctry.code})`
          : String(ctry.name)
        : ctry?.why
          ? `unknown (${ctry.why})`
          : "unknown";
    out.push(fact("Country", ctryWords));
    const ca = lb.corporate_actions;
    const caMarks: any[] = ca?.marks ?? [];
    const caWords = caMarks.length
      ? caMarks.map((m) => `${m.label}: ${m.detail}`).join(" · ")
      : ca?.state === "checked"
        ? "None found (SEC submissions)"
        : ca?.why
          ? `unknown (${ca.why})`
          : "unknown";
    out.push(fact("Corporate actions", caMarks.some((m) => m.tone === "warn") ? h("span", { class: "warn" }, caWords) : caWords));
  }
  if (q.ipo_card) {
    const ic = q.ipo_card;
    const isRecent = ic.state === "recent_ipo";
    const pxVal = typeof ic.offer_price === "number"
      ? `${usd(ic.offer_price)}${typeof ic.vs_offer_pct === "number" ? ` (${signed(ic.vs_offer_pct)} vs offer)` : ""}`
      : String(ic.offer_price ?? "unknown");
    const ipoUrl = linkOk(ic.filing_url) ? ic.filing_url : null;
    out.push(
      h(
        "div",
        { class: "ipo-card" },
        h(
          "div",
          { class: "ipo-head" },
          h("span", { class: "ipo-title" }, "Recent IPO"),
          isRecent
            ? h("span", { class: "lb ca-warn" }, `IPO ${ic.days_ago ?? "?"}d · ${String(ic.form ?? "")}`)
            : h("span", { class: "lb st-unk" }, "unknown"),
        ),
        fact("IPO date", String(ic.ipo_date ?? "unknown")),
        fact("Offer price", pxVal),
        typeof ic.offer_shares === "number" ? fact("Offer shares", volumeWords(ic.offer_shares)) : null,
        fact("Underwriter", String(ic.underwriter ?? "unknown")),
        ipoUrl
          ? h("div", { class: "dim" }, h("a", { href: ipoUrl, target: "_blank", rel: "noopener noreferrer", class: "sec-link" }, `SEC ${String(ic.form ?? "filing")} ↗`))
          : ic.why
            ? h("div", { class: "dim" }, String(ic.why))
            : null,
      ),
    );
  }
  if (q.overnight_band?.active_session) {
    const ob = q.overnight_band;
    const lo = typeof ob.lower === "number" ? usd(ob.lower) : "≤$0";
    out.push(
      h(
        "div",
        { class: "hl" },
        h("span", { class: "t ev overnight_band" }, "BAND (UNVERIFIED)"),
        h("span", {}, `${lo} .. ${usd(ob.upper)} (${String(ob.note ?? "unverified: check the exchange rule")})${ob.warning ? ` · ${String(ob.warning)}` : ""}`),
      ),
    );
  }
  if (r) {
    const f = floatCell(r.float);
    const src = r.src ?? {};
    out.push(
      h(
        "div",
        { class: "sc-facts-grid" },
        fact(
          "Float",
          h(
            "span",
            {},
            num(f.text, f.title),
            r.micro_float ? h("span", { class: `lb ${r.micro_float.tier === "sub_1m" ? "micro-nano" : "micro-fl"}`, style: "margin-left:6px" }, String(r.micro_float.label)) : null,
            r.float_disagree ? h("span", { class: "warn", style: "margin-left:6px" }, `(${String(r.float_disagree)})`) : null,
          ),
        ),
        fact(
          "Float rotation",
          r.rotation
            ? h("span", {}, `${r.rotation.at_least ? "at least " : ""}${times(r.rotation.times)}`, r.rotation.may_be_stale ? h("span", { class: "warn" }, " (float may be stale)") : null)
            : r.float_rotation?.state === "unknown" || r.float?.state === "unknown"
              ? `unknown${r.float_rotation?.why || r.float?.why ? ` (${String(r.float_rotation?.why ?? r.float?.why)})` : ""}`
              : "—",
        ),
        fact("Volume today", h("span", {}, num(volumeWords(r.volume), src.prints ? `prints: ${src.prints}` : null), oneExchange(r) && ` (${oneExchange(r)})`)),
        fact("Dollar volume today", usdCompact(r.dollar_volume)),
        fact("Live spread", typeof r.spread_usd === "number" && typeof r.spread_pct === "number" ? `${spreadWords(r.spread_usd, r.spread_pct)}${typeof r.bid === "number" && typeof r.ask === "number" ? ` · bid ${usd(r.bid)} / ask ${usd(r.ask)}` : ""}` : "—"),
        fact("Pre-market vol", typeof r.pm_volume === "number" ? `${volumeWords(r.pm_volume)}${typeof r.pm_vol_pct === "number" ? ` (${pmPctWords(r.pm_vol_pct)} of 20d avg)` : ""}` : "—"),
        fact(
          "Pre-market levels",
          r.pm_levels_valid
            ? `H ${usd(r.pm_high)} · L ${usd(r.pm_low)} (chart on ≥ ${r.pm_valid_min_pct ?? 10}%)`
            : typeof r.pm_high === "number" && typeof r.pm_low === "number"
              ? `H ${usd(r.pm_high)} · L ${usd(r.pm_low)} (chart off: ${pmOffWords(r)})`
              : "—",
        ),
        fact("Relative volume (rate)", [times(r.relvol) === "—" && relvolWhy(r) ? "" : relvolText(r), relvolWhy(r)].filter(Boolean).join(" · "), relvolWords(r)),
        fact("Relative volume (day total)", `${times(r.relvol_day)} (${r.relvol_days}-day average)`),
        fact("Relative volume (5 min)", dash(r.five_min_pct, (x) => `${Math.round(x)}%`)),
        fact("Volume (5 min)", num(volumeWords(r.five_min_volume), src.prints ? `prints: ${src.prints}, read each ten seconds` : null)),
        fact("ATR (14d)", usd(r.atr_14)),
        fact("ATR multiple", times(r.atr_multiple)),
        r.runaway_gap ? fact("Runaway gap", r.runaway_gap.flagged ? `YES (+${Number(r.runaway_gap.gap_pct ?? 0).toFixed(1)}%${typeof r.runaway_gap.gap_atr === "number" ? ` / ${r.runaway_gap.gap_atr.toFixed(2)} ATR` : ""} above prior high)` : r.runaway_gap.state === "unknown" ? `unknown${r.runaway_gap.why ? ` (${String(r.runaway_gap.why)})` : ""}` : "no") : null,
        r.body_expansion ? fact("Body expansion", bodyCell(r.body_expansion).title ? `${bodyCell(r.body_expansion).text} (${bodyCell(r.body_expansion).title})` : bodyCell(r.body_expansion).text) : null,
        r.setup?.macd ? fact("1m MACD", r.setup.macd.state === "unknown" ? `unknown (${String(r.setup.macd.why ?? "need more 1m bars")})` : `${String(r.setup.macd.label)} (${Number(r.setup.macd.macd).toFixed(3)} / ${Number(r.setup.macd.signal).toFixed(3)})`) : null,
        r.setup?.vwap ? fact("VWAP", typeof r.setup.vwap.vwap === "number" ? `${usd(r.setup.vwap.vwap)} · ${String(r.setup.vwap.label)} (${signed(r.setup.vwap.diff_pct)})` : "unknown") : null,
        r.setup?.retest ? fact("Retest", r.setup.retest.held ? `${String(r.setup.retest.label)} (${usd(r.setup.retest.level)} · tests ${r.setup.retest.level_tests ?? 1})` : r.setup.retest.state === "unknown" ? "unknown" : `none (tests ${r.setup.retest.level_tests ?? 0})`) : null,
        r.theme
          ? fact(
              "Theme",
              r.theme.state === "known"
                ? (r.theme.role === "leader"
                  ? `${String(r.theme.label)} · LEADER (#1 of ${r.theme.size})`
                  : r.theme.role === "laggard"
                    ? `${String(r.theme.label)} · #${r.theme.rank} of ${r.theme.size} (leader ${String(r.theme.leader_symbol)})`
                    : `${String(r.theme.label)} (solo)`)
                : "unknown",
            )
          : null,
        fact("Gap", num(signed(r.gap_pct), "the open against yesterday's close")),
        fact("Yesterday's close", usd(r.prev_close)),
        r.reverse_split?.recent_5d || splitCheck(r)
          ? fact(
              "Split",
              h("span", { class: splitCheck(r) ? "warn" : "" }, [splitCheck(r) ? "split, check" : "a reverse split was told in the last 5 days", r.reverse_split.detail].filter(Boolean).join(" · ")),
            )
          : null,
        fact("Day high", usd(r.high)),
        fact("Day low", usd(r.day_low)),
        fact("52-week high", usd(r.week52_high)),
        fact("52-week low", usd(r.week52_low)),
        r.collapsed
          ? fact(
              "Crash bounce",
              r.collapsed.flagged
                ? h("span", { class: "bad" }, `CRASH BOUNCE${r.collapsed.why ? ` (${String(r.collapsed.why)})` : ""}`)
                : r.collapsed.state === "unknown"
                  ? "history unknown"
                  : "Clear",
            )
          : null,
        fact("Halted", haltFact(sym)),
        ...(q.caution || r.caution ? [
          fact("China / HK caution", cautionFact("china_hk", (q.caution ?? r.caution)?.china_hk)),
          fact("Fades after hours", cautionFact("fades_after_hours", (q.caution ?? r.caution)?.fades_after_hours)),
          fact("Buy blocked", cautionFact("buy_blocked", (q.caution ?? r.caution)?.buy_blocked)),
          fact("Overnight trading", cautionFact("no_overnight", (q.caution ?? r.caution)?.no_overnight)),
        ] : []),
      ),
    );
  } else if (q.caution) {
    out.push(
      h(
        "div",
        { class: "f", style: "margin-top:6px" },
        fact("China / HK caution", cautionFact("china_hk", q.caution.china_hk)),
        fact("Fades after hours", cautionFact("fades_after_hours", q.caution.fades_after_hours)),
        fact("Buy blocked", cautionFact("buy_blocked", q.caution.buy_blocked)),
        fact("Overnight trading", cautionFact("no_overnight", q.caution.no_overnight)),
      ),
    );
  }
  if (!r) out.push(fact("Halted", haltFact(sym)));
  out.push(floatBox(sym, r, refresh, msg));
  return out;
}

function floatBox(sym: string, r: any, refresh: () => void, msg: HTMLElement): HTMLElement {
  const input = h("input", { type: "number", min: "0", step: "0.1", inputmode: "decimal", placeholder: "millions", "aria-label": `Your float for ${sym}, in millions of shares`, class: "th" }) as HTMLInputElement;
  const save = h("button", { type: "button", class: "mini" }, "Set float");
  const clearBtn = h("button", { type: "button", class: "mini" }, "Clear");
  const send = async (b: any) => {
    const a = await post("/api/scanner/float", b);
    const e = errorOf(a);
    clear(msg, e ? note(e, "bad") : note(b.clear ? `${sym}: your float is cleared.` : `${sym}: float set by you.`, "good"));
    refresh();
  };
  save.addEventListener("click", () => void send({ symbol: sym, shares: Math.round(Number(input.value) * 1e6) }));
  clearBtn.addEventListener("click", () => void send({ symbol: sym, clear: true }));
  return h("div", { class: "row" }, h("span", { class: "dim" }, "Your float"), input, h("span", { class: "unit dim" }, "M shares"), save, r?.float?.state === "manual" ? clearBtn : null);
}

export { SOUND_CHOICES, chimes, setSoundChoice, soundChoice, type Sound };
const SOUND_RANK: Record<Sound, number> = { chime: 1, ding: 2, alarm: 3 };
export const soundFor = (d: any, choice: (kind: string) => string = soundChoice): Sound | null => {
  if (d?.sound === false) return null;
  const kinds: unknown = d?.fresh?.kinds;
  if (!Array.isArray(kinds)) return d?.fresh?.burst ? "ding" : (d?.fresh?.count ?? 0) > 0 ? "chime" : null;
  let best: Sound | null = null;
  for (const k of kinds) {
    // The top bar rings for it, on every page.
    if (k === FIVE) continue;
    const c = choice(String(k));
    if (c in SOUND_RANK && (!best || SOUND_RANK[c as Sound] > SOUND_RANK[best])) best = c as Sound;
  }
  return best;
};
export function soundsBox(kinds: any[], soundOn: () => boolean = () => true): HTMLElement {
  return h(
    "details",
    { class: "sc-sounds" },
    h("summary", { class: "dim" }, "Sounds"),
    h(
      "div",
      { class: "row", style: "margin-top:6px" },
      ...kinds.map((k: any) => {
        const sel = h(
          "select",
          { "data-sound": k.key, "aria-label": `Sound for ${k.words}` },
          ...SOUND_CHOICES.map(([v, label]) => h("option", { value: v, ...(soundChoice(k.key) === v ? { selected: "" } : {}) }, label)),
        ) as HTMLSelectElement;
        sel.addEventListener("change", () => {
          setSoundChoice(k.key, sel.value);
          if (sel.value !== "silent" && soundOn()) chimes.play(sel.value as Sound);
        });
        return h("label", { class: "sc-chk" }, `${k.words} `, sel);
      }),
    ),
  );
}
export const ALERT_SORTS: [string, string][] = [
  ["time", "NEWEST"],
  ["velocity_15s", "15S VELOCITY"],
  ["velocity_60s", "60S VELOCITY"],
];
export const alertsUrl = (after: number | null, sort = "time"): string => {
  const q: string[] = [];
  if (after !== null) q.push(`after=${after}`);
  if (sort && sort !== "time") q.push(`sort=${encodeURIComponent(sort)}`);
  return q.length ? `/api/scanner/alerts?${q.join("&")}` : "/api/scanner/alerts";
};

const dash = (x: unknown, f: (n: number) => string): string => (typeof x === "number" && Number.isFinite(x) ? f(x) : "—");
export const signed = (x: unknown): string => dash(x, (n) => `${n >= 0 ? "+" : ""}${n.toFixed(1)}%`);
export const burstWords = (a: any): string => (a.count > 1 ? `(${a.count} in ${a.span_secs} sec)` : "");
export function velocityCell(v: any): { text: string; title: string; hot: boolean } {
  if (!v || typeof v !== "object") return { text: "—", title: "", hot: false };
  const c15 = typeof v.count_15s === "number" ? v.count_15s : 0;
  const c60 = typeof v.count_60s === "number" ? v.count_60s : 0;
  const s15 = typeof v.span_15s === "number" ? v.span_15s : 0;
  const s60 = typeof v.span_60s === "number" ? v.span_60s : 0;
  const title = `15s: ${c15 > 1 ? `${c15} in ${s15}s` : String(c15)} · 60s: ${c60 > 1 ? `${c60} in ${s60}s` : String(c60)}`;
  const text = typeof v.words === "string" && v.words ? v.words : c60 > 0 ? "1" : "—";
  return { text, title, hot: c15 >= 3 || c60 >= 5 };
}

export function alertsBody(d: any, flip: (key: string) => void, pick: (s: string) => void, onFilter?: (af: any) => void, onSort?: (sort: string) => void, oldest = false): HTMLElement[] {
  const curSort = typeof d.sort === "string" ? d.sort : "time";
  const sorts = onSort
    ? h(
        "div",
        { class: "row al-sorts", style: "margin:0 0 6px" },
        h("span", { class: "dim" }, "Sort"),
        ...ALERT_SORTS.map(([key, label]) => {
          const on = curSort === key;
          const b = h("button", { type: "button", class: `mini${on ? " on" : ""}`, "data-alert-sort": key, "aria-pressed": String(on) }, key === "time" && on && oldest ? "OLDEST" : label);
          b.addEventListener("click", () => onSort(key));
          return b;
        }),
      )
    : null;
  const chips = h(
    "div",
    { class: "row", style: "margin:0 0 6px" },
    ...(d.kinds ?? []).map((k: any) => {
      const c = h("button", { type: "button", class: `chip${k.on ? " on" : ""}`, "data-k": k.key, "aria-pressed": String(k.on) }, `${k.words}${soundChoice(k.key) === "silent" ? " (silent)" : ""}`);
      c.addEventListener("click", () => flip(k.key));
      return c;
    }),
  );
  const filterEls: HTMLElement[] = [];
  if (d.alert_filter) {
    const af = d.alert_filter;
    const sum = [
      `Strict alerts: ≥ +${af.up_min_pct}%`,
      `rel vol ≥ ${af.relvol_min}x`,
      `$${af.price_min}–$${af.price_max}`,
      `float ≤ ${(af.float_max / 1e6).toFixed(0)}M`,
      af.require_floors ? "floors on" : "floors off",
      af.require_news ? "news required" : "news optional",
      af.former_momo_loose ? "former momo ½" : "former momo strict",
    ];
    filterEls.push(h("div", { class: "dim sc-af-sum" }, sum.join(" · ")));
    const uIn = h("input", { class: "sc-in", type: "number", step: "any", value: String(af.up_min_pct), "aria-label": "Alert min % up" }) as HTMLInputElement;
    const rvIn = h("input", { class: "sc-in", type: "number", step: "any", value: String(af.relvol_min), "aria-label": "Alert min relative volume" }) as HTMLInputElement;
    const pMinIn = h("input", { class: "sc-in", type: "number", step: "any", value: String(af.price_min), "aria-label": "Alert min price" }) as HTMLInputElement;
    const pMaxIn = h("input", { class: "sc-in", type: "number", step: "any", value: String(af.price_max), "aria-label": "Alert max price" }) as HTMLInputElement;
    const flIn = h("input", { class: "sc-in", type: "number", step: "any", value: String(af.float_max / 1e6), "aria-label": "Alert max float (M)" }) as HTMLInputElement;
    const reqNews = h("input", { type: "checkbox", ...(af.require_news ? { checked: "" } : {}) }) as HTMLInputElement;
    const reqFloors = h("input", { type: "checkbox", ...(af.require_floors ? { checked: "" } : {}) }) as HTMLInputElement;
    const momoLoose = h("input", { type: "checkbox", ...(af.former_momo_loose ? { checked: "" } : {}) }) as HTMLInputElement;
    const saveAf = h("button", { type: "button", class: "mini" }, "Save alert filter");
    saveAf.addEventListener("click", () => {
      onFilter?.({
        up_min_pct: Number(uIn.value),
        relvol_min: Number(rvIn.value),
        price_min: Number(pMinIn.value),
        price_max: Number(pMaxIn.value),
        float_max: Math.round(Number(flIn.value) * 1e6),
        require_news: reqNews.checked,
        require_floors: reqFloors.checked,
        former_momo_loose: momoLoose.checked,
        silent_kinds: af.silent_kinds ?? [],
      });
    });
    filterEls.push(
      h(
        "details",
        { class: "sc-strict" },
        h("summary", { class: "dim" }, "Edit strict alert filter"),
        h(
          "div",
          { class: "row", style: "margin-top:6px" },
          h("label", { class: "sc-chk" }, "Up % ≥ ", uIn),
          h("label", { class: "sc-chk" }, "Rel vol ≥ ", rvIn),
          h("label", { class: "sc-chk" }, "Price $", pMinIn, "–$", pMaxIn),
          h("label", { class: "sc-chk" }, "Float ≤ ", flIn, "M"),
        ),
        h(
          "div",
          { class: "row" },
          h("label", { class: "sc-chk" }, reqFloors, " Require floors"),
          h("label", { class: "sc-chk" }, reqNews, " Require news"),
          h("label", { class: "sc-chk" }, momoLoose, " Loosen for former momo"),
        ),
        h("div", { class: "row" }, saveAf),
      ),
    );
  }
  const rows: any[] = d.alerts ?? [];
  const cols = ["TIME", "SYMBOL", "PRICE", "VOL", "FLOAT", "REL VOL", "5-MIN %", "GAP", "CHG", "STRATEGY", "VELOCITY", "ALERT"];
  const body = rows.length
    ? h(
        "table",
        { class: "dense al" },
        h("thead", {}, h("tr", {}, ...cols.map((t, i) => h("th", { class: (i > 1 && i < 9) || i === 10 ? "num" : "" }, t)))),
        h(
          "tbody",
          {},
          ...rows.map((a) => {
            const m = a.metrics ?? {};
            const f = floatCell(m.float);
            const vel = velocityCell(a.velocity);
            const link = linkOk(a.link) ? a.link : linkOk(m.link) ? m.link : null;
            const showRule =
              (a.kind === "first_pullback" ||
                a.kind === "vwap_reclaim" ||
                a.kind === "exit_high_vol_red" ||
                a.kind === "exit_topping_tail" ||
                a.kind === "exit_vwap_loss" ||
                a.kind === "offering" ||
                a.kind === "overnight_band" ||
                (a.kind === "news" && a._liveFresh)) &&
              a.detail;
            return h(
              "tr",
              { title: String(a.detail ?? ""), class: `heat${a.heat ?? 0}${a._liveFresh ? " news-fresh" : ""}` },
              h("td", { class: "dim" }, clock(a.at, true)),
              h("td", { class: "sym" }, h("button", { type: "button", class: "link sym", onclick: () => pick(a.symbol) }, a.symbol), addButton(String(a.symbol), "row"), askjButton(String(a.symbol), "row")),
              h("td", { class: "num" }, num(usd(a.price), a.src)),
              h("td", { class: `num${m.low_volume ? " thin" : ""}`, title: m.low_volume ? THIN_WORDS : a.src }, volumeWords(m.volume)),
              h("td", { class: "num", title: f.title || a.src }, m.float ? f.text : "—"),
              h("td", { class: "num", title: a.src }, times(m.relvol)),
              h("td", { class: "num", title: a.src }, dash(m.five_min_pct, (n) => `${Math.round(n)}%`)),
              h("td", { class: "num", title: a.src }, signed(m.gap_pct)),
              h("td", { class: "num", title: a.src }, signed(m.change_pct)),
              h("td", { class: "dim", title: a.src }, String(m.strategy ?? "—")),
              h("td", { class: `num vel${vel.hot ? " cy" : ""}`, title: vel.title || a.src }, vel.text),
              h(
                "td",
                { class: `ev ${a.kind}` },
                a._liveFresh ? h("span", { class: "nt-new" }, "NEW") : null,
                a._liveFresh ? " " : null,
                String(a.words ?? a.kind),
                a.count > 1 ? h("span", { class: "dim burst" }, ` ${burstWords(a)}`) : null,
                showRule ? h("div", { class: "dim rule" }, String(a.detail)) : null,
                link ? h("div", { class: "rule" }, h("a", { href: link, target: "_blank", rel: "noopener noreferrer", class: "sec-link" }, `SEC ${String(m.form ?? "filing")} ↗`)) : null,
                a.note ? h("div", { class: "dim note" }, String(a.note)) : null,
              ),
            );
          }),
        ),
      )
    : h("p", { class: "dim" }, "No alerts yet today.");
  const sounds = (d.kinds ?? []).length ? [soundsBox(d.kinds, () => d.sound !== false)] : [];
  return [...(sorts ? [sorts] : []), chips, ...sounds, ...filterEls, h("div", { class: "scroll" }, body)];
}

export const TH_FIELDS: [string, string][] = [
  ["up_min_pct", "1 UP"],
  ["relvol_min", "2 REL VOL"],
  ["price_min", "3 PRICE from"],
  ["price_max", "3 PRICE to"],
  ["float_max", "4 FLOAT"],
];
export const PILLAR_ROWS = ["1 UP", "2 REL VOL", "3 PRICE", "4 FLOAT", "5 BREAKING NEWS"];

export const ROW_CHOICES = [5, 10, 20, 50, 0];
export function rowsChoice(): number {
  const n = Number(localStorage.getItem("sc.rows") ?? "10");
  return ROW_CHOICES.includes(n) ? n : 10;
}

export async function scannerPage(root: HTMLElement) {
  let picked = (new URLSearchParams(location.search).get("symbol") ?? "").toUpperCase();
  let sort = "auto";
  let presetNow = "";
  let prefs: ColPrefs = colPrefs("");
  let dragging = false;
  let rowsN = rowsChoice();
  let compact = localStorage.getItem("sc.compact") === "1";
  let showCollapsed = localStorage.getItem("sc.show_collapsed") === "1";
  let showOutsidePrice = localStorage.getItem("sc.show_outside_price") === "1";
  let showStale = localStorage.getItem("sc.show_stale") !== "0";
  let filtersOpen = localStorage.getItem("sc.filters") === "1";
  let newsLane = "all";
  let minAtr: number | null = null;
  let grouped = false;
  let byTheme = false;
  const head = h("div", { class: "head-row row" });
  const thBox = h("div", {});
  const laneBarHost = h("div", {});
  const tableHost = h("div", { class: `scroll sc-table-scroll${compact ? " compact" : ""}` });
  const top3Host = h("div", {});
  const subHost = h("div", { class: "sc-subs" });
  const countryBox = h("div", {});
  const dailyHost = h("div", {});
  const listBar = h("div", { class: "row list-bar" });
  const reversalHost = h("div", { class: "scroll sc-rev-scroll" });
  const reversalCount = h("span", { class: "right dim" });
  const emptyBox = h("div", { class: "empty", hidden: true });
  const lastHost = h("div", {});
  const stamp = h("span", { class: "dim" });
  const light = healthLight();
  const msg = h("div", { "aria-live": "polite" });
  const quoteTitle = h("span", { class: "sc-picked-title" }, picked ? `${picked} · Quote & Chart` : "Quote & Chart");
  const quoteHost = h("div", {});
  const chartHost = h("div", { class: "sc-chart" });
  const alertHost = h("div", { class: "sc-alert-scroll" });
  const soundBtn = h("button", { type: "button", class: "mini", "aria-pressed": "true" }, "Sound on") as HTMLButtonElement;
  let seen: number | null = null;
  let soundOn = true;
  let alertSort = "time";
  let alertOldest = false;
  soundBtn.addEventListener("click", async () => {
    await post("/api/scanner/settings", { sound_off: soundOn });
    void loadAlerts();
  });
  let view: ChartView | null = null;
  let viewSize = "";
  let chartSize = "1m";
  let chartFor = "";
  let last: any = null;
  let lastAlertsResp: any = null;
  let lastQuoteResp: any = null;
  const liveBySymbol = new Map<string, LiveNewsItem>();
  const liveAlerts: any[] = [];
  let freshLaneFlash = false;

  const applyLiveToScannerData = (d: any) => {
    const allRows = [...(d?.rows ?? []), ...(d?.reversal_lane?.rows ?? [])];
    setScannerSymbols(allRows.map((r: any) => r?.symbol));
    if (!d || liveBySymbol.size === 0) return;
    for (const r of d.rows ?? []) {
      const item = liveBySymbol.get(String(r?.symbol ?? "").toUpperCase());
      if (!item) continue;
      const prevAt = Date.parse(String(r.news?.at ?? ""));
      const nextAt = Date.parse(item.published_at);
      if (r.news?.state === "found" && Number.isFinite(prevAt) && Number.isFinite(nextAt) && prevAt > nextAt) {
        continue;
      }
      const prevLane = r.news_lane?.lane;
      if (!r._countedFresh && prevLane && prevLane !== "fresh" && d.news_lane_counts && typeof d.news_lane_counts === "object") {
        if (typeof d.news_lane_counts[prevLane] === "number") {
          d.news_lane_counts[prevLane] = Math.max(0, d.news_lane_counts[prevLane] - 1);
        }
        d.news_lane_counts.fresh = (d.news_lane_counts.fresh ?? 0) + 1;
        r._countedFresh = true;
      }
      r.news = { state: "found", at: item.published_at, source: item.source };
      r.news_fresh = "hot";
      r.news_lane = { lane: "fresh", label: "Fresh <24h", headline: item.headline, source: item.source, hours: 0 };
      r._liveFresh = true;
    }
    const lane = String(typeof d.news_lane === "string" ? d.news_lane : newsLane);
    if (lane !== "all" && Array.isArray(d.rows)) {
      d.rows = d.rows.filter((r: any) => r?.news_lane?.lane === lane);
    }
    if (Array.isArray(d.rows)) sortScannerRows(d.rows, String(d.sort ?? sort));
    for (const r of d.reversal_lane?.rows ?? []) {
      const item = liveBySymbol.get(String(r?.symbol ?? "").toUpperCase());
      if (!item) continue;
      const prevAt = Date.parse(String(r.news?.at ?? ""));
      const nextAt = Date.parse(item.published_at);
      if (r.news?.state === "found" && Number.isFinite(prevAt) && Number.isFinite(nextAt) && prevAt > nextAt) {
        continue;
      }
      r.news = { state: "found", at: item.published_at, source: item.source };
      r.news_fresh = "hot";
      r._liveFresh = true;
    }
  };

  const applyLiveToQuoteData = (qd: any): any => {
    if (!qd || !qd.on) return qd;
    const sym = String(qd.symbol ?? "").toUpperCase();
    const item = liveBySymbol.get(sym);
    if (!item) return qd;
    const heads = [...(qd.headlines ?? [])];
    const existingIdx = heads.findIndex((x: any) =>
      sameHeadlineMinute({ headline: x?.headline, published_at: x?.at, symbols: [sym] }, item),
    );
    if (existingIdx >= 0) {
      heads[existingIdx] = { ...heads[existingIdx], _liveFresh: true };
    } else {
      heads.unshift({
        at: item.published_at,
        headline: item.headline,
        source: item.source,
        fresh: "hot",
        since_close: true,
        src: item.src ?? `table news_items, row id=${item.id}`,
        _liveFresh: true,
      });
    }
    return {
      ...qd,
      headlines: heads,
      news: { ...(qd.news ?? {}), state: "found", at: item.published_at },
      news_lane: { lane: "fresh", label: "Fresh <24h", headline: item.headline, source: item.source, hours: 0 },
    };
  };

  let flashTimer: ReturnType<typeof setTimeout> | undefined;
  const setQuoteTitle = (sym: string, r?: any) => {
    if (!sym) {
      quoteTitle.textContent = "Quote & Chart";
      return;
    }
    const chg = typeof r?.change_pct === "number" ? ` ${r.change_pct >= 0 ? "+" : ""}${r.change_pct.toFixed(1)}%` : "";
    const px = typeof r?.price === "number" ? ` ${usd(r.price)}` : "";
    const met = r?.score?.shown ? ` · ${r.score.shown}` : "";
    quoteTitle.textContent = `${sym}${px}${chg}${met} · Quote & Chart`;
  };
  const renderQuoteData = (rawQd: any) => {
    const qd = applyLiveToQuoteData(rawQd);
    setQuoteTitle(String(qd?.symbol ?? picked), qd?.row);
    const typed = quoteHost.querySelector<HTMLInputElement>('input[aria-label^="Your float for"]');
    const keep = typed && typed.value !== "" && typed.getAttribute("aria-label")?.includes(` ${picked},`) ? typed.value : "";
    clear(quoteHost, ...quoteBody(qd, () => void refreshQuote(), msg));
    if (keep) {
      const box = quoteHost.querySelector<HTMLInputElement>('input[aria-label^="Your float for"]');
      if (box) box.value = keep;
    }
  };

  const refreshQuote = async () => {
    if (!picked) return clear(quoteHost, h("p", { class: "dim" }, "Click a row."));
    const q = await get(`/api/scanner/quote?symbol=${encodeURIComponent(picked)}`);
    const e = errorOf(q);
    if (e) return clear(quoteHost, note(e, "bad"));
    lastQuoteResp = q.data;
    renderQuoteData(q.data);
    if (!q.data.on) return clear(chartHost);
    await drawChart();
  };
  const tabs = () =>
    h(
      "div",
      { class: "row", style: "margin:0 0 4px" },
      ...CHART_SIZES.map((z) => {
        const b = h("button", { type: "button", class: `mini${z === chartSize ? " on" : ""}`, "aria-pressed": String(z === chartSize), "data-size": z }, z);
        b.addEventListener("click", () => {
          chartSize = z;
          void drawChart();
        });
        return b;
      }),
      hint(TAPE_WORDS, "the chart sizes"),
    );
  const drawChart = async () => {
    if (!picked) return;
    if (chartSize === "10s") {
      view?.dispose();
      view = null;
      viewSize = "";
      chartFor = "";
      const t = await get(`/api/scanner/tape?symbol=${encodeURIComponent(picked)}`);
      const e = errorOf(t);
      return clear(chartHost, tabs(), e ? note(e, "bad") : tapeSvg(t.data));
    }
    if (!view || viewSize !== chartSize) {
      view?.dispose();
      const [schwab, webull, moomoo, alpaca] = await Promise.all([
        schwabStatus(),
        typeof webullStatus === "function" ? webullStatus() : Promise.resolve(undefined),
        typeof moomooStatus === "function" ? moomooStatus() : Promise.resolve(undefined),
        typeof alpacaStatus === "function" ? alpacaStatus() : Promise.resolve(undefined),
      ]);
      view = chartView({ schwab, webull, moomoo, alpaca, state: chartState(chartSize) });
      viewSize = chartSize;
      chartFor = "";
      clear(chartHost, tabs(), view.menus, view.el);
    }
    if (chartFor !== picked) {
      chartFor = picked;
      void view.show(picked);
    }
  };
  const pick = (s: string) => {
    picked = s;
    history.replaceState(history.state, "", `${location.pathname}?${new URLSearchParams({ ...Object.fromEntries(new URLSearchParams(location.search)), symbol: s })}`);
    setQuoteTitle(s);
    if (String(lastQuoteResp?.symbol ?? "").toUpperCase() !== s.toUpperCase()) {
      clear(quoteHost, h("p", { class: "dim" }, `Loading ${s}…`));
    }
    quotePanel.classList.add("sc-flash");
    if (flashTimer) clearTimeout(flashTimer);
    flashTimer = setTimeout(() => quotePanel.classList.remove("sc-flash"), 450);
    if (last) {
      clear(lastHost, lastSessionBox(last.last_session, pick, picked));
      clear(tableHost, tableEl(last));
      clear(reversalHost, ...reversalLaneBody(last, picked, pick));
    }
    if (typeof window !== "undefined" && window.innerWidth <= 1120) {
      quotePanel.scrollIntoView?.({ behavior: "smooth", block: "start" });
    }
    void refreshQuote();
    void checklist.show(s);
  };

  const isRowOutsidePrice = (r: any, th: any): boolean => {
    if (r?.outside_price === true) return true;
    if (r?.outside_price === false) return false;
    if (marks(r).price === "fail") return true;
    const px = r?.price;
    if (typeof px !== "number" || !Number.isFinite(px)) return false;
    if (typeof th?.price_min === "number" && px < th.price_min) return true;
    if (typeof th?.price_max === "number" && px > th.price_max) return true;
    return false;
  };

  const visibleScannerData = (d: any) => {
    let cur: any[] = d?.rows ?? [];
    let clientCollapsed = 0;
    if (!showCollapsed) {
      const afterCol = cur.filter((r) => r?.collapsed?.flagged !== true);
      clientCollapsed = cur.length - afterCol.length;
      cur = afterCol;
    }
    let clientOutside = 0;
    if (!showOutsidePrice) {
      const th = d?.thresholds;
      const afterPrice = cur.filter((r) => !isRowOutsidePrice(r, th));
      clientOutside = cur.length - afterPrice.length;
      cur = afterPrice;
    }
    let clientStale = 0;
    if (!showStale) {
      const afterStale = cur.filter((r) => !isDeadRow(r));
      clientStale = cur.length - afterStale.length;
      cur = afterStale;
    }
    const hideC: string[] = Array.isArray(d?.hide_countries) ? d.hide_countries : [];
    const afterCountry = cur.filter((r) => !hideC.includes(r?.listing?.country?.code));
    const clientCountry = cur.length - afterCountry.length;
    cur = afterCountry;
    const serverCollapsed = typeof d?.collapsed_hidden === "number" ? d.collapsed_hidden : 0;
    const serverOutside = typeof d?.outside_price_hidden === "number" ? d.outside_price_hidden : 0;
    const serverStale = typeof d?.stale_hidden === "number" ? d.stale_hidden : 0;
    return {
      viewData: cur.length !== (d?.rows ?? []).length ? { ...d, rows: cur } : d,
      collapsedHidden: showCollapsed ? 0 : serverCollapsed + clientCollapsed,
      outsidePriceHidden: showOutsidePrice ? 0 : serverOutside + clientOutside,
      staleHidden: showStale ? 0 : serverStale + clientStale,
      countryHidden: (typeof d?.country_hidden === "number" ? d.country_hidden : 0) + clientCountry,
    };
  };

  const tableEl = (d: any) => {
    const cols = visibleCols(prefs);
    const { viewData } = visibleScannerData(d);
    clear(top3Host, top3Box(viewData.rows ?? [], pick));
    return h(
      "table",
      { class: "sc-list" },
      h(
        "thead",
        {},
        headerRow(
          String(d.sort ?? "rank"),
          (k) => {
            sort = k;
            void load();
          },
          cols,
          (from, to) => {
            prefs = moveCol(prefs, from, to);
            saveColPrefs(presetNow, prefs);
            if (last) {
              clear(tableHost, tableEl(last));
              drawListBar(last);
            }
          },
          (on) => (dragging = on),
        ),
      ),
      h("tbody", {}, ...tableBody(viewData, picked, pick, grouped, byTheme, cols, rowsN || null)),
    );
  };
  const drawListBar = (d: any) => {
    const { viewData, collapsedHidden, outsidePriceHidden, staleHidden, countryHidden } = visibleScannerData(d);
    const total = (viewData.rows ?? []).length;
    const pickRows = h("select", { "aria-label": "Rows shown" }, ...ROW_CHOICES.map((n) => h("option", { value: String(n), selected: n === rowsN }, n ? `Top ${n}` : "All"))) as HTMLSelectElement;
    pickRows.addEventListener("change", () => {
      rowsN = Number(pickRows.value);
      localStorage.setItem("sc.rows", String(rowsN));
      if (last) {
        clear(tableHost, tableEl(last));
        drawListBar(last);
      }
    });
    const dense = h("button", { type: "button", class: `mini${compact ? " on" : ""}`, "aria-pressed": String(compact) }, "Compact");
    dense.addEventListener("click", () => {
      compact = !compact;
      localStorage.setItem("sc.compact", compact ? "1" : "0");
      tableHost.classList.toggle("compact", compact);
      dense.classList.toggle("on", compact);
      dense.setAttribute("aria-pressed", String(compact));
    });
    const showCollapsedBtn = h(
      "button",
      {
        type: "button",
        class: `mini${showCollapsed ? " on" : ""}`,
        "aria-pressed": String(showCollapsed),
        title: !showCollapsed ? `${collapsedHidden} crash bounce hidden` : "Showing crash-bounce rows",
      },
      "Show crash bounce",
    );
    showCollapsedBtn.addEventListener("click", async () => {
      showCollapsed = !showCollapsed;
      localStorage.setItem("sc.show_collapsed", showCollapsed ? "1" : "0");
      showCollapsedBtn.classList.toggle("on", showCollapsed);
      showCollapsedBtn.setAttribute("aria-pressed", String(showCollapsed));
      if (last) {
        const nextRows = visibleScannerData(last).viewData.rows ?? [];
        if (!nextRows.length) clear(tableHost, h("p", { class: "dim" }, String(last.words ?? "No rows yet.")));
        else clear(tableHost, tableEl(last));
        drawListBar(last);
      }
      await post("/api/scanner/settings", { show_collapsed: showCollapsed });
      void load();
    });
    const showOutsideBtn = h(
      "button",
      {
        type: "button",
        class: `mini${showOutsidePrice ? " on" : ""}`,
        "aria-pressed": String(showOutsidePrice),
        title: !showOutsidePrice ? `${outsidePriceHidden} outside price hidden` : "Showing rows outside the preset's price range",
      },
      "Show outside price",
    );
    showOutsideBtn.addEventListener("click", async () => {
      showOutsidePrice = !showOutsidePrice;
      localStorage.setItem("sc.show_outside_price", showOutsidePrice ? "1" : "0");
      showOutsideBtn.classList.toggle("on", showOutsidePrice);
      showOutsideBtn.setAttribute("aria-pressed", String(showOutsidePrice));
      if (last) {
        const nextRows = visibleScannerData(last).viewData.rows ?? [];
        if (!nextRows.length) clear(tableHost, h("p", { class: "dim" }, String(last.words ?? "No rows yet.")));
        else clear(tableHost, tableEl(last));
        drawListBar(last);
      }
      await post("/api/scanner/settings", { show_outside_price: showOutsidePrice });
      void load();
    });
    const showStaleBtn = h(
      "button",
      {
        type: "button",
        class: `mini${showStale ? " on" : ""}`,
        "aria-pressed": String(showStale),
        title: showStale ? "Showing stale, thin and wide-spread rows dimmed at the bottom" : `${staleHidden} stale hidden`,
      },
      "Show stale",
    );
    showStaleBtn.addEventListener("click", async () => {
      showStale = !showStale;
      localStorage.setItem("sc.show_stale", showStale ? "1" : "0");
      showStaleBtn.classList.toggle("on", showStale);
      showStaleBtn.setAttribute("aria-pressed", String(showStale));
      if (last) {
        const nextRows = visibleScannerData(last).viewData.rows ?? [];
        if (!nextRows.length) clear(tableHost, h("p", { class: "dim" }, String(last.words ?? "No rows yet.")));
        else clear(tableHost, tableEl(last));
        drawListBar(last);
      }
      await post("/api/scanner/settings", { show_stale: showStale });
      void load();
    });
    const menu = columnsMenu(
      prefs,
      (next) => {
        saveColPrefs(presetNow, next);
        prefs = next ?? colPrefs(presetNow);
        if (last) clear(tableHost, tableEl(last));
      },
      () => prefs,
    );
    const showing = rowsN && total > rowsN ? `${rowsN} of ${total}` : `${total}`;
    const collapsedNote = !showCollapsed && collapsedHidden > 0
      ? h("span", { class: "dim collapsed-count" }, `${collapsedHidden} crash bounce hidden`)
      : null;
    const outsideNote = !showOutsidePrice && outsidePriceHidden > 0
      ? h("span", { class: "dim outside-price-count" }, `${outsidePriceHidden} outside price hidden`)
      : null;
    const staleNote = !showStale && staleHidden > 0
      ? h("span", { class: "dim stale-count" }, `${staleHidden} stale hidden`)
      : null;
    const countryNote = countryHidden > 0 ? h("span", { class: "dim country-count" }, `${countryHidden} hidden by country`) : null;
    clear(listBar, pickRows, h("span", { class: "dim" }, showing), dense, showCollapsedBtn, showOutsideBtn, showStaleBtn, collapsedNote, outsideNote, staleNote, countryNote, menu);
  };

  const drawHead = (d: any) => {
    const mk = (label: string, on: boolean, fn: () => void) => {
      const b = h("button", { type: "button", class: `mini${on ? " on" : ""}`, "aria-pressed": String(on) }, label);
      b.addEventListener("click", fn);
      return b;
    };
    clear(
      head,
      ...PRESETS.map((p) =>
        mk(p, d.preset === p, async () => {
          clearTimeout(thTimer);
          thDirty = false;
          newsDirty = false;
          thEdit++;
          thForce = true;
          const a = await post("/api/scanner/settings", { preset: p });
          const e = errorOf(a);
          if (e) clear(msg, note(e, "bad"));
          void load();
        }),
      ),
      mk("Groups", grouped, () => {
        grouped = !grouped;
        if (grouped) byTheme = false;
        void load();
      }),
      mk("By theme", byTheme, () => {
        byTheme = !byTheme;
        if (byTheme) {
          grouped = false;
          sort = "theme";
        }
        void load();
      }),
      d.hours ? h("span", { class: `hours ${d.hours.inside ? "in" : "out"}` }, String(d.hours.words)) : null,
    );
    drawThresholds(d);
  };

  // The threshold form is rebuilt only when the numbers changed and nobody is typing in it.
  let thKey = "";
  let thDirty = false;
  let newsDirty = false;
  let thEdit = 0;
  let thForce = false;
  let thTimer: ReturnType<typeof setTimeout> | undefined;
  const isDefaultFivePillars = (t: any) =>
    t?.up_min_pct === FIVE_PILLARS_DEFAULTS.up_min_pct &&
    t?.relvol_min === FIVE_PILLARS_DEFAULTS.relvol_min &&
    t?.price_min === FIVE_PILLARS_DEFAULTS.price_min &&
    t?.price_max === FIVE_PILLARS_DEFAULTS.price_max &&
    t?.float_max === FIVE_PILLARS_DEFAULTS.float_max;
  const drawThresholds = (d: any, force = false) => {
    const editable = d.preset === "5 PILLARS";
    const t = d.thresholds ?? {};
    const key = JSON.stringify([d.preset, t, d.relvol_days, d.news_hours]);
    if (thForce) {
      force = true;
      thForce = false;
    }
    if (!force && (thDirty || newsDirty || thBox.contains(document.activeElement) || key === thKey)) return;
    thKey = key;
    const boxes: Record<string, HTMLInputElement> = {};
    const status = h("span", { class: "dim", role: "status" });
    const send = async (my_own: any) => {
      const a = await post("/api/scanner/settings", { preset: "5 PILLARS", my_own });
      return errorOf(a);
    };
    const save = async () => {
      clearTimeout(thTimer);
      const mine = thEdit;
      const val: Record<string, number> = {};
      for (const [k, name] of TH_FIELDS) {
        const raw = boxes[k].value.trim();
        const n = raw === "" ? NaN : Number(raw);
        if (!Number.isFinite(n) || n < 0) {
          clear(status, note(`${name}: enter a number`, "bad"));
          return;
        }
        val[k] = n;
      }
      const e = await send({ up_min_pct: val.up_min_pct, relvol_min: val.relvol_min, price_min: val.price_min, price_max: val.price_max, float_max: Math.round(val.float_max * 1e6), hours: null });
      if (mine !== thEdit) return;
      if (e) {
        clear(status, note(e, "bad"));
        clear(msg, note(e, "bad"));
        return;
      }
      clear(status, "Saved");
      clear(msg, note("5 PILLARS saved.", "good"));
      thDirty = false;
      void load();
    };
    for (const [k, name] of TH_FIELDS) {
      const v = k === "float_max" ? t[k] / 1e6 : t[k];
      const input = h("input", { class: `th${editable ? "" : " ro"}`, type: "number", step: "any", value: String(v ?? ""), "aria-label": name, disabled: !editable }) as HTMLInputElement;
      if (editable) {
        input.addEventListener("input", () => {
          thDirty = true;
          thEdit++;
          clear(status, "");
          clearTimeout(thTimer);
          thTimer = setTimeout(() => void save(), 600);
        });
        input.addEventListener("keydown", (ev) => {
          if ((ev as KeyboardEvent).key === "Enter") void save();
        });
      }
      boxes[k] = input;
    }
    const days = h("select", { "aria-label": "Relative volume days" }, ...[30, 50].map((n) => h("option", { value: String(n), selected: n === d.relvol_days }, `${n}-day average`))) as HTMLSelectElement;
    days.addEventListener("change", async () => {
      await post("/api/scanner/settings", { relvol_days: Number(days.value) });
      void load();
    });
    const newsBox = h("input", { class: "th", type: "number", step: "1", min: "1", max: "168", value: String(d.news_hours ?? 24), "aria-label": "5 BREAKING NEWS within hours" }) as HTMLInputElement;
    let newsTimer: ReturnType<typeof setTimeout> | undefined;
    const saveNews = async () => {
      clearTimeout(newsTimer);
      const n = Number(newsBox.value);
      if (!Number.isInteger(n) || n < 1 || n > 168) return void clear(status, note("5 BREAKING NEWS: 1 to 168 hours", "bad"));
      const e = errorOf(await post("/api/scanner/settings", { news_hours: n }));
      clear(status, e ? note(e, "bad") : "Saved");
      newsDirty = false;
      if (!e) void load();
    };
    newsBox.addEventListener("input", () => {
      newsDirty = true;
      clearTimeout(newsTimer);
      newsTimer = setTimeout(() => void saveNews(), 600);
    });
    newsBox.addEventListener("keydown", (ev) => {
      if ((ev as KeyboardEvent).key === "Enter") void saveNews();
    });
    const unit = (w: string) => h("span", { class: "unit" }, w);
    const line = (name: string, ...cells: (Node | string)[]) => h("tr", { "data-pillar": name }, h("td", { class: "dim" }, name), h("td", {}, ...cells));
    const rows = [
      line(PILLAR_ROWS[0], boxes.up_min_pct, unit("% or more")),
      line(PILLAR_ROWS[1], boxes.relvol_min, unit("x the"), days),
      line(PILLAR_ROWS[2], unit("$"), boxes.price_min, unit("to $"), boxes.price_max),
      line(PILLAR_ROWS[3], unit("under"), boxes.float_max, unit("million shares")),
      line(PILLAR_ROWS[4], unit("news within"), newsBox, unit("hours")),
    ];
    const saveBtn = h("button", { type: "button", class: "mini" }, "Save 5 PILLARS");
    saveBtn.addEventListener("click", () => void save());
    const resetBtn = h("button", { type: "button", class: "mini", disabled: isDefaultFivePillars(t) }, "Reset defaults");
    resetBtn.addEventListener("click", async () => {
      clearTimeout(thTimer);
      thDirty = false;
      thEdit++;
      thForce = true;
      const e = await send({ ...FIVE_PILLARS_DEFAULTS });
      clear(status, e ? note(e, "bad") : "Reset");
      clear(msg, e ? note(e, "bad") : note("5 PILLARS reset to defaults.", "good"));
      void load();
    });
    const copy = h("button", { type: "button", class: "mini" }, "Copy to 5 PILLARS");
    copy.addEventListener("click", async () => {
      const e = await send({ up_min_pct: t.up_min_pct, relvol_min: t.relvol_min, price_min: t.price_min, price_max: t.price_max, float_max: t.float_max, hours: null });
      clear(msg, e ? note(e, "bad") : note("Copied to 5 PILLARS.", "good"));
      void load();
    });
    clear(thBox, h("table", { class: "dense pillar-form" }, h("tbody", {}, ...rows)), h("div", { class: "row" }, ...(editable ? [saveBtn, resetBtn] : [copy]), status), countryBox, dailyHost);
  };

  const renderLaneBar = (d: any) => {
    clear(
      laneBarHost,
      h(
        "div",
        { class: "sc-lanes-row" },
        newsLaneBar(
          String(d.news_lane ?? newsLane),
          d.news_lane_counts,
          (lane) => {
            newsLane = lane;
            void load();
          },
          freshLaneFlash,
        ),
        atrFilterBar(typeof d.min_atr_mult === "number" ? d.min_atr_mult : minAtr, (v) => {
          minAtr = v;
          void load();
        }),
      ),
    );
  };

  const floorsLine = h("div", { class: "dim", style: "margin-bottom:4px" });
  let loadInFlight = false;
  let loadSeq = 0;
  const load = async (fromTimer = false) => {
    if (fromTimer && loadInFlight) return;
    loadInFlight = true;
    const seq = ++loadSeq;
    try {
      const q: string[] = [`sort=${encodeURIComponent(sort)}`];
      if (newsLane !== "all") q.push(`news_lane=${encodeURIComponent(newsLane)}`);
      if (minAtr !== null) q.push(`min_atr_mult=${minAtr}`);
      const url = `/api/scanner?${q.join("&")}`;
      const r = await get(url);
      if (seq !== loadSeq) return;
      const e = errorOf(r);
      if (e) return clear(tableHost, note(e, "bad"));
      const d = r.data;
      hearLight(d);
    if (typeof d.show_collapsed === "boolean") {
      showCollapsed = d.show_collapsed;
      localStorage.setItem("sc.show_collapsed", showCollapsed ? "1" : "0");
    }
    if (typeof d.show_outside_price === "boolean") {
      showOutsidePrice = d.show_outside_price;
      localStorage.setItem("sc.show_outside_price", showOutsidePrice ? "1" : "0");
    }
    if (typeof d.show_stale === "boolean") {
      showStale = d.show_stale;
      localStorage.setItem("sc.show_stale", showStale ? "1" : "0");
    }
    applyLiveToScannerData(d);
    last = d;
    if (String(d.preset ?? "") !== presetNow) {
      presetNow = String(d.preset ?? "");
      prefs = colPrefs(presetNow);
      drawListBar(d);
    } else if (!listBar.contains(document.activeElement) && !listBar.querySelector('[aria-expanded="true"]')) drawListBar(d);
    drawHead(d);
    renderLaneBar(d);
    if (!countryBox.contains(document.activeElement)) {
      clear(
        countryBox,
        countryFilter(d, async (codes) => {
          const e = errorOf(await post("/api/scanner/settings", { hide_countries: codes }));
          if (e) clear(msg, note(e, "bad"));
          void load();
        }),
      );
    }
    if (!dailyHost.contains(document.activeElement)) {
      clear(
        dailyHost,
        dailyBox(d, async (body) => {
          const e = errorOf(await post("/api/scanner/settings", body));
          if (e) clear(msg, note(e, "bad"));
          void load();
        }),
      );
    }
    const fs = d.floor_settings;
    const pmMin = d.pm_vol_min_pct ?? 10;
    clear(
      floorsLine,
      fs
        ? `Crash-bounce and outside-price rows hidden by default · Floors: dollar volume ≥ ${usdCompact(fs.min_dollar_volume)} today · spread ≤ ${fs.spread_limit_pct}% (${fs.regular_session ? "regular" : "outside regular"}; dims rows below) · PM chart levels ≥ ${pmMin}% 20d avg`
        : "Crash-bounce and outside-price rows hidden by default; alerts & sound use strict filters",
    );
    if (!d.on) {
      emptyBox.hidden = false;
      clear(emptyBox, OFF_WORDS, " · ", h("a", { href: "/setup?tab=news", "data-nav": "1" }, "Setup"));
      clear(tableHost);
      clear(top3Host);
      clear(subHost);
      clear(reversalHost, ...reversalLaneBody(d, picked, pick));
      clear(reversalCount);
      clear(stamp);
      return;
    }
    clear(lastHost, lastSessionBox(d.last_session, pick, picked));
    const ew = emptyWords(d);
    emptyBox.hidden = !ew;
    if (ew) clear(emptyBox, ew);
    const shownRows = visibleScannerData(d).viewData.rows ?? [];
    if (!shownRows.length) {
      clear(tableHost, h("p", { class: "dim" }, String(d.words ?? "No rows yet.")));
      clear(top3Host);
    } else if (!dragging) clear(tableHost, tableEl(d));
    if (!subHost.contains(document.activeElement)) clear(subHost, ...subLists(d, pick));
    const revN = typeof d.reversal_lane?.count === "number" ? d.reversal_lane.count : (d.reversal_lane?.rows ?? []).length;
    clear(reversalCount, `${revN} ${revN === 1 ? "name" : "names"} · view only`);
    clear(reversalHost, ...reversalLaneBody(d, picked, pick));
    const at = d.read_at ? Date.parse(d.read_at) : NaN;
    clear(stamp, Number.isFinite(at) ? `${clock(d.read_at, true)} · ${ageWords((Date.now() - at) / 1000)}` : "");
    } finally {
      if (seq === loadSeq) loadInFlight = false;
    }
  };

  const mergedAlertsData = (ad: any): any => {
    if (!ad || !liveAlerts.length) return ad;
    const newsKind = (ad.kinds ?? []).find((k: any) => k.key === "news");
    if (newsKind && newsKind.on === false) return ad;
    const serverAlerts = (ad.alerts ?? []).map((a: any) => ({ ...a }));
    const prepended: any[] = [];
    for (const la of liveAlerts) {
      const idx = serverAlerts.findIndex(
        (sa: any) =>
          sa.kind === "news" &&
          String(sa.symbol ?? "").toUpperCase() === la.symbol &&
          (String(sa.detail ?? "").includes(la._headline) ||
            sameHeadlineMinute(
              {
                headline: String(sa.detail ?? "").replace(/^[A-Z0-9:-]+\s*:\s*/i, ""),
                published_at: sa.at,
                symbols: [la.symbol],
              },
              { headline: la._headline, published_at: la.at, symbols: [la.symbol] },
            )),
      );
      if (idx >= 0) {
        serverAlerts[idx]._liveFresh = true;
      } else {
        prepended.push(la);
      }
    }
    return { ...ad, alerts: [...prepended, ...serverAlerts] };
  };

  const renderAlertsData = (rawAd: any) => {
    const merged = mergedAlertsData(rawAd);
    const ad = alertSort === "time" && alertOldest && merged ? { ...merged, alerts: [...(merged.alerts ?? [])].reverse() } : merged;
    clear(
      alertHost,
      ...alertsBody(
        ad,
        async (key) => {
          const off = ((rawAd.kinds ?? []) as any[]).filter((k) => (k.key === key ? k.on : !k.on)).map((k) => k.key);
          await post("/api/scanner/settings", { alerts_off: off });
          void loadAlerts();
        },
        pick,
        async (af) => {
          const a = await post("/api/scanner/settings", { alert_filter: af });
          const e = errorOf(a);
          clear(msg, e ? note(e, "bad") : note("Strict alert filter saved.", "good"));
          void loadAlerts();
        },
        (next) => {
          alertOldest = next === "time" && alertSort === "time" ? !alertOldest : false;
          alertSort = next;
          void loadAlerts();
        },
        alertOldest,
      ),
    );
  };

  /** One read at a time: two at once would both ring for the same alert. */
  let alertsBusy = false;
  let alertsAgain = false;
  /** The next read is shown even while a control in the list is in use: that control asked for it. */
  let alertsShow = false;
  /** Not read, or read and not shown: the next refresh asks again. */
  let alertsOwed = false;
  /** The strongest sound not rung yet. */
  let due: Sound | null = null;
  const ring = atMost(CHIME_MS, () => {
    if (due && soundOn && root.isConnected) chimes.play(due);
    due = null;
  });
  const loadAlerts = async (show = true) => {
    alertsAgain = true;
    alertsShow ||= show;
    if (alertsBusy) return;
    alertsBusy = true;
    try {
      while (alertsAgain) {
        alertsAgain = false;
        const shown = alertsShow;
        alertsShow = false;
        await readAlerts(shown);
      }
    } finally {
      alertsBusy = false;
      // Alerts found together are told one by one: they ring once, when the last is read.
      if (due) ring.ask();
    }
  };
  const readAlerts = async (show: boolean) => {
    const r = await getWithin(alertsUrl(seen, alertSort), ALERTS_WAIT_MS);
    const e = errorOf(r);
    // A list in use rings, but is not drawn anew under the hand.
    const held = !show && alertHost.contains(document.activeElement);
    alertsOwed = held || e !== null;
    light.fail(e && `Alerts not read: ${e}`);
    if (e) {
      if (lastAlertsResp) say("scanner.alerts-read", `The scanner's alerts could not be read, so new ones may be missing: ${e}`, { still: () => alertsOwed });
      else if (!held) clear(alertHost, note(e, "bad"));
      return;
    }
    lastAlertsResp = r.data;
    soundOn = r.data.sound !== false;
    soundBtn.textContent = soundOn ? "Sound on" : "Sound off";
    soundBtn.setAttribute("aria-pressed", String(soundOn));
    const which = seen === null ? null : soundFor(r.data);
    seen = r.data.newest_id ?? seen ?? 0;
    if (which && (!due || SOUND_RANK[which] > SOUND_RANK[due])) due = which;
    if (!held) renderAlertsData(r.data);
  };

  const hdr = h("h2", { class: "sc-inline-hdr" }, "Scanner · 5 pillars", hint("Pillars: % up, rel vol, price range, float, breaking news. ? = unchecked. Data only, never a trade call.", "the scanner"), popOut(() => "/scanner", "the scanner"));
  thBox.hidden = !filtersOpen;
  const filtersBtn = h("button", { type: "button", class: `mini${filtersOpen ? " on" : ""}`, "aria-expanded": String(filtersOpen) }, "Filters");
  filtersBtn.addEventListener("click", () => {
    filtersOpen = !filtersOpen;
    localStorage.setItem("sc.filters", filtersOpen ? "1" : "0");
    thBox.hidden = !filtersOpen;
    filtersBtn.classList.toggle("on", filtersOpen);
    filtersBtn.setAttribute("aria-expanded", String(filtersOpen));
  });
  const backBtn = h(
    "button",
    {
      type: "button",
      class: "mini on",
      onclick: () => switchPageMode("dashboard"),
    },
    "← HOD Dashboard",
  );
  const top = h("section", { class: "panel sc-top" }, h("div", { class: "sc-top-bar" }, backBtn, hdr, light.el, head, filtersBtn), thBox);
  const haltNote = h("div", {});
  const gainers = h("section", { class: "panel" }, h("h2", {}, "Top gainers", h("span", { class: "right dim" }, stamp)), floorsLine, laneBarHost, lastHost, emptyBox, top3Host, listBar, haltNote, tableHost, subHost);
  const reversal = h("section", { class: "panel rev-panel" }, h("h2", {}, "Down-move / reversal lane ", h("span", { class: "badge rev-view" }, "VIEW ONLY"), reversalCount), reversalHost);
  const quotePanel = h("section", { class: "panel sc-inspector" }, h("h2", {}, quoteTitle), msg, chartHost, quoteHost);
  const checklist = checklistPanel(() => void load());
  const chkFold = h("details", { class: "sc-chk-fold" }, h("summary", {}, "Pre-market checklist"), checklist.el);
  const alertsPanel = panel("Alerts", soundBtn, alertHost);

  const toolDefs: Array<{ key: string; label: string; el: HTMLElement }> = [
    { key: "log", label: "Trade Log", el: tradeLogPanel() },
    { key: "card", label: "Report Card", el: reportCardPanel() },
    { key: "audit", label: "Decile Audit", el: scannerAuditPanel() },
  ];
  let activeTool: string | null = null;
  const toolBtns = new Map<string, HTMLButtonElement>();
  const syncTools = () => {
    for (const t of toolDefs) {
      const on = activeTool === t.key;
      t.el.hidden = !on;
      const b = toolBtns.get(t.key);
      if (b) {
        b.classList.toggle("on", on);
        b.setAttribute("aria-pressed", String(on));
      }
    }
  };
  const toolsBar = h(
    "div",
    { class: "sc-tools-bar" },
    h("span", { class: "dim small" }, "Tools"),
    ...toolDefs.map((t) => {
      const b = h(
        "button",
        {
          type: "button",
          class: "mini",
          "data-tool": t.key,
          "aria-pressed": "false",
          onclick: () => {
            activeTool = activeTool === t.key ? null : t.key;
            syncTools();
            if (activeTool) t.el.dispatchEvent(new Event("shown"));
          },
        },
        t.label,
      ) as HTMLButtonElement;
      toolBtns.set(t.key, b);
      return b;
    }),
  );
  syncTools();
  const toolsWrap = h("div", { class: "sc-tools" }, toolsBar, ...toolDefs.map((t) => t.el));
  const cockpit = h("div", { class: "sc-cockpit" }, h("div", { class: "sc-left" }, gainers, reversal, alertsPanel), h("div", { class: "sc-right" }, quotePanel, chkFold));
  const classicBody = h("div", { class: "sc", hidden: true }, top, cockpit, toolsWrap);
  const halts = haltList(classicBody);
  haltNote.append(halts.el);
  const hodHost = h("div", {});
  clear(root, h("div", { class: "sc-wrap" }, hodHost, classicBody));
  const hod = hodScannerView(hodHost, {
    initialSymbol: picked || undefined,
    onOpenClassic: (sym) => {
      if (sym) void pick(sym);
      switchPageMode("classic");
    },
    onTabChange: (t) => {
      if (t !== "classic") switchPageMode(t);
    },
  });
  function switchPageMode(mode: HodWorkspaceTab) {
    const classic = mode === "classic";
    hodHost.hidden = classic;
    classicBody.hidden = !classic;
    if (!classic) hod.setTab(mode);
  }
  if (new URLSearchParams(location.search).get("tab") === "classic") {
    hod.setTab("classic");
    switchPageMode("classic");
  }
  await load();
  const offAlerts = onScannerLive((said) => {
    if ((said.kept || said.missed) && root.isConnected) void loadAlerts(false);
  });
  await loadAlerts();
  await refreshQuote();
  if (picked) await checklist.show(picked);
  const offLive = onLiveNews((incoming) => {
    if (!root.isConnected) {
      offLive();
      return;
    }
    const gainerRows: any[] = last?.rows ?? [];
    const revRows: any[] = last?.reversal_lane?.rows ?? [];
    let touchedScannerRow = false;
    let touchedQuote = false;
    let addedAlert = false;
    for (const item of [...incoming].reverse().filter((x) => x.story !== false)) {
      for (const rawSym of item.symbols) {
        const sym = String(rawSym ?? "").toUpperCase();
        if (!sym) continue;
        const matchRow = gainerRows.find((r) => String(r?.symbol ?? "").toUpperCase() === sym);
        const matchRev = revRows.find((r) => String(r?.symbol ?? "").toUpperCase() === sym);
        const isPicked = picked && sym === picked.toUpperCase();
        if (!matchRow && !matchRev && !isPicked) continue;
        liveBySymbol.set(sym, item);
        if (matchRow || matchRev) {
          touchedScannerRow = true;
          freshLaneFlash = true;
        }
        if (isPicked) touchedQuote = true;
        if ((matchRow || matchRev) && last?.on) {
          const rowInfo = matchRow ?? matchRev;
          const dup = liveAlerts.some(
            (a) =>
              a.symbol === sym &&
              (a._newsId === item.id ||
                sameHeadlineMinute({ headline: a._headline, published_at: a.at, symbols: [sym] }, item)),
          );
          if (!dup) {
            liveAlerts.unshift({
              id: -item.id,
              _newsId: item.id,
              _headline: item.headline,
              _liveFresh: true,
              at: item.published_at,
              symbol: sym,
              kind: "news",
              words: "NEWS",
              price: rowInfo?.price ?? null,
              detail: `${item.source}: ${item.headline}`,
              src: item.src ?? `table news_items, row id=${item.id}`,
              metrics: rowInfo
                ? {
                    price: rowInfo.price,
                    volume: rowInfo.volume,
                    low_volume: rowInfo.low_volume,
                    float: rowInfo.float,
                    relvol: rowInfo.relvol,
                    five_min_pct: rowInfo.five_min_pct,
                    gap_pct: rowInfo.gap_pct,
                    change_pct: rowInfo.change_pct,
                    strategy: last?.preset ?? "5 PILLARS",
                  }
                : {},
              heat: 2,
              count: 1,
            });
            if (liveAlerts.length > 100) liveAlerts.length = 100;
            addedAlert = true;
          }
        }
      }
    }
    if (touchedScannerRow && last?.on) {
      applyLiveToScannerData(last);
      renderLaneBar(last);
      const shownRows = visibleScannerData(last).viewData.rows ?? [];
      if (!shownRows.length) clear(tableHost, h("p", { class: "dim" }, String(last.words ?? "No rows in this lane.")));
      else if (!dragging) clear(tableHost, tableEl(last));
      clear(reversalHost, ...reversalLaneBody(last, picked, pick));
    }
    if (touchedQuote && lastQuoteResp && !quoteHost.contains(document.activeElement)) {
      renderQuoteData(lastQuoteResp);
    }
    if (addedAlert) {
      const base = lastAlertsResp ?? { kinds: [], alerts: [] };
      const newsKind = (base.kinds ?? []).find((k: any) => k.key === "news");
      const newsSound = soundChoice("news");
      if (!newsKind || newsKind.on !== false) {
        if (!alertHost.contains(document.activeElement)) renderAlertsData(base);
        if (soundOn && newsSound !== "silent") chimes.play(newsSound as Sound);
      }
    }
  });

  let turns = 0;
  const timer = setInterval(() => {
    if (!root.isConnected) {
      clearInterval(timer);
      if (flashTimer) clearTimeout(flashTimer);
      offLive();
      offAlerts();
      ring.stop();
      light.stop();
      hod.stop();
      halts.dispose();
      view?.dispose();
      closeCatalystCard();
      return;
    }
    void load(true);
    if (++turns % ALERTS_EVERY === 0 || alertsOwed) void loadAlerts(false);
    if (!quoteHost.contains(document.activeElement)) void refreshQuote();
  }, REFRESH_MS);
}

function overnightBandForm(ob: any, bandMsg: HTMLElement): HTMLElement {
  const numBox = (val: number, label: string, step = "0.1") =>
    h("input", { type: "number", step, min: "0", inputmode: "decimal", value: String(val), "aria-label": label, class: "th" }) as HTMLInputElement;
  const pct = numBox(typeof ob?.band_pct === "number" ? ob.band_pct : 20, "Overnight band percent (unverified)");
  const pivot = numBox(typeof ob?.pivot_usd === "number" ? ob.pivot_usd : 15, "Overnight band pivot price in dollars (unverified)");
  const minUsd = numBox(typeof ob?.min_band_usd === "number" ? ob.min_band_usd : 3, "Overnight minimum band width in dollars (unverified)");
  const warnPct = numBox(typeof ob?.warn_within_pct === "number" ? ob.warn_within_pct : 20, "Overnight band warning margin percent (unverified)");
  const save = h("button", { type: "button", class: "mini" }, "Save band settings");
  save.addEventListener("click", async () => {
    const a = await post("/api/scanner/settings", {
      overnight_band: {
        band_pct: Number(pct.value),
        pivot_usd: Number(pivot.value),
        min_band_usd: Number(minUsd.value),
        warn_within_pct: Number(warnPct.value),
      },
    });
    const e = errorOf(a);
    clear(bandMsg, note(e ?? "Overnight band settings saved (unverified: check the exchange rule).", e ? "bad" : "good"));
  });
  return h(
    "div",
    { class: "ovb-settings", style: "margin-top:10px" },
    h("h3", {}, "OVERNIGHT HALT BAND · UNVERIFIED"),
    h(
      "p",
      { class: "dim small" },
      `${String(ob?.note ?? "unverified: check the exchange rule")} — defaults from study notes (20% above $15, $3.00 minimum band width); never treated as exchange fact.`,
    ),
    h(
      "div",
      { class: "row" },
      h("label", {}, "Band % ", pct),
      h("label", {}, "Above $ ", pivot),
      h("label", {}, "Min width $ ", minUsd),
      h("label", {}, "Warn within % ", warnPct),
      save,
    ),
  );
}

export function scannerSwitch(readFirst?: () => Promise<any>): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const bandHost = h("div", {});
  const msg = h("div", { "aria-live": "polite" });
  const bandMsg = h("div", { "aria-live": "polite" });
  const load = async (initial = false) => {
    const r = await (initial && readFirst ? readFirst() : get("/api/scanner"));
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    clear(bandHost, overnightBandForm(r.data.overnight_band, bandMsg));
    if (r.data.on) {
      const off = h("button", { type: "button" }, "Turn off");
      off.addEventListener("click", async () => {
        const a = await post("/api/setup/scanner", { on: false });
        clear(msg, note(errorOf(a) ?? "The scanner is off.", errorOf(a) ? "bad" : "good"));
        void load();
      });
      return clear(body, h("p", {}, h("strong", {}, "ON"), " Reads quotes, history, float and news for the short list."), h("p", {}, off));
    }
    const on = h("button", { type: "button" }, "Turn on");
    const ask = h("span", { hidden: true });
    on.addEventListener("click", () => {
      on.hidden = true;
      ask.hidden = false;
      const yes = h("button", { type: "button", class: "primary" }, "Yes, turn on");
      const no = h("button", { type: "button" }, "No");
      yes.addEventListener("click", async () => {
        const a = await post("/api/setup/scanner", { on: true, confirm: true });
        clear(msg, note(errorOf(a) ?? "The scanner is on.", errorOf(a) ? "bad" : "good"));
        void load();
      });
      no.addEventListener("click", () => {
        on.hidden = false;
        ask.hidden = true;
      });
      clear(ask, h("strong", {}, "Turn the scanner on? "), yes, " ", no);
    });
    clear(body, h("p", {}, h("strong", {}, "OFF"), " Nothing is asked of any source."), h("p", {}, on, ask));
  };
  void load(true);
  return h(
    "div",
    { class: "ap-switch" },
    h("h3", {}, "SCANNER", hint("Read-only scanner. Off after install; on takes one confirm, off is one tap.", "the scanner switch")),
    body,
    msg,
    bandHost,
    bandMsg,
  );
}

export function scannerFloorsBox(readFirst?: () => Promise<any>): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const render = (data: any) => {
    const fs = data.floor_settings ?? {};
    const dv = h("input", { class: "sc-in", type: "number", min: "0", step: "10000", value: String(fs.min_dollar_volume ?? 250000), "aria-label": "Minimum dollar volume today" }) as HTMLInputElement;
    const reg = h("input", { class: "sc-in", type: "number", min: "0", max: "100", step: "0.1", value: String(fs.spread_max_regular_pct ?? 1), "aria-label": "Max spread regular hours (%)" }) as HTMLInputElement;
    const ext = h("input", { class: "sc-in", type: "number", min: "0", max: "100", step: "0.1", value: String(fs.spread_max_ext_pct ?? 2), "aria-label": "Max spread outside regular (%)" }) as HTMLInputElement;
    const pmMin = h("input", { class: "sc-in", type: "number", min: "0", max: "1000", step: "1", value: String(data.pm_vol_min_pct ?? 10), "aria-label": "Min pre-market volume (% of 20d avg)" }) as HTMLInputElement;
    const save = h("button", { type: "button", class: "mini" }, "Save floors");
    save.addEventListener("click", async () => {
      const a = await post("/api/scanner/settings", {
        floors: {
          min_dollar_volume: Number(dv.value),
          spread_max_regular_pct: Number(reg.value),
          spread_max_ext_pct: Number(ext.value),
        },
        pm_vol_min_pct: Number(pmMin.value),
      });
      const e = errorOf(a);
      clear(msg, note(e ?? "Scanner floors saved.", e ? "bad" : "good"));
      if (!e && a.data?.floor_settings) render(a.data);
    });
    clear(
      body,
      h(
        "table",
        { class: "dense" },
        h(
          "tbody",
          {},
          h("tr", {}, h("td", { class: "dim" }, "Min dollar volume today"), h("td", {}, dv, h("span", { class: "unit" }, "$"))),
          h("tr", {}, h("td", { class: "dim" }, "Max spread (regular hours)"), h("td", {}, reg, h("span", { class: "unit" }, "%"))),
          h("tr", {}, h("td", { class: "dim" }, "Max spread (outside regular)"), h("td", {}, ext, h("span", { class: "unit" }, "%"))),
          h("tr", {}, h("td", { class: "dim" }, "Min pre-market vol (20d avg)"), h("td", {}, pmMin, h("span", { class: "unit" }, "%"))),
        ),
      ),
      h("div", { class: "row" }, save),
    );
  };
  const load = async () => {
    const r = await (readFirst ? readFirst() : get("/api/scanner"));
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    render(r.data);
  };
  void load();
  return h(
    "div",
    { class: "ap-switch" },
    h("h3", {}, "SCANNER FLOORS", hint("Rows under a floor stay visible in the Top gainers list but are dimmed with the reason.", "scanner floors")),
    body,
    msg,
  );
}

export function scannerPanel(): HTMLElement {
  const first = get("/api/scanner");
  return panel("Scanner", scannerSwitch(() => first), scannerFloorsBox(() => first));
}

const signed2 = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `${x >= 0 ? "+" : ""}${x.toFixed(2)}%` : "—");
const retCell = (s: any): string =>
  s && typeof s.mean_pct === "number"
    ? `${signed2(s.mean_pct)} (n=${s.n}, ${Math.round(s.win_pct ?? 0)}% win)`
    : `— (n=${s?.n ?? 0})`;

export function auditBody(
  d: any,
  metric: "relvol" | "change_pct",
  onMetric: (m: "relvol" | "change_pct") => void,
  onRefresh?: () => void,
): HTMLElement[] {
  const controls = h(
    "div",
    { class: "row", style: "margin:0 0 6px" },
    h("span", { class: "dim" }, "Rank by:"),
    ...(
      [
        ["relvol", "Relative volume"],
        ["change_pct", "% up"],
      ] as ["relvol" | "change_pct", string][]
    ).map(([k, label]) => {
      const b = h("button", { type: "button", class: `chip${metric === k ? " on" : ""}`, "data-audit-metric": k, "aria-pressed": String(metric === k) }, label);
      b.addEventListener("click", () => onMetric(k));
      return b;
    }),
    onRefresh
      ? (() => {
          const r = h("button", { type: "button", class: "mini", style: "margin-left:auto" }, "Refresh");
          r.addEventListener("click", onRefresh);
          return r;
        })()
      : null,
  );
  const m = d?.metrics?.[metric];
  if (!m) return [controls, h("p", { class: "dim" }, "No audit data yet.")];
  const out: HTMLElement[] = [controls];
  const deciles: any[] = m.deciles ?? [];
  // With no table under it, it says why there is none.
  if (m.sample_warning && !deciles.length) out.push(h("p", { class: "dim" }, String(m.sample_warning)));
  out.push(
    h(
      "div",
      { class: "dim audit-sum" },
      `Last ${d.days ?? 90}d · Hits: ${m.n_total ?? 0} · With stored bars: ${m.n_with_bars ?? 0} (+5m: ${m.n_5m ?? 0}, +30m: ${m.n_30m ?? 0}, close: ${m.n_close ?? 0})${m.sample_warning && deciles.length ? " · small sample" : ""}`,
    ),
  );
  if ((m.n_total ?? 0) > 0) {
    out.push(
      h(
        "div",
        { class: "dim audit-sum" },
        `Overall: +5 min ${retCell(m.overall?.ret_5m)} · +30 min ${retCell(m.overall?.ret_30m)} · Close ${retCell(m.overall?.ret_close)}`,
      ),
    );
  }
  if (m.top_vs_bottom && !m.sample_too_small) {
    out.push(
      h(
        "div",
        { class: "audit-spread" },
        `Top vs bottom decile (D10 − D1): +5 min ${signed2(m.top_vs_bottom.ret_5m_pct)} · +30 min ${signed2(m.top_vs_bottom.ret_30m_pct)} · Close ${signed2(m.top_vs_bottom.ret_close_pct)}`,
      ),
    );
  }
  if (deciles.length) {
    const fmtVal = (v: unknown) => (typeof v === "number" ? (metric === "relvol" ? `${v.toFixed(1)}x` : `${v.toFixed(1)}%`) : "—");
    out.push(
      h(
        "div",
        { class: "scroll" },
        h(
          "table",
          { class: "dense" },
          h(
            "thead",
            {},
            h("tr", {}, h("th", {}, "DECILE"), h("th", { class: "num" }, "RANGE"), h("th", { class: "num" }, "HITS"), h("th", { class: "num" }, "+5 MIN"), h("th", { class: "num" }, "+30 MIN"), h("th", { class: "num" }, "CLOSE")),
          ),
          h(
            "tbody",
            {},
            ...deciles.map((row) =>
              h(
                "tr",
                {},
                h("td", {}, String(row.label)),
                h("td", { class: "num dim" }, `${fmtVal(row.min_val)}–${fmtVal(row.max_val)}`),
                h("td", { class: "num" }, `${row.with_bars}/${row.hits}`),
                h("td", { class: `num${row.ret_5m?.small ? " dim" : ""}` }, retCell(row.ret_5m)),
                h("td", { class: `num${row.ret_30m?.small ? " dim" : ""}` }, retCell(row.ret_30m)),
                h("td", { class: `num${row.ret_close?.small ? " dim" : ""}` }, retCell(row.ret_close)),
              ),
            ),
          ),
        ),
      ),
    );
  }
  return out;
}

export function scannerAuditPanel(): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  let metric: "relvol" | "change_pct" = "relvol";
  let lastData: any = null;
  const draw = () => {
    if (!lastData) return;
    clear(
      body,
      ...auditBody(
        lastData,
        metric,
        (next) => {
          metric = next;
          draw();
        },
        () => void load(),
      ),
    );
  };
  const load = async () => {
    const r = await get("/api/scanner/audit");
    const e = errorOf(r);
    if (e) return clear(body, h("p", { class: "dim" }, e));
    lastData = r.data;
    draw();
  };
  void load();
  const el = panel(
    "Rank decile audit",
    hint("Past scanner hits grouped by rank decile vs +5m, +30m and close returns.", "rank decile audit"),
    body,
  );
  el.addEventListener("shown", () => {
    const m = lastData?.metrics?.[metric];
    if (m?.sample_warning && m.deciles?.length) say("scanner.sample-small", String(m.sample_warning));
  });
  return el;
}
