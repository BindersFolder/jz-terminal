import { clock } from "../fmt";
import type { ScannerSaid } from "../newsstream";
import { say } from "../notices";
import { clear, h, hint } from "../ui";

/** As many as the server keeps. */
const ROWS_MAX = 1000;
/** Live rows kept in case a read that left before them lands after them. */
const RECENT_MAX = 200;

/** Puts a live row on top of the scanner's answer, in place of its burst's last one. */
function put(d: any, m: ScannerSaid) {
  if (m.alert) {
    const row = m.alert;
    d.alerts = [row, ...(d.alerts ?? []).filter((a: any) => a.group_id !== row.group_id)].slice(0, ROWS_MAX);
    if (m.jz) d.jz_by_symbol = { ...d.jz_by_symbol, [row.latest.symbol]: m.jz };
    if (d.stats) d.stats.alert_rows = d.alerts.length;
  } else if (m.reversal) {
    const row = m.reversal;
    d.reversals = [row, ...(d.reversals ?? []).filter((a: any) => a.group_id !== row.group_id)].slice(0, ROWS_MAX);
    if (m.jz) d.jz_by_symbol = { ...d.jz_by_symbol, [row.latest.symbol]: m.jz };
    if (d.stats) d.stats.reversal_rows = d.reversals.length;
  }
  d.seq = m.seq;
}

/** Joins the rows that come live with the whole list as it is read, by each row's place in the server's run. */
export class LiveRows {
  private run: unknown;
  private seq = 0;
  private recent: ScannerSaid[] = [];

  /** Takes a row that came live into `d`. True when one before it was missed: the list must be read again. */
  take(d: any, m: ScannerSaid): boolean {
    if (!m.alert && !m.reversal) return false;
    const seq = m.seq ?? 0;
    const same = m.run === this.run;
    if (same && seq <= this.seq) return false;
    const missed = !same || seq !== this.seq + 1;
    this.run = m.run;
    this.seq = seq;
    this.recent = [...this.recent, m].slice(-RECENT_MAX);
    if (d && d.run === m.run) put(d, m);
    return missed;
  }

  /** The whole list as just read, with the rows that came live since it left. True when it must be read again. */
  land(d: any): boolean {
    this.recent = this.recent.filter((m) => m.run === d?.run && (m.seq ?? 0) > (d.seq ?? 0));
    let missed = false;
    for (const m of this.recent) {
      missed ||= m.seq !== (d.seq ?? 0) + 1;
      put(d, m);
    }
    this.run = d?.run;
    this.seq = d?.seq ?? 0;
    return missed;
  }
}

/** New alerts closer together than this ring once. */
export const CHIME_MS = 3000;

/** Runs at once, then no more than once in `ms` however often it is asked; the last ask is never dropped. */
export function atMost(ms: number, run: () => void) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let last = -Infinity;
  const go = () => {
    timer = undefined;
    last = Date.now();
    run();
  };
  return {
    ask() {
      if (timer !== undefined) return;
      const wait = Math.min(ms, last + ms - Date.now());
      if (wait > 0) timer = setTimeout(go, wait);
      else go();
    },
    stop() {
      clearTimeout(timer);
      timer = undefined;
    },
  };
}

/** True when a list holds an alert newer than any seen before. The first list heard is not news. */
export function newAlerts() {
  let seen = false;
  let run: unknown;
  let newest = 0;
  return (d: any): boolean => {
    const top = Math.max(0, ...(d?.alerts ?? []).map((a: any) => Number(a.latest?.id ?? a.group_id ?? 0)));
    const isNew = seen && top > (d?.run === run ? newest : 0);
    newest = d?.run === run ? Math.max(newest, top) : top;
    run = d?.run;
    seen = true;
    return isNew;
  };
}

/** The server's word on its prices, all in ms by its own clock. */
export interface ScannerLight {
  now: number;
  on: boolean;
  open: boolean;
  /** When today's first trades could come. */
  opened_at: number | null;
  /** When the program began. */
  started_at?: number | null;
  /** When the market next opens or closes. */
  turns_at: number | null;
  /** The newest price's own time. */
  data_at: number | null;
  /** When the scanner last read a price for its list. */
  read_at: number | null;
  /** When a list of movers last answered; null until one is asked. */
  movers_at?: number | null;
  slow_s: number;
  lost_s: number;
  read_late_s: number;
  movers_late_s?: number;
  /** What the program found wrong with the scanner's own numbers. */
  faults?: { tone: "warn" | "bad"; words: string }[];
}

export interface LightSays {
  tone: "good" | "warn" | "bad" | "off";
  short: string;
  words: string;
}

const says = (tone: LightSays["tone"], short: string, words: string): LightSays => ({ tone, short, words });

function ago(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  const [n, unit] = s < 90 ? [s, "second"] : s < 5400 ? [Math.round(s / 60), "minute"] : [Math.round(s / 3600), "hour"];
  return `${n} ${unit}${n === 1 ? "" : "s"}`;
}

/** What the light says at `now`, a time by the server's clock. */
export function lightSays(l: ScannerLight, now: number): LightSays {
  if (!l.on) return says("off", "Off", "Scanner off");
  const turned = l.turns_at !== null && now >= l.turns_at;
  if (l.open === turned) return says("off", "Closed", "Market closed");
  const opened = (turned ? l.turns_at : l.opened_at) ?? 0;
  const last = l.data_at !== null && l.data_at >= opened ? l.data_at : null;
  const since = last ?? Math.max(opened, l.started_at ?? 0);
  const age = now - since;
  if (age > l.lost_s * 1000) return says("bad", "No data", `No data since ${clock(new Date(since).toISOString())}`);
  const fault = l.faults?.find((f) => f.tone === "bad") ?? l.faults?.[0];
  if (fault?.tone === "bad") return says("bad", "No data", fault.words);
  if (last === null) return says("warn", "Waiting", "Waiting for the first price");
  if (age > l.slow_s * 1000) return says("warn", "Slow", `Slow: last price ${ago(age)} ago`);
  if (l.read_at !== null && now - l.read_at > l.read_late_s * 1000) return says("warn", "Slow", `Slow: last full read ${ago(now - l.read_at)} ago`);
  const movers = l.movers_at ? now - Math.max(l.movers_at, opened) : 0;
  if (movers > (l.movers_late_s ?? Infinity) * 1000) return says("warn", "Slow", `Slow: the top movers lists last answered ${ago(movers)} ago`);
  if (fault) return says("warn", "Check", fault.words);
  return says("good", "Live", `Live, ${ago(age)} behind`);
}

/** The last word heard, whichever list it came with, and the server's clock less this one's. */
let heard: { light: ScannerLight; skew: number } | null = null;
const painters = new Set<(fresh: boolean) => void>();

/** Takes the light from any scanner answer. */
export function hearLight(d: any) {
  if (!d?.light) return;
  heard = { light: d.light, skew: d.light.now - Date.now() };
  painters.forEach((p) => p(true));
}

export function forgetLight() {
  heard = null;
}

/** After a sleep or a hidden page the last word is old: the next answer gets this long before the light says so. */
const WAKE_MS = 3000;

/** The light in a scanner header. It keeps the age itself, so it turns when nothing more is heard. */
export function healthLight() {
  const wrap = hint("", "the scanner's data");
  wrap.classList.add("scan-light");
  const btn = wrap.querySelector(".hint-btn") as HTMLElement;
  const tip = wrap.querySelector(".hint-tip") as HTMLElement;
  const word = h("span", {});
  clear(btn, h("span", { class: "scan-dot", "aria-hidden": "true" }), word);
  let still: LightSays | null = null;
  let failed: LightSays | null = null;
  let last = Date.now();
  let quiet = 0;
  const paint = (fresh: boolean) => {
    const t = Date.now();
    if (!fresh && document.hidden) return;
    if (!fresh && t - last > WAKE_MS) quiet = t + WAKE_MS;
    last = t;
    if (!fresh && t < quiet) return;
    quiet = 0;
    const s = still ?? failed ?? (heard ? lightSays(heard.light, t + heard.skew) : says("off", "…", "Not read yet"));
    if (wrap.dataset.tone !== s.tone) wrap.dataset.tone = s.tone;
    if (word.textContent !== s.short) word.textContent = s.short;
    if (s.short === "Slow") say("scanner.slow", `The scanner's data is slow. ${s.words}.`, { still: () => word.textContent === "Slow" });
    if (tip.textContent === s.words) return;
    tip.textContent = s.words;
    btn.setAttribute("aria-label", `Scanner data: ${s.words}`);
  };
  const timer = setInterval(() => paint(false), 1000);
  painters.add(paint);
  paint(true);
  return {
    el: wrap,
    /** While what is shown is not live, says so; null goes back to the data. */
    hold(s: { short: string; words: string } | null) {
      still = s && says("off", s.short, s.words);
      paint(true);
    },
    /** Red while the list itself cannot be read; null once it can. */
    fail(words: string | null) {
      failed = words ? says("bad", "Not read", words) : null;
      paint(true);
    },
    stop() {
      clearInterval(timer);
      painters.delete(paint);
    },
  };
}
