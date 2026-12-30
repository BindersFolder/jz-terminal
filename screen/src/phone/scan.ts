import "./scan.css";
import { errorOf, getWithin, type Reply } from "../api";
import { dateOf, dayOf, nyWall } from "../chartdata";
import { clock } from "../fmt";
import { haltLinesFor } from "../haltlines";
import { haltChip, haltFact, haltLine, haltList } from "../halts";
import { askjAbout, askjButton } from "../inplay";
import { addAbout, addButton, inOrder } from "../picks";
import "../stockmenu";
import {
  ageWords,
  burstWords,
  cautionStrip,
  emptyWords,
  floatCell,
  isDeadRow,
  listingStrip,
  millions,
  newsCell,
  OFF_WORDS,
  REFRESH_MS,
  relvolText,
  relvolWhy,
  rowTier,
  SPLIT_WHY,
  splitCheck,
  signed,
  spreadWords,
  THIN_WORDS,
  times,
  volumeWords,
} from "../pages/scanner";
import { onScannerLive } from "../newsstream";
import { say } from "../notices";
import { applyHodViewMode, HOD_STRATEGIES, mergeJzEnrichment, type HodCollapsedRow } from "../scanner/hodview";
import { atMost, healthLight, hearLight, LiveRows } from "../scanner/live";
import { clear, h, note } from "../ui";
import { lastText } from "../watchrow";
import { SYMBOL_RE, type PhoneView } from "./views";

type List = "momentum" | "ranked" | "mine";
const LISTS: [List, string][] = [
  ["momentum", "Momentum"],
  ["ranked", "Ranked"],
  ["mine", "My list"],
];
const LIST_KEY = "phone.scan.list";
const WATCH_KEY = "phone.scan.watch";
const HOD = "/api/scanner/hod";
/** My list asks a broker for its prices, so it asks less often. */
const MINE_MS = 15_000;
const SOON_MS = 3_000;
const SOON_TRIES = 5;
const WAIT_MS = 10_000;
/** A read older than this says its age. */
const AGE_SAYS_S = 15;
const PRICE_OLD_S = 60;
/** The scanner reads the market every few seconds: a read older than this is not what it sees now. */
const SCANNER_OLD_S = 60;
const POPS_MAX = 12;
const ROWS_MAX = 150;
const QUOTES_MAX = 50;
/** After a finger lifts its tap still has to land: nothing moves until then. */
const TAP_MS = 300;
const PAINT_MS = 250;

const WAITING = "Waiting for High-of-Day momentum triggers from the scanner feed…";
const TRADABLE = ["stock", "fund", "stock or fund"];

const finite = (x: unknown): x is number => typeof x === "number" && Number.isFinite(x);
const iso = (ms: unknown): string => (finite(ms) ? new Date(ms).toISOString() : "");
const price = (x: unknown): string => (finite(x) ? lastText(x) : "—");

/** A New York time, with its day in front when that is not today: the weekday, or from a week back the date. */
function timeOf(ms: unknown, now: number): string {
  const time = clock(iso(ms));
  if (!finite(ms)) return time;
  const [day, today] = [dateOf(nyWall(ms)), dateOf(nyWall(now))];
  if (day === today) return time;
  const days = (Date.parse(today) - Date.parse(day)) / 86_400_000;
  const said = (o: Intl.DateTimeFormatOptions) => new Date(day).toLocaleDateString("en-US", { timeZone: "UTC", ...o });
  if (days > 0 && days < 7) return `${said({ weekday: "short" })} ${time}`;
  return `${said({ month: "short", day: "numeric", ...(day.slice(0, 4) === today.slice(0, 4) ? {} : { year: "numeric" }) })}, ${time}`;
}

const tone = (x: unknown): Row["tone"] => (finite(x) && x !== 0 ? (x > 0 ? "up" : "down") : "");
const joined = (...parts: (string | false | null | undefined)[]): string => parts.filter(Boolean).join(" · ");
const named = (label: string, text: string): string => (text === "—" ? "" : `${label} ${text}`);

export interface Tag {
  text: string;
  kind?: "count" | "dim";
  /** Said in words in the opened row: a phone has no hover. */
  why?: string;
}

/** What a row shows, as plain words: the same words mean nothing is drawn again. */
export interface Row {
  symbol: string;
  /** A stock or a fund. Only these are looked up on the halt list, where a future's letters can be a stock's. */
  stock: boolean;
  price: string;
  pct: string;
  tone: "up" | "down" | "";
  /** The numbers are old: drawn dim. */
  old: boolean;
  tags: Tag[];
  line: string[];
  facts: string[];
  came: { at: string; words: string; price: string }[];
  news: { headline: string; from: string } | null;
  noNews: string;
  /** Why it has no Chart and Buy; empty when it has. */
  shut: string;
  /** Changes when the stock comes up again. */
  mark: string;
}

const strip = (el: HTMLElement | null, only = ".lb"): Tag[] =>
  [...(el?.querySelectorAll<HTMLElement>(only) ?? [])].map((b) => ({ text: b.textContent ?? "", why: b.title }));

/**
 * Every mark a row carries; a new one is added here. `row` is the scanner's own row for it:
 * null when it came up but was not on the scanner's list at its last read, undefined when the scanner never had it.
 */
export function rowTags(symbol: string, o: { count?: number; row?: any }, now: number): Tag[] {
  const r = o.row;
  const tags: Tag[] = [];
  if (o.count) tags.push({ text: `×${o.count}`, kind: "count" });
  if (r === null) tags.push({ text: "warnings not known", kind: "dim", why: `${symbol} was not on the scanner's list when it last read, so what it would warn about is not known.` });
  if (!r) return tags;
  tags.push(...strip(cautionStrip(r.caution)));
  if (r.collapsed?.flagged) tags.push({ text: "CRASH BOUNCE", why: String(r.collapsed.why || "Price < 20% of 52-week high or down > 50% over 5 trading days") });
  else if (r.collapsed?.state === "unknown") tags.push({ text: "history unknown", kind: "dim", why: "52-week high or 5-day daily bars not read yet" });
  if (splitCheck(r)) tags.push({ text: "split, check", why: String(r.reverse_split.detail || SPLIT_WHY) });
  const china = r.caution?.china_hk?.flagged === true;
  const listing = strip(listingStrip(r.listing, splitCheck(r)), china ? ".ca-warn" : ".ca-warn, .ctry-risk");
  // An adjusted split still shows when the listing's marks do not have it.
  const split = r.reverse_split;
  if (split?.recent_5d && ![...tags, ...listing].some((t) => t.text.toUpperCase().includes("SPLIT"))) tags.push({ text: "REV SPLIT", why: String(split.detail ?? "") });
  tags.push(...listing);
  if (r.print_stale === true) tags.push({ text: "old print", why: r.print_at ? `Last trade ${timeOf(Date.parse(r.print_at), now)}.` : "The time of its last trade is not known." });
  if (r.below_floor === true) tags.push({ text: String(r.floor_reason || "below floor"), why: r.floor_reason ? "" : "Too thin or too wide a spread for the scanner's floors." });
  if (r.low_volume === true) tags.push({ text: "low volume", why: THIN_WORDS });
  return tags;
}

function floatWords(f: any, shares?: unknown): string {
  const text = f ? floatCell(f).text : "unknown";
  if (text !== "unknown") return named("Float", text);
  return finite(shares) && shares > 0 ? named("Float", millions(shares)) : "";
}

function floatWhy(f: any, shares?: unknown): string {
  if (!floatWords(f, shares)) return "Float not known";
  return f && f.state !== "known" && floatCell(f).text !== "unknown" ? `Float ${floatCell(f).title}` : "";
}

function newest(r: any, ev?: any): Pick<Row, "news" | "noNews"> {
  const found = [r?.news, r?.news_lane, r?.catalyst, ev?.news && { ...ev.news, at: iso(ev.news.published_at_ms) }]
    .filter((n) => typeof n?.headline === "string" && n.headline)
    .sort((a, b) => (Date.parse(b.at) || 0) - (Date.parse(a.at) || 0));
  const n = found[0];
  if (!n) {
    const why = r?.news_lane?.why ?? r?.news?.why;
    return { news: null, noNews: why ? `No headline: ${why}` : "No headline from the scanner." };
  }
  const kind = r?.catalyst?.headline === n.headline && !["OTHER", "none"].includes(r.catalyst.kind) ? r.catalyst.kind : "";
  const age = Number.isFinite(Date.parse(n.at)) ? newsCell({ state: "found", at: n.at }).text : "time not known";
  return { news: { headline: n.headline, from: joined(kind, age, n.source && String(n.source)) }, noNews: "" };
}

const cannotOpen = (symbol: string): string => (SYMBOL_RE.test(symbol) ? "" : "The Trade tab cannot open this symbol.");

function cameWords(p: HodCollapsedRow): string {
  const ev = p.latest;
  const name = ev.strategy_name || HOD_STRATEGIES.find((s) => s.kind === ev.strategy)?.name || "Came up";
  return `${name} ${burstWords({ count: p.burst_count, span_secs: p.burst_span_secs })}`.trim();
}
const cameList = (pops: HodCollapsedRow[], now: number): Row["came"] =>
  pops.map((p) => ({ at: timeOf(p.latest.timestamp_ms, now), words: cameWords(p), price: price(p.latest.price) }));

const perSymbol = (d: any): HodCollapsedRow[] => applyHodViewMode((d?.alerts ?? []).filter((a: any) => typeof a?.latest?.symbol === "string"), "unique");

/** Whether what Momentum's answer holds is of the scanner's day now: while it is off, the last day's stays. */
const ofToday = (d: any, now: number): boolean => d?.day === dayOf(nyWall(now));
const scannerNow = (d: any, now: number): boolean => d?.on !== false && now - Date.parse(d?.updated_at) <= SCANNER_OLD_S * 1000;

/** The scanner's row in Momentum's answer. An old print and thin trading are of their day only, and go with it. */
function scannerRow(symbol: string, d: any, now: number): any {
  const r = mergeJzEnrichment(symbol, d?.jz_by_symbol) ?? null;
  return r && !ofToday(d, now) ? { ...r, print_stale: false, below_floor: false, low_volume: false } : r;
}

/** One row per symbol, the newest first, with the price and % of its newest time. */
export function momentumRows(d: any, now: number): Row[] {
  return perSymbol(d).map((r) => {
    const ev = r.latest;
    const symbol = ev.symbol.toUpperCase();
    const pops = r.pops ?? [r];
    const sc = scannerRow(symbol, d, now);
    return {
      symbol,
      stock: true,
      price: price(ev.price),
      pct: signed(ev.change_from_close_pct),
      tone: tone(ev.change_from_close_pct),
      old: false,
      tags: rowTags(symbol, { count: pops.length, row: sc }, now),
      line: [`${timeOf(ev.timestamp_ms, now)} ${cameWords(pops[0])}`, joined(named("Volume", volumeWords(ev.volume || null)), floatWords(sc?.float, ev.float_shares))],
      facts: [joined(named("Relative volume", times(ev.relative_volume_daily)), named("Gap", signed(ev.gap_pct))), floatWhy(sc?.float, ev.float_shares)],
      came: cameList(pops, now),
      ...newest(sc, ev),
      shut: cannotOpen(symbol),
      mark: String(ev.timestamp_ms),
    };
  });
}

/** The scanner's own rows in the full page's order. */
export function rankedRows(d: any, now: number): Row[] {
  const all: any[] = (d?.rows ?? []).filter((r: any) => typeof r?.symbol === "string");
  return [0, 1]
    .flatMap((t) => all.filter((r) => rowTier(r) === t))
    .map((r) => {
      const symbol = r.symbol.toUpperCase();
      const missing: string[] = (r.missing ?? []).map(String);
      return {
        symbol,
        stock: true,
        price: price(r.price),
        pct: signed(r.change_pct),
        tone: tone(r.change_pct),
        old: isDeadRow(r),
        tags: rowTags(symbol, { row: r }, now),
        line: [
          joined(r.print_at && timeOf(Date.parse(r.print_at), now), r.score?.shown && `Meets ${r.score.shown}`),
          joined(named("Volume", volumeWords(r.volume)), floatWords(r.float)),
        ],
        facts: [
          missing.length ? `Still needs: ${missing.join(", ")}` : "",
          joined(named("Relative volume", relvolText(r)), named("Gap", signed(r.gap_pct)), named("Spread", spreadWords(r.spread_usd, r.spread_pct))),
          relvolWhy(r) && `Relative volume ${relvolWhy(r)}`,
          floatWhy(r.float),
        ],
        came: [],
        ...newest(r),
        shut: cannotOpen(symbol),
        mark: "",
      };
    });
}

const quoteOld = (q: any, now: number): boolean => q?.stale === true && (q.source === "schwab" || !(now - Date.parse(q.read_at) <= PRICE_OLD_S * 1000));

const IBKR_PRICE = "IBKR price";
/** Schwab gave the list's prices but sent none for this one: IBKR's stands in. */
const standsIn = (q: any, schwab: boolean): boolean => schwab && finite(q?.shown) && q.source !== "schwab";

/** A watchlist's stocks, with what the scanner says of the ones it has. `schwab`: the list's prices are Schwab's. */
export function myRows(items: any[], quotes: Record<string, any>, d: any, now: number, schwab = false): Row[] {
  const seen = new Map(ofToday(d, now) ? perSymbol(d).map((r) => [r.latest.symbol.toUpperCase(), r]) : []);
  const offList = scannerNow(d, now) ? "Not on the scanner's list now: it gives no warnings for it." : "Whether the scanner warns about it is not known now.";
  return items.map((i) => {
    const symbol = String(i?.symbol ?? "").toUpperCase();
    const stock = TRADABLE.includes(i?.kind);
    const q = stock ? quotes[symbol] : null;
    const up = stock ? seen.get(symbol) : undefined;
    const pops = up?.pops ?? [];
    const sc = stock ? scannerRow(symbol, d, now) : null;
    const has = finite(q?.shown);
    const old = has && quoteOld(q, now);
    // A Schwab price keeps IBKR's read_at beside it: that is not its time.
    const at = finite(q?.trade_time) ? `Last trade ${timeOf(q.trade_time, now)}` : q?.read_at && q.source !== "schwab" ? `Read ${timeOf(Date.parse(q.read_at), now)}` : "";
    const tags = rowTags(symbol, { count: pops.length, row: sc ?? (pops.length ? null : undefined) }, now);
    if (standsIn(q, schwab)) tags.push({ text: IBKR_PRICE, kind: "dim", why: "Schwab sent no price for it." });
    if (old) tags.push({ text: "old price", why: at ? `${at}.` : "When it was read is not known." });
    if (has && q.state === "delayed") tags.push({ text: "delayed", why: String(q.words ?? "") });
    if (has && q.state === "not_said") tags.push({ text: "may be delayed", why: String(q.words ?? "") });
    return {
      symbol,
      stock,
      price: has ? price(q.shown) : "—",
      pct: !has ? "—" : signed(q.change_pct),
      tone: !has ? "" : tone(q.change_pct),
      old,
      tags,
      line: [
        !stock ? `No price here: ${KIND[i?.kind] ?? "not a stock or a fund"}` : has ? at : SYMBOL_RE.test(symbol) ? String(q?.words ?? "Not read yet") : "No price here: not a symbol the program can ask for",
        up ? `Came up ${timeOf(up.latest.timestamp_ms, now)}: ${cameWords(pops[0])}` : "",
      ],
      facts: [sc ? floatWords(sc.float) : "", stock && !sc && !pops.length ? offList : ""],
      came: cameList(pops, now),
      ...(sc || up ? newest(sc, up?.latest) : { news: null, noNews: "" }),
      shut: stock ? cannotOpen(symbol) : "Only stocks and funds open in the Trade tab.",
      mark: up ? String(up.latest.timestamp_ms) : "",
    };
  });
}
const KIND: Record<string, string> = { option: "an option", future: "a future" };

interface Mine {
  lists: any[];
  id: unknown;
  quotes: Record<string, any>;
  schwab: any;
  hod: any;
  hodProblem: string;
  at: number;
}

interface Shown {
  rows: Row[];
  /** When it was read, by the program's clock; null when that means nothing. */
  at: number;
  off?: boolean;
  says: [string, "info" | "warn"][];
  /** Why the scanner's warnings are missing or old here: said once. */
  lacks?: string;
  foot: string[];
}

const HIDDEN: [string, string][] = [
  ["collapsed_hidden", "crash bounce"],
  ["outside_price_hidden", "outside your price range"],
  ["stale_hidden", "with an old print, thin volume or a wide spread"],
  ["country_hidden", "by country"],
];

function shownMomentum(d: any, now: number): Shown {
  const rows = momentumRows(d, now);
  const off = d.on === false;
  const read = Date.parse(d.updated_at);
  const from = Number.isFinite(read) ? `; their warnings are from ${timeOf(read, now)}` : "";
  return {
    rows,
    at: off ? NaN : read,
    off,
    says: off ? (rows.length ? [[`These came up before it was switched off${from}.`, "info"]] : []) : rows.length ? [] : [[WAITING, "info"]],
    foot: rows.length ? ["One row per stock. The ×number is how many times it came up; tap the row to see each time. The price and % are from the time on the row."] : [],
  };
}

function shownRanked(d: any, now: number): Shown {
  if (!d.on) return { rows: [], at: NaN, off: true, says: [], foot: [] };
  const rows = rankedRows(d, now);
  const says: Shown["says"] = [];
  if (d.hours && !d.hours.inside) says.push([String(d.hours.words), "info"]);
  const empty = emptyWords(d);
  if (empty) says.push([empty, "info"]);
  if (!rows.length) says.push([String(d.words ?? "No rows yet."), "info"]);
  const hidden = HIDDEN.flatMap(([k, words]) => (d[k] > 0 ? [`${d[k]} ${words}`] : []));
  const left = (d.excluded_by_checklist ?? []).length;
  if (left) hidden.push(`${left} by your checklist`);
  return { rows, at: Date.parse(d.read_at), says, foot: hidden.length ? [`Hidden: ${hidden.join(", ")}.`] : [] };
}

const listOf = (m: Mine): any => m.lists.find((l) => l.id === m.id) ?? m.lists[0];

function shownMine(m: Mine, now: number): Shown {
  const l = listOf(m);
  const items: any[] = l?.items ?? [];
  const says: Shown["says"] = [];
  if (!l) says.push(["You have no watchlist yet.", "info"]);
  else if (!items.length) says.push(["This list is empty.", "info"]);
  const read = Date.parse(m.hod?.updated_at);
  const last = Number.isFinite(read) ? timeOf(read, now) : "";
  let lacks: string | undefined;
  if (m.hodProblem) lacks = `The scanner could not be read, so its warnings are not shown in My list: ${m.hodProblem}`;
  else if (m.hod?.on === false) lacks = `The scanner is off, so it gives no new warnings in My list.${last ? ` Those shown are from ${last}.` : ""}`;
  else if (!last) lacks = "The scanner has not read the market yet, so its warnings are not shown in My list.";
  // Its age when this was read: a phone that has not read since says so at the top, and is not the scanner's doing.
  else if (!scannerNow(m.hod, m.at)) lacks = `The scanner last read the market ${last}, so its warnings in My list can be out of date.`;
  // The program keeps a price a while: the oldest one on the rows is the age that counts.
  const reads = items
    .map((i) => (TRADABLE.includes(i?.kind) ? m.quotes[String(i.symbol).toUpperCase()] : null))
    .filter((q) => finite(q?.shown) && q.source !== "schwab" && !quoteOld(q, now))
    .map((q) => Date.parse(q.read_at))
    .filter(finite);
  const schwab = m.schwab?.source === "schwab";
  const rows = myRows(items, m.quotes, m.hod, now, schwab);
  const except = rows.some((r) => r.tags.some((t) => t.text === IBKR_PRICE)) ? `, except those marked ${IBKR_PRICE}` : "";
  const from = schwab ? `Prices from Schwab${except}; each can be a little older than the read time above.` : m.schwab ? `Prices from IBKR. ${m.schwab.problem ?? ""}`.trim() : "";
  return { rows, at: items.length ? Math.min(m.at, ...reads) : NaN, says, lacks, foot: from ? [from] : [] };
}

function kept(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}
function keep(key: string, v: string) {
  try {
    localStorage.setItem(key, v);
  } catch {
    /* a browser that keeps nothing starts afresh */
  }
}

interface Item {
  el: HTMLElement;
  btn: HTMLElement;
  acts: HTMLElement;
  row: Row;
  isOpen(): boolean;
  draw(r: Row): void;
  show(on: boolean): void;
}

export const scanView: PhoneView = (root, to) => {
  let done = false;
  let list: List = LISTS.find(([k]) => k === kept(LIST_KEY))?.[0] ?? "momentum";
  let raw: any = null;
  let problem = "";
  /** The program's clock less this phone's. */
  let skew = 0;
  let at = NaN;
  let seq = 0;
  let soon = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let tapTimer: ReturnType<typeof setTimeout> | undefined;
  let glideTimer: ReturnType<typeof setTimeout> | undefined;
  let finger = false;
  let gliding = false;
  let waiting = false;
  let open = "";
  let order: string[] = [];
  let marks = new Map<string, string>();
  let next: Row[] = [];
  const items = new Map<string, Item>();
  const now = () => Date.now() + skew;
  const live = new LiveRows();
  /** A gap told before My list was read: its first answer may be from before the gap. */
  let owed = false;
  const light = healthLight();
  const repaint = atMost(PAINT_MS, () => paint());

  const stamp = h("span", { class: "ph-gap ph-sm ph-dim scan-at" });
  const seg = h(
    "div",
    { class: "ph-seg", role: "group", "aria-label": "Which list" },
    ...LISTS.map(([k, name]) => h("button", { type: "button", "data-list": k, "aria-pressed": String(k === list), onclick: () => choose(k) }, name)),
  );
  const picker = h("select", { "aria-label": "Watchlist", class: "scan-pick", hidden: true, onchange: () => pickList(picker.value) }) as HTMLSelectElement;
  const says = h("div", { class: "scan-says", role: "status", hidden: true });
  const card = h("div", { class: "ph-card scan-list", hidden: true });
  const foot = h("div", { class: "ph-sm ph-dim scan-foot", hidden: true });
  const showNew = h("button", { type: "button", onclick: () => apply() });
  const newer = h("div", { class: "scan-new", hidden: true }, showNew);
  const head = h("div", { class: "ph-row scan-head" }, h("h1", {}, "Scan"), light.el, stamp);
  const halts = haltList(root);
  // Above the rows, as a row alone cannot say the halt list is old. One line whatever it says, so it moves no row.
  clear(root, head, h("div", { class: "ph-stack" }, seg, picker, says, halts.el, card, foot), newer);

  /** Draws only when the words changed, so a button in it stays the same button. */
  function redraw(el: HTMLElement, key: string, ...kids: (HTMLElement | null)[]) {
    el.hidden = !kids.some(Boolean);
    if (el.dataset.key === key) return;
    el.dataset.key = key;
    clear(el, ...kids);
  }

  function paintStamp() {
    const age = (now() - at) / 1000;
    const known = Number.isFinite(at);
    const late = age > AGE_SAYS_S || problem !== "";
    const text = problem ? (known ? `old, ${timeOf(at, now())}` : "not read") : known ? `read ${clock(iso(at), true)}${late ? ` · ${ageWords(age)}` : ""}` : "";
    if (stamp.textContent !== text) stamp.textContent = text;
    stamp.classList.toggle("is-late", late);
    stamp.classList.toggle("is-failed", problem !== "");
  }

  function make(symbol: string, first: Row): Item {
    const btn = h("button", { type: "button", class: "ph-li", "aria-expanded": "false", "data-s": symbol, onclick: () => toggle(symbol) });
    const body = h("div", { class: "scan-body" });
    const watch = askjButton(symbol, "big");
    const add = addButton(symbol, "big");
    const acts = h(
      "div",
      { class: "ph-acts scan-acts" },
      h("button", { type: "button", "data-a": "chart", onclick: () => to.trade(symbol) }, "Chart"),
      h("button", { type: "button", "data-a": "buy", onclick: () => to.trade(symbol, "buy") }, "Buy"),
      add,
      watch,
    );
    // Under the buttons: a halt read while the row is open moves neither.
    const halt = h("div", { class: "scan-halt" }, h("p", { class: "ph-sm ph-dim" }, "Halted: ", haltFact(symbol)), haltLine(symbol));
    const more = h("div", { class: "scan-more", hidden: true }, body, acts, halt);
    const halted = haltChip(symbol);
    const el = h("div", { class: "scan-item", "data-row": symbol }, btn, more);
    const top = (t: Tag) => t.kind === "count";
    const tag = (t: Tag) => h("span", { class: `ph-tag${t.kind ? ` is-${t.kind}` : " is-warn"}` }, t.text);
    const item: Item = {
      el,
      btn,
      acts,
      row: first,
      isOpen: () => !more.hidden,
      draw(r) {
        item.row = r;
        el.classList.toggle("is-old", r.old);
        halt.hidden = !r.stock;
        const warns = r.tags.filter((t) => !top(t));
        const line = r.line.filter(Boolean);
        redraw(
          btn,
          JSON.stringify([r.price, r.pct, r.tone, r.tags, line, r.stock]),
          h("span", { class: "ph-row scan-top" }, h("b", { class: "ph-sym" }, symbol), ...r.tags.filter(top).map(tag)),
          h("b", { class: "scan-px" }, r.price),
          h("b", { class: `scan-pct ${r.tone}` }, r.pct),
          ...line.map((w) => h("span", { class: "ph-sm ph-dim scan-line" }, w)),
          warns.length ? h("span", { class: "scan-warns" }, ...warns.map(tag)) : null,
        );
        // One chip for the row's life, put back only when the row was drawn anew.
        if (r.stock && !btn.contains(halted)) btn.querySelector(".ph-sym")!.after(halted);
        if (!more.hidden) item.show(true);
      },
      show(on) {
        more.hidden = !on;
        btn.setAttribute("aria-expanded", String(on));
        if (!on) return;
        askjAbout(watch, symbol);
        addAbout(add, symbol);
        const r = item.row;
        const left = r.came.length - POPS_MAX;
        acts.hidden = r.shut !== "";
        redraw(
          body,
          JSON.stringify([r.facts, r.came, r.news, r.noNews, r.tags, r.shut]),
          ...r.tags.filter((t) => t.why).map((t) => h("p", { class: "ph-sm scan-why" }, h("b", {}, t.text), ` ${t.why}`)),
          ...r.facts.filter(Boolean).map((f) => h("p", { class: "ph-sm ph-dim" }, f)),
          ...r.came.slice(0, POPS_MAX).map((c) => h("div", { class: "scan-ev" }, h("span", { class: "ph-dim" }, c.at), h("span", {}, c.words), h("b", {}, c.price))),
          left > 0 ? h("p", { class: "ph-sm ph-dim" }, `and ${left} more`) : null,
          r.news ? h("p", { class: "scan-news" }, r.news.headline, h("span", { class: "ph-sm ph-dim" }, r.news.from)) : r.noNews ? h("p", { class: "ph-sm ph-dim" }, r.noNews) : null,
          r.shut ? h("p", { class: "ph-sm ph-dim" }, r.shut) : null,
        );
      },
    };
    halt.append(haltLinesFor(symbol, () => (item.row.old ? null : Number(item.row.price.replace(/[$,]/g, "")) || null)));
    return item;
  }

  function toggle(symbol: string) {
    const btn = items.get(symbol)?.btn;
    if (!btn) return;
    const was = btn.getBoundingClientRect().top;
    open = open === symbol ? "" : symbol;
    for (const [s, i] of items) i.show(s === open);
    // An open row above it closed: the tapped row stays where it was tapped.
    const moved = btn.getBoundingClientRect().top - was;
    if (moved) root.scrollTop += moved;
  }

  /** Puts the rows in their new order, the open one still open. */
  function apply() {
    order = next.map((r) => r.symbol);
    marks = new Map(next.map((r) => [r.symbol, r.mark]));
    root.scrollTop = 0;
    place(next);
  }

  function place(all: Row[]) {
    const has = new Map(all.map((r) => [r.symbol, r]));
    const rows = [...has.values()];
    next = rows;
    // The order moves only while the reader is at the top with nothing open.
    if (!order.length || (!open && root.scrollTop <= 4)) {
      order = [...has.keys()];
      marks = new Map(rows.map((r) => [r.symbol, r.mark]));
    }
    if (!order.includes(open)) open = "";
    for (const [s, i] of items) {
      if (order.includes(s)) continue;
      i.el.remove();
      items.delete(s);
    }
    let spot = card.firstElementChild;
    for (const s of order) {
      const r = has.get(s);
      let i = items.get(s);
      if (!i) {
        i = make(s, r!);
        items.set(s, i);
      }
      if (r) i.draw(r);
      else if (!i.row.tags.some((t) => t.text === "left the list"))
        i.draw({ ...i.row, old: true, tags: [...i.row.tags, { text: "left the list", kind: "dim", why: "These are its last numbers here, not new ones." }] });
      if (i.isOpen() !== (s === open)) i.show(s === open);
      if (i.el === spot) spot = spot.nextElementSibling;
      else card.insertBefore(i.el, spot);
    }
    card.hidden = !order.length;
    const fresh = rows.filter((r) => marks.get(r.symbol) !== r.mark).length;
    newer.hidden = !fresh && order.every((s) => has.has(s));
    const text = fresh ? `${fresh} new · Show` : "List changed · Show";
    if (showNew.textContent !== text) showNew.textContent = text;
  }

  /** Where the reader is: the open row's buttons when in sight, else the first row in sight. Gives what puts it back there. */
  function holdPlace(): (() => void) | null {
    if (!open && root.scrollTop <= 4) return null;
    const [top, bottom] = [head.getBoundingClientRect().bottom, root.getBoundingClientRect().bottom];
    const inSight = (el: HTMLElement | undefined): boolean => {
      const b = el?.getBoundingClientRect();
      return !!b && b.height > 0 && b.bottom > top && b.top < bottom;
    };
    const spot = [items.get(open)?.acts, ...order.map((s) => items.get(s)?.btn)].find(inSight);
    if (!spot) return null;
    const was = spot.getBoundingClientRect().top;
    return () => {
      const moved = spot.isConnected ? spot.getBoundingClientRect().top - was : 0;
      if (moved) root.scrollTop += moved;
    };
  }

  function paint() {
    if (done) return;
    if (finger || gliding) {
      waiting = true;
      return;
    }
    waiting = false;
    const s: Shown | null = !raw ? null : list === "momentum" ? shownMomentum(raw, now()) : list === "ranked" ? shownRanked(raw, now()) : shownMine(raw, now());
    const putBack = holdPlace();
    at = s ? s.at : NaN;
    paintStamp();
    const cut = (s?.rows.length ?? 0) - ROWS_MAX;
    const lines: Shown["says"] = [...(s?.says ?? [])];
    if (!s) lines.push(problem ? [`Could not read it: ${problem}. Trying again.`, "warn"] : ["Reading…", "info"]);
    else if (problem) say("phone.scan-old", `Could not read the scan list just now: ${problem}. What it shows is from ${Number.isFinite(at) ? timeOf(at, now()) : "before"}.`);
    if (s?.lacks) say("phone.scan-warnings", s.lacks);
    redraw(
      says,
      JSON.stringify([s?.off, lines]),
      s?.off ? h("div", { class: "ph-row" }, h("b", { class: "scan-off" }, OFF_WORDS), h("button", { type: "button", class: "ph-gap", onclick: () => to.go("/setup?tab=news") }, "Setup")) : null,
      ...lines.map(([w, k]) => note(w, k)),
    );
    const under = [...(s?.foot ?? []), ...(cut > 0 ? [`The first ${ROWS_MAX} are shown; ${cut} more are not.`] : [])];
    redraw(foot, under.join("\n"), ...under.map((w) => h("p", {}, w)));
    paintPicker();
    place((s?.rows ?? []).slice(0, ROWS_MAX));
    putBack?.();
  }

  function paintPicker() {
    const lists: any[] = list === "mine" ? raw?.lists ?? [] : [];
    picker.hidden = lists.length < 2;
    const key = JSON.stringify(lists.map((l) => [l.id, l.name]));
    if (picker.dataset.key !== key) {
      picker.dataset.key = key;
      clear(picker, ...lists.map((l) => h("option", { value: String(l.id) }, String(l.name))));
    }
    if (lists.length) picker.value = String(listOf(raw).id);
  }

  function choose(k: List) {
    if (k === list) return;
    list = k;
    keep(LIST_KEY, k);
    for (const b of seg.children) b.setAttribute("aria-pressed", String((b as HTMLElement).dataset.list === k));
    raw = null;
    afresh();
  }
  function pickList(id: string) {
    keep(WATCH_KEY, id);
    raw = null;
    afresh();
  }
  /** Another list: nothing of the last one stays, then a read at once. */
  function afresh() {
    problem = "";
    open = "";
    order = [];
    soon = 0;
    owed = false;
    root.scrollTop = 0;
    finger = gliding = false;
    void read();
    paint();
  }

  const heard = (r: Reply) => {
    if (finite(r.serverNow) && finite(r.receivedDevice)) skew = r.serverNow - r.receivedDevice;
  };

  async function readMine(late: () => boolean): Promise<{ problem?: string; raw?: Mine }> {
    const l = await getWithin("/api/watchlists", WAIT_MS);
    const bad = errorOf(l);
    if (bad || late()) return { problem: bad ?? "" };
    const lists: any[] = inOrder(l.data?.lists ?? []);
    const wanted = kept(WATCH_KEY);
    const mine = lists.find((x) => String(x.id) === wanted) ?? lists[0];
    const ask = [...new Set<string>((mine?.items ?? []).filter((i: any) => TRADABLE.includes(i.kind)).map((i: any) => String(i.symbol).toUpperCase()))].filter((s) => SYMBOL_RE.test(s)).slice(0, QUOTES_MAX);
    const [q, d] = await Promise.all([ask.length ? getWithin(`/api/quotes?symbols=${encodeURIComponent(ask.join(","))}`, WAIT_MS) : null, getWithin(HOD, WAIT_MS)]);
    const qBad = q && errorOf(q);
    if (qBad) return { problem: qBad };
    heard(q ?? l);
    const hodProblem = errorOf(d) ?? "";
    if (!hodProblem) hearLight(d.data);
    return { raw: { lists, id: mine?.id, quotes: q?.data?.quotes ?? {}, schwab: q?.data?.schwab ?? null, hod: hodProblem ? null : d.data, hodProblem, at: Date.now() + skew } };
  }

  async function read() {
    clearTimeout(timer);
    const mine = ++seq;
    const late = () => done || mine !== seq;
    let got: { problem?: string; raw?: any };
    if (list === "mine") got = await readMine(late);
    else {
      const r = await getWithin(list === "momentum" ? HOD : "/api/scanner?sort=auto", WAIT_MS);
      const bad = errorOf(r) ?? (r.data && typeof r.data === "object" ? null : "the answer was empty");
      if (!late() && !bad) {
        heard(r);
        hearLight(r.data);
      }
      got = bad ? { problem: bad } : { raw: r.data };
    }
    if (late()) return;
    let missed = false;
    if (list === "momentum" && got.raw) missed = live.land(got.raw);
    if (list === "mine" && got.raw?.hod) missed = landHod(got.raw);
    problem = got.problem ?? "";
    if (got.raw) {
      // A new day clears the scanner's times: the old day's rows go at once.
      if (raw && list === "momentum" && raw.day !== got.raw.day) {
        open = "";
        order = [];
      }
      raw = got.raw;
    }
    paint();
    plan();
    if (missed || owed) catchUp();
  }

  /** The alerts of My list. An answer older than the ones shown is put aside. */
  function landHod(got: Mine): boolean {
    const was = (raw as Mine | null)?.hod;
    if (was && was.run === got.hod.run && was.seq > got.hod.seq) got.hod = was;
    return live.land(got.hod);
  }

  /** Reads what a gap may have missed: for My list the alerts only, not the broker's prices. */
  function catchUp() {
    if (list === "momentum") void read();
    if (list !== "mine") return;
    owed = !raw;
    if (raw) void readHod();
  }
  async function readHod() {
    const d = await getWithin(HOD, WAIT_MS);
    if (done || list !== "mine" || !raw || errorOf(d)) return;
    hearLight(d.data);
    const got: Mine = { ...raw, hod: d.data, hodProblem: "" };
    const missed = landHod(got);
    raw = got;
    paint();
    if (missed) catchUp();
  }

  const offLive = onScannerLive((said) => {
    if (said.kept || document.hidden || list === "ranked") return;
    const missed = said.missed || live.take(list === "momentum" ? raw : raw?.hod, said);
    if (said.alert && raw) repaint.ask();
    if (missed) catchUp();
  });

  function plan() {
    clearTimeout(timer);
    if (done || document.hidden) return;
    const reading = list === "mine" && Object.values((raw as Mine | null)?.quotes ?? {}).some((q) => q?.state === "reading" || (q?.stale === true && q.source !== "schwab"));
    soon = reading ? soon + 1 : 0;
    timer = setTimeout(() => void read(), list !== "mine" ? REFRESH_MS : reading && soon <= SOON_TRIES ? SOON_MS : MINE_MS);
  }

  const down = () => {
    clearTimeout(tapTimer);
    finger = true;
  };
  const up = () => {
    clearTimeout(tapTimer);
    tapTimer = setTimeout(() => {
      finger = false;
      if (waiting) paint();
    }, TAP_MS);
  };
  const onTouchEnd = (e: Event) => {
    if (!((e as TouchEvent).touches?.length > 0)) up();
  };
  // A page still gliding is not redrawn: setting its place would stop it dead.
  const onScroll = () => {
    clearTimeout(glideTimer);
    gliding = true;
    glideTimer = setTimeout(() => {
      gliding = false;
      if (waiting) paint();
    }, TAP_MS);
  };
  const onMouse = (e: Event) => {
    if ((e as PointerEvent).pointerType === "mouse") (e.type === "pointerdown" ? down : up)();
  };
  const onVisible = () => {
    clearTimeout(tapTimer);
    clearTimeout(glideTimer);
    finger = gliding = false;
    if (document.hidden) clearTimeout(timer);
    else void read();
  };
  const passive = { passive: true };
  root.addEventListener("touchstart", down, passive);
  // On the window: with two fingers down, the last one can lift outside the list.
  window.addEventListener("touchend", onTouchEnd, passive);
  window.addEventListener("touchcancel", onTouchEnd, passive);
  root.addEventListener("scroll", onScroll, passive);
  root.addEventListener("pointerdown", onMouse);
  window.addEventListener("pointerup", onMouse);
  document.addEventListener("visibilitychange", onVisible);
  const ticking = setInterval(() => {
    if (!document.hidden) paintStamp();
  }, 1000);

  paint();
  if (!document.hidden) void read();

  return () => {
    done = true;
    halts.dispose();
    offLive();
    light.stop();
    repaint.stop();
    clearTimeout(timer);
    clearTimeout(tapTimer);
    clearTimeout(glideTimer);
    clearInterval(ticking);
    root.removeEventListener("touchstart", down);
    window.removeEventListener("touchend", onTouchEnd);
    window.removeEventListener("touchcancel", onTouchEnd);
    root.removeEventListener("scroll", onScroll);
    root.removeEventListener("pointerdown", onMouse);
    window.removeEventListener("pointerup", onMouse);
    document.removeEventListener("visibilitychange", onVisible);
  };
};
