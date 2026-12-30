import { h, hint, note } from "./ui";
import { isOpen, ofBroker, readPreset, within, type ExitBroker, type ExitMode, type ExitPlan, type ExitRow, type Got, type SentRow, type StopKind, type TargetKind } from "./exitapi";

/** Said on window when the usual setup is saved: tickets open here read it again. */
export const EXIT_PRESET_EVENT = "jz:exit-preset";
export const EXIT_READING = "Reading your usual stop: preview again in a moment.";
export const EXIT_UNREAD = "Your usual stop could not be read: this buy has no stop or target.";
export const EXITS_OFF_LINE = "Stops for real money are off.";
export const EXIT_PLANNED = "Planned only: nothing will sell for you.";
/** Beside the rules a browser keeps: they fill a ticket, and only while it is open. */
export const BROWSER_ONLY = "This browser only. Fills a ticket, never sells.";
/** Behind each ? beside a stop. */
export const EXIT_HELP =
  "Your server watches the price and sends the sale: after hours too, and overnight while it can read a fresh price. If your server or its internet is down, nothing sells. Percent and dollars count from your average fill. Taking it off here changes this ticket only.";

const PRESET_WAIT_MS = 4000;
const AGAIN_MS = 15_000;

const isObj = (x: unknown): x is Record<string, any> => !!x && typeof x === "object" && !Array.isArray(x);
const pos = (x: unknown): number | null => {
  const v = typeof x === "string" && x.trim() ? Number(x) : NaN;
  return v > 0 && Number.isFinite(v) ? v : null;
};
export const usd = (v: number) => `$${v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: v < 1 ? 4 : 2 })}`;
export const pxText = (v: number) => (v >= 1 ? v.toFixed(2) : v.toFixed(4));

/**
 * Prices worked out as the server does (`engine::exits::prices`), so a ticket never says a cent the
 * server will not use: in billionths, and the stop, the target and the floor each rounded down to a
 * price the stock trades in, the floor from the stop already rounded.
 */
const ONE = 1_000_000_000n;
const HUNDRED = 100n * ONE;
const units = (v: number) => BigInt(Math.round(v * 1e9));
const tick = (n: bigint) => (n >= ONE ? ONE / 100n : ONE / 10_000n);
const down = (n: bigint) => n - (n % tick(n));
const plain = (n: bigint) => Number(n) / 1e9;
function legPrice(kind: string, value: number, from: number, up: 1 | -1): number | null {
  const [v, f] = [units(value), units(from)];
  const by = up === 1 ? v : -v;
  const at = kind.endsWith("pct") ? (f * (HUNDRED + by)) / HUNDRED : f + by;
  if (at <= 0n || down(at) <= 0n) return null;
  // A target that would round onto the fill is one step over it.
  return plain(up === 1 && down(at) <= f ? down(f) + tick(f) : down(at));
}
function floorOf(stop: number, pct: number): number {
  const at = down((units(stop) * BigInt(100 - pct)) / 100n);
  return plain(at > ONE / 10_000n ? at : ONE / 10_000n);
}

/** The server's rows in a read of this broker's ticket; one with no id, stock or state is not a row. */
export function exitsOf(view: any, broker: ExitBroker): ExitRow[] {
  const rows: unknown[] = Array.isArray(view?.exits) ? view.exits : [];
  return rows.filter((r): r is SentRow & Record<string, any> => isObj(r) && Number.isSafeInteger(r.id) && Number.isSafeInteger(r.version) && typeof r.symbol === "string" && typeof r.status === "string").map((r) => ofBroker(r, broker));
}

/** Said where the server left its stops out of a read because it could not read them. */
export const EXITS_UNREAD = "Stops not read now";
/**
 * The rows of a ticket's reads. A read that leaves them out says nothing of them: the last ones of that
 * account stay, the very same rows, so what ages them goes on ageing, and `unread` says so.
 * With `account`, at a broker whose login has several: another account's rows are left to that account. One
 * that names none, or one the login does not list, stays: a stop is never dropped without a word.
 */
export function exitReads(): (view: any, broker: ExitBroker, account?: string | null) => { rows: ExitRow[]; unread: boolean } {
  let last: { view: any; broker: ExitBroker; key: string; rows: ExitRow[]; unread: boolean } | null = null;
  const listedOnce = new Set<string>();
  const read = (view: any, broker: ExitBroker) => {
    if (last && last.view === view && last.broker === broker) return last;
    const was = last?.broker === broker ? last : null;
    const key = String(view?.account?.key || view?.account?.account_id || was?.key || "");
    const listed = Array.isArray(view?.exits);
    const kept = view && was && (!was.key || was.key === key) ? was.rows : [];
    // Those of earlier reads too: a login that has lapsed lists none.
    if (Array.isArray(view?.accounts)) for (const a of view.accounts) if (a?.account_id) listedOnce.add(String(a.account_id));
    last = { view, broker, key: view ? key : "", rows: listed ? exitsOf(view, broker) : kept, unread: !!view && !listed };
    return last;
  };
  return (view, broker, account) => {
    const { rows, unread } = read(view, broker);
    return { rows: account ? rows.filter((r) => r.account === account || !r.account || !listedOnce.has(r.account)) : rows, unread };
  };
}

/** BRK.B however it is written, and never one stock for another. */
export const sameStock = (a: string, b: string) => {
  const name = (s: string) => s.trim().toUpperCase().replace(/[\s/-]+/g, ".");
  return name(a) !== "" && name(a) === name(b);
};

/** The one open row of a stock in an account: there is never a second. */
export const openRow = (rows: ExitRow[], mode: ExitMode, symbol: string): ExitRow | null => rows.find((r) => r.mode === mode && sameStock(r.symbol, symbol) && isOpen(r)) ?? null;

/** What a row's plan is now, as a ticket would ask for it. */
export function planOf(r: ExitRow): ExitPlan | null {
  if (!r.stop && !r.target) return null;
  return {
    stop: r.stop ? { kind: r.stop.kind, value: r.stop.value } : null,
    target: r.target ? { kind: r.target.kind, value: r.target.value } : null,
    sale: r.sale === "no_lower" ? "no_lower" : "market",
    no_lower: r.sale === "no_lower" ? r.no_lower : null,
    floor_pct: floorPct(r),
  };
}

const FLOOR_PCT = 10;
/** The row's own percent; from a server that does not send it, the one its floor was worked out with. */
function floorPct(r: ExitRow): number {
  if (typeof r.floor_pct === "number" && Number.isInteger(r.floor_pct) && r.floor_pct >= 1 && r.floor_pct <= 50) return r.floor_pct;
  const [floor, stop] = [pos(r.floor), pos(r.stop?.price)];
  if (!floor || !stop) return FLOOR_PCT;
  const off = (pct: number) => Math.abs(floorOf(stop, pct) - floor);
  // On a stock of a few cents more than one gives that floor: the default where it does, else the nearest.
  return Array.from({ length: 50 }, (_, i) => i + 1).reduce((a, b) => (off(b) < off(a) ? b : a), FLOOR_PCT);
}

const STOP_WORD: Record<StopKind, (v: string) => string> = {
  pct: (v) => `Stop ${v}%`,
  dollars: (v) => `Stop $${v}`,
  price: (v) => `Stop at ${v}`,
  trail_pct: (v) => `Trail ${v}%`,
  trail_dollars: (v) => `Trail $${v}`,
};
const TARGET_WORD: Record<TargetKind, (v: string) => string> = { pct: (v) => `Target ${v}%`, dollars: (v) => `Target $${v}`, price: (v) => `Target at ${v}` };
export const stopWord = (s: ExitPlan["stop"]) => (s ? (STOP_WORD[s.kind]?.(s.value) ?? `Stop ${s.value}`) : "No stop");
export const targetWord = (t: ExitPlan["target"]) => (t ? (TARGET_WORD[t.kind]?.(t.value) ?? `Target ${t.value}`) : "No target");
export const planWords = (p: ExitPlan | null) => (p ? `${stopWord(p.stop)}, ${targetWord(p.target).toLowerCase()}` : "No stop or target");

/** Where a plan comes to from a price: what the ticket can say before the fill is known. */
export function aboutOf(p: ExitPlan, from: number | null): { stop: number | null; target: number | null; floor: number | null } {
  const at = (x: { kind: string; value: string } | null, up: 1 | -1): number | null => {
    const v = pos(x?.value);
    if (!x || v === null) return null;
    if (x.kind === "price") return v;
    return from === null ? null : legPrice(x.kind, v, from, up);
  };
  const stop = at(p.stop, -1);
  return { stop, target: at(p.target, 1), floor: stop === null || p.sale === "no_lower" ? null : floorOf(stop, p.floor_pct) };
}

/** A plan in dollars, one sentence a part. */
export function planSums(p: ExitPlan, from: number | null, qty: number | null): string {
  const a = aboutOf(p, from);
  const said: string[] = [];
  const on = (diff: number, word: string) => (from !== null && qty !== null && qty > 0 && diff > 0 ? `, about ${usd(diff * qty)} ${word} on ${qty} shares` : "");
  if (p.stop) said.push(a.stop === null ? `${stopWord(p.stop)}, counted from your fill.` : `Stop about ${usd(a.stop)}${on((from ?? 0) - a.stop, "lost")}.`);
  if (p.target) said.push(a.target === null ? `${targetWord(p.target)}, counted from your fill.` : `Target about ${usd(a.target)}${on(a.target - (from ?? 0), "made")}.`);
  if (p.stop) said.push(p.sale === "no_lower" ? `Sells no lower than ${usd(Number(p.no_lower))}, so it may not sell.` : a.floor === null ? `After hours: no lower than ${p.floor_pct}% under the stop.` : `After hours: no lower than about ${usd(a.floor)}.`);
  return said.join(" ");
}

const copy = (p: ExitPlan): ExitPlan => ({ stop: p.stop && { ...p.stop }, target: p.target && { ...p.target }, sale: p.sale, no_lower: p.no_lower, floor_pct: p.floor_pct });

/** A number over zero as the server reads one, from what was typed. */
export function decimal(text: string): string | null {
  const t = text.trim().replace(/^\$/, "").replace(/%$/, "").trim();
  if (!/^(\d{1,7}(\.\d{0,4})?|\.\d{1,4})$/.test(t) || !(Number(t) > 0)) return null;
  return (t.startsWith(".") ? `0${t}` : t).replace(/\.$/, "");
}

const STOPS: [StopKind | "", string][] = [["", "No stop"], ["pct", "%"], ["dollars", "$"], ["price", "At a price"], ["trail_pct", "Trailing %"], ["trail_dollars", "Trailing $"]];
const TARGETS: [TargetKind | "", string][] = [["", "No target"], ["pct", "%"], ["dollars", "$"], ["price", "At a price"]];

/** A value kept in meaning when its kind changes: 2% of 10.00 is $0.20 is 9.80. Empty when there is no price to count from. */
function turned(value: string, was: string, now: string, from: number | null, up: 1 | -1): string {
  const flat = (k: string) => k.replace("trail_", "");
  if (flat(was) === flat(now)) return value;
  const v = pos(value);
  if (v === null || !was || !now || from === null) return "";
  // Between a percent and dollars the exact distance is kept: both are rounded by the server alike.
  const off = flat(was) === "price" ? up * (v - from) : flat(was) === "pct" ? (from * v) / 100 : v;
  const px = flat(now) === "price" ? legPrice(was, v, from, up) : from + up * off;
  if (px === null || !(px > 0) || !(off > 0)) return "";
  const out = flat(now) === "price" ? pxText(px) : flat(now) === "pct" ? String(Number(((off / from) * 100).toFixed(2))) : off < 1 ? pxText(off) : off.toFixed(4).replace(/(\.\d\d)0+$/, "$1");
  return Number(out) > 0 ? out : "";
}

export interface PlanEditor {
  el: HTMLElement;
  read(): { plan: ExitPlan | null; why: string | null };
  set(p: ExitPlan | null): void;
  focus(): void;
}

/** The fields of a stop and a target. prices: on one stock; the usual setup is for every stock, so it takes none. */
export function planEditor(o: { prices: boolean; from?: () => number | null; onChange: () => void }): PlanEditor {
  const opts = <K extends string>(list: [K | "", string][]) => list.filter(([k]) => o.prices || k !== "price").map(([k, w]) => h("option", { value: k }, w));
  const text = (name: string) => h("input", { inputmode: "decimal", autocomplete: "off", "aria-label": name }) as HTMLInputElement;
  const stopKind = h("select", { "aria-label": "Stop kind" }, ...opts(STOPS)) as HTMLSelectElement;
  const stopVal = text("Stop value");
  const targetKind = h("select", { "aria-label": "Target kind" }, ...opts(TARGETS)) as HTMLSelectElement;
  const targetVal = text("Target value");
  const sale = h("select", { "aria-label": "Stop sells" }, h("option", { value: "market" }, "At market"), h("option", { value: "no_lower" }, "No lower than")) as HTMLSelectElement;
  const lower = text("No lower than");
  const floor = text("After hours, percent under the stop");
  const saleRow = h("label", { class: "xe-row" }, h("span", {}, "Sells"), sale, lower);
  const floorRow = h("label", { class: "xe-row" }, h("span", {}, "After hours"), h("span", { class: "xe-floor" }, "up to ", floor, " % under stop"));
  const el = h(
    "div",
    { class: "xe" },
    h("div", { class: "xe-row" }, h("span", {}, "Stop"), stopKind, stopVal),
    h("div", { class: "xe-row" }, h("span", {}, "Target"), targetKind, targetVal),
    o.prices ? saleRow : null,
    floorRow,
  );
  let was = { stop: "", target: "" };
  // Their room stays, so the fields under a finger do not move.
  const shape = () => {
    const off = (e: HTMLElement, away: boolean) => {
      e.classList.toggle("xe-away", away);
      for (const i of e.matches("input") ? [e as HTMLInputElement] : e.querySelectorAll<HTMLInputElement | HTMLSelectElement>("input, select")) i.disabled = away;
    };
    off(stopVal, !stopKind.value);
    off(targetVal, !targetKind.value);
    off(saleRow, !stopKind.value);
    if (stopKind.value) off(lower, sale.value !== "no_lower");
    off(floorRow, !stopKind.value || (o.prices && sale.value === "no_lower"));
  };
  const from = () => o.from?.() ?? null;
  stopKind.addEventListener("change", () => {
    stopVal.value = turned(stopVal.value, was.stop, stopKind.value, from(), -1);
    was.stop = stopKind.value;
  });
  targetKind.addEventListener("change", () => {
    targetVal.value = turned(targetVal.value, was.target, targetKind.value, from(), 1);
    was.target = targetKind.value;
  });
  const heard = (e: Event) => {
    // A field's own change after its input says nothing new.
    if (e.type === "change" && (e.target as Element).matches("input")) return;
    shape();
    o.onChange();
  };
  for (const ev of ["input", "change"]) for (const f of [stopKind, stopVal, targetKind, targetVal, sale, lower, floor]) if (ev === "change" || f.matches("input")) f.addEventListener(ev, heard);

  function read(): { plan: ExitPlan | null; why: string | null } {
    const no = (why: string) => ({ plan: null, why });
    const [sk, tk] = [stopKind.value as StopKind | "", targetKind.value as TargetKind | ""];
    if (!sk && !tk) return { plan: null, why: null };
    const [sv, tv] = [decimal(stopVal.value), decimal(targetVal.value)];
    if (sk && sv === null) return no("Stop: a number, like 2 or 9.80.");
    if (tk && tv === null) return no("Target: a number, like 4 or 10.40.");
    if ((sk === "pct" || sk === "trail_pct") && Number(sv) >= 100) return no("Stop: under 100%.");
    const lowest = !!sk && o.prices && sale.value === "no_lower";
    const nl = lowest ? decimal(lower.value) : null;
    if (lowest && nl === null) return no("No lower than: a price, like 9.50.");
    const f = Number(floor.value.trim());
    if (sk && !lowest && !(Number.isInteger(f) && f >= 1 && f <= 50)) return no("After hours: a whole percent, 1 to 50.");
    return {
      plan: {
        stop: sk ? { kind: sk, value: sv! } : null,
        target: tk ? { kind: tk, value: tv! } : null,
        sale: lowest ? "no_lower" : "market",
        no_lower: nl,
        floor_pct: Number.isInteger(f) && f >= 1 && f <= 50 ? f : 10,
      },
      why: null,
    };
  }
  function set(p: ExitPlan | null) {
    stopKind.value = p?.stop?.kind ?? "";
    stopVal.value = p?.stop?.value ?? "";
    targetKind.value = p?.target?.kind ?? "";
    targetVal.value = p?.target?.value ?? "";
    sale.value = p?.sale === "no_lower" ? "no_lower" : "market";
    lower.value = p?.no_lower ?? "";
    floor.value = String(p?.floor_pct ?? 10);
    was = { stop: stopKind.value, target: targetKind.value };
    shape();
  }
  /** Never scrolls: a second tap on Edit must not land on Preview or Send. On a phone it brings up no keyboard. */
  function focus() {
    const touch = typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;
    (stopKind.value && !touch ? stopVal : stopKind).focus({ preventScroll: true });
  }
  set(null);
  return { el, read, set, focus };
}

// One read for the tickets that open together; never kept, so a setup saved elsewhere is seen by the next one.
let asked: Promise<Got<{ plan: ExitPlan | null; saved_at: string | null }>> | null = null;
function usualNow() {
  if (!asked) {
    asked = readPreset();
    queueMicrotask(() => (asked = null));
  }
  return asked;
}
const partOk = (x: unknown) => x === null || (isObj(x) && typeof x.kind === "string" && typeof x.value === "string");
const planOk = (p: unknown): p is ExitPlan => isObj(p) && partOk(p.stop) && partOk(p.target) && (p.stop !== null || p.target !== null) && typeof p.floor_pct === "number";

export interface ExitRowOpts {
  /** The row's own room, kept whatever it says: nothing under it moves. */
  box: HTMLElement;
  /** Where Edit opens its fields: under the buttons, outside the order's form. */
  editBox: HTMLElement;
  broker: ExitBroker;
  mode: ExitMode;
  /** The account the ticket buys in, at a broker whose login has several: only its own row is joined. */
  account?: () => string | null;
  /** The ticket is a BUY of a stock now. */
  buys: () => boolean;
  symbol: () => string;
  /** What the ticket would pay for a share, and how many it buys, where known. */
  price: () => number | null;
  qty: () => number | null;
  /** The rows of the last read of this account. */
  rows: () => ExitRow[];
  /** The server does not do it here: a line in the row's place, and no plan. */
  off?: () => string | null;
  /** The server only writes it down here: said in the row, before any Preview. */
  planned?: () => boolean;
  /** A Preview is asked or held, or a Send on its way: the row changes nothing by itself. */
  busy?: () => boolean;
  /** What it asks for changed: what was previewed ends. */
  onChange: () => void;
  /** A ticket: × stands with the fields behind Edit, so the row is the stop, the target and one button. */
  offInEdit?: boolean;
  /** The row in one sentence each time it is drawn, for a place that shows it when the row is out of sight. */
  onWords?: (words: string) => void;
}

export interface ExitRowCtl {
  /** What to send with a Preview now; null: nothing. */
  plan(): ExitPlan | null;
  /** The stop's price for the sizer; null: a stop with no price to count from yet; undefined: no stop here. */
  stopPrice(): string | null | undefined;
  /** Why no Preview may go with it as it stands, or null. */
  problem(): string | null;
  /** Said beside a Preview that goes without the usual stop because it was not read. */
  missing(): string | null;
  refresh(): void;
  /** The order went: the next one starts from the usual setup again. */
  sent(): void;
  stop(): void;
}

/** The stop and target of the buy on this ticket: the usual setup, or the one already on this stock, to change or take off here only. */
export function attachExitRow(o: ExitRowOpts): ExitRowCtl {
  let gone = false;
  let usual: ExitPlan | null = null;
  let state: "reading" | "read" | "failed" = "reading";
  let failedAt = 0;
  // Read while a Preview was out: used once it is over.
  let waiting: { plan: ExitPlan | null } | null = null;
  // This ticket's own: undefined until touched, null once taken off.
  let mine: ExitPlan | null | undefined;
  let bad: string | null = null;
  let sym = o.symbol();
  const own = () => openRow(o.rows().filter((r) => r.broker === o.broker && (!o.account || r.account === o.account())), o.mode, sym);
  let joined = own();
  let telling = false;

  const b1 = h("b");
  const s1 = h("span");
  const b2 = h("b");
  const s2 = h("span");
  const one = h("div", { class: "xr-one" }, b1, s1);
  const two = h("div", { class: "xr-one" }, b2, s2);
  const edit = h("button", { type: "button", class: "mini xr-edit", "aria-expanded": "false" }, "Edit") as HTMLButtonElement;
  const off = h("button", { type: "button", class: "mini xr-x", "aria-label": "Take the stop and target off this ticket", title: "Off this ticket" }, o.offInEdit ? "Take off" : "×") as HTMLButtonElement;
  const setup = h("a", { href: "/setup?tab=brokers", "data-nav": "1", class: "xr-setup", hidden: true }, "Setup");
  const row = h("div", { class: "xr", role: "group", "aria-label": "Stop and target" }, one, two, edit, o.offInEdit ? null : off, setup);
  const sums = h("p", { class: "small xe-sums", "aria-live": "polite" });
  const ed = planEditor({ prices: true, from: o.price, onChange: edited });
  const panel = h(
    "div",
    { class: "xe-panel", hidden: true },
    ed.el,
    sums,
    h("div", { class: "xe-acts" }, h("button", { type: "button", onclick: () => shut() }, "Done"), h("button", { type: "button", class: "quiet", onclick: () => undo() }, "Undo"), o.offInEdit ? off : null, hint(EXIT_HELP, "stop and target")),
  );
  o.box.classList.add("xr-box");
  o.box.append(row);
  o.editBox.append(panel);

  const serves = () => (o.off?.() ?? null) === null;
  const applies = () => serves() && o.buys();
  const follows = () => joined !== null && (joined.status === "on" || joined.status === "waiting");
  const now = (): ExitPlan | null => (mine !== undefined ? mine : follows() ? planOf(joined!) : usual);
  const plan = (): ExitPlan | null => {
    const p = applies() && !bad ? now() : null;
    return p && copy(p);
  };

  function problem(): string | null {
    if (!applies()) return null;
    if (bad) return bad;
    if (readingIt()) return EXIT_READING;
    const p = now();
    if (!p) return null;
    if (joined?.status === "selling") return `Your server is selling ${sym} now. Take the stop off this ticket to buy without one, or wait.`;
    if (joined?.status === "needs_you") return `The stop on ${sym} needs you first. Sort it out below, or take the stop off this ticket.`;
    const from = o.price();
    if (from !== null && p.stop?.kind === "price" && Number(p.stop.value) >= from) return `A stop at ${p.stop.value} is not under your price of ${pxText(from)}: it would sell at once.`;
    if (from !== null && p.target?.kind === "price" && Number(p.target.value) <= from) return `A target at ${p.target.value} is not over your price of ${pxText(from)}: it would sell at once.`;
    return null;
  }

  const readingIt = () => mine === undefined && !follows() && state === "reading";
  const sig = () => JSON.stringify([applies(), now(), bad, readingIt(), joined?.status ?? null]);
  let last = sig();

  function tell() {
    last = sig();
    if (telling) return;
    telling = true;
    try {
      o.onChange();
    } finally {
      telling = false;
    }
  }

  function take(r: { plan: ExitPlan | null }) {
    usual = planOk(r.plan) ? r.plan : null;
    // A setup that makes no sense here is not "none set".
    state = r.plan && !usual ? "failed" : "read";
    if (state === "failed") failedAt = Date.now();
  }

  async function readUsual() {
    const p = usualNow();
    const r = await within(p, PRESET_WAIT_MS);
    if (gone) return;
    if (!r.ok) {
      failedAt = Date.now();
      if (state === "reading") state = "failed";
      // Slow, not lost: its answer still counts when it comes.
      if (r.unsure) void p.then((x) => x.ok && !gone && heard(x.data));
      return refresh();
    }
    heard(r.data);
  }
  function heard(d: { plan: ExitPlan | null }) {
    waiting = d;
    refresh();
  }

  function shut() {
    panel.hidden = true;
    edit.setAttribute("aria-expanded", "false");
    // Fields left half typed go back to what the ticket still asks for.
    if (bad) {
      bad = null;
      tell();
    }
    paint();
  }
  function edited() {
    const r = ed.read();
    bad = r.why;
    if (!r.why) mine = r.plan;
    tell();
    paint();
  }
  /** Back to what the ticket opened with. */
  function undo() {
    mine = undefined;
    bad = null;
    ed.set(now());
    tell();
    paint();
  }
  edit.addEventListener("click", () => {
    if (!panel.hidden) return shut();
    // Put back after ×: the usual one again, to change from there.
    if (mine === null) {
      mine = undefined;
      tell();
    }
    ed.set(now());
    panel.hidden = false;
    edit.setAttribute("aria-expanded", "true");
    paint();
    ed.focus();
    inSight();
  });
  /** On the phone the fields open past the end of the part that scrolls: that part alone moves, as far as shows them. */
  function inSight() {
    const part = panel.closest<HTMLElement>(".dt-sheet .dt-order");
    if (!part) return;
    const [p, at] = [part.getBoundingClientRect(), panel.getBoundingClientRect()];
    if (at.bottom > p.bottom) part.scrollTop += Math.min(at.bottom - p.bottom, at.top - p.top);
  }
  off.addEventListener("click", () => {
    mine = null;
    bad = null;
    panel.hidden = true;
    edit.setAttribute("aria-expanded", "false");
    tell();
    paint();
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" && e.key !== "Escape") return;
    if (e.key === "Enter" && (e.target as Element).matches("button")) return;
    e.preventDefault();
    shut();
    edit.focus({ preventScroll: true });
  });

  /** What changed around it: another stock, another row, the usual setup read. */
  function sync() {
    const s = o.symbol();
    const moved = s !== sym;
    if (moved) {
      // What was typed for one stock is not another's; typed before any stock, it stays.
      if (sym) {
        mine = undefined;
        bad = null;
        panel.hidden = true;
        edit.setAttribute("aria-expanded", "false");
      }
      sym = s;
      if (s) void readUsual();
    }
    if (o.busy?.() && !moved) return;
    joined = own();
    if (waiting) {
      take(waiting);
      waiting = null;
    }
  }

  function refresh() {
    if (gone || telling) return;
    if (state === "failed" && Date.now() - failedAt > AGAIN_MS) {
      failedAt = Date.now();
      void readUsual();
    }
    sync();
    if (sig() !== last) tell();
    if (!o.busy?.()) paint();
  }

  function paint() {
    if (gone) return;
    draw();
    o.onWords?.(row.classList.contains("xr-away") ? "" : row.title || [b1.textContent, s1.textContent].filter(Boolean).join(". "));
  }
  function draw() {
    const say = (el: HTMLElement, t: string, cls = "") => {
      if (el.textContent !== t) el.textContent = t;
      if (el.className !== cls) el.className = cls;
    };
    const why = o.off?.() ?? null;
    row.classList.toggle("xr-away", why === null && !o.buys());
    row.classList.toggle("xr-off", why !== null);
    setup.hidden = why !== EXITS_OFF_LINE;
    edit.hidden = off.hidden = two.hidden = why !== null;
    if (why !== null) {
      panel.hidden = true;
      say(b1, "");
      row.title = "";
      return say(s1, why);
    }
    if (!o.buys()) panel.hidden = true;
    const p = bad ? null : now();
    const none = !p && !bad;
    // Its place stays: a second tap on × lands on nothing.
    off.classList.toggle("xr-away", none);
    off.disabled = none;
    edit.textContent = none ? "Add" : "Edit";
    const from = o.price();
    const no = problem();
    if (!p) {
      row.classList.remove("xr-planned");
      two.hidden = true;
      say(b1, bad ? "Not set" : readingIt() ? "Reading your usual stop" : "No stop or target");
      say(s1, bad ?? (mine === undefined && state === "failed" ? "Your usual one could not be read." : ""), bad || state === "failed" ? "warn" : "");
      say(sums, bad ?? "", bad ? "small xe-sums warn" : "small xe-sums");
      row.title = "";
      return;
    }
    two.hidden = no !== null;
    const inForce = mine === undefined && follows();
    const only = no === null && o.planned?.() === true;
    const a = aboutOf(p, from);
    const least = p.stop && p.sale === "no_lower" ? `, min $${p.no_lower}` : "";
    const at = (px: number | null, kind: string | undefined, rowPx: string | undefined, over: string, and = "") => {
      if (!kind) return "";
      if (only) return px === null || kind === "price" ? "planned only" : `planned ${usd(px)}`;
      if (inForce && rowPx) return `now $${rowPx}`;
      if (px === null) return `${over} your fill`;
      // Two prices fit the row in Quick Trade without the word.
      if (kind !== "price") return and ? usd(px) : `about ${usd(px)}`;
      return from === null ? "" : `${usd(Math.abs(px - from))} ${px < from ? "under" : "over"}`;
    };
    row.classList.toggle("xr-planned", only);
    say(b1, stopWord(p.stop));
    say(s1, no ?? at(a.stop, p.stop?.kind, joined?.stop?.price, "under", least) + least, no ? "warn" : "");
    say(b2, targetWord(p.target));
    say(s2, no ? "" : at(a.target, p.target?.kind, joined?.target?.price, "over"));
    const parts = [joined?.stop && `stop $${joined.stop.price}`, joined?.target && `target $${joined.target.price}`].filter(Boolean).join(", ");
    const all = no ?? (only ? "Planned only: stops for real money are off. The switch is on Setup. " : "") + (inForce ? `Joins what is already on ${sym}: ${parts}.` : planSums(p, from, o.qty()));
    row.title = all;
    say(sums, all, no || only ? "small xe-sums warn" : "small xe-sums");
  }

  const onSaved = () => void readUsual();
  window.addEventListener(EXIT_PRESET_EVENT, onSaved);
  paint();
  void readUsual();

  return {
    plan,
    stopPrice: () => {
      if (applies() && bad) return null;
      const p = plan();
      if (!p?.stop) return undefined;
      if (mine === undefined && follows()) return pos(joined!.stop?.price) === null ? null : joined!.stop!.price;
      const v = aboutOf(p, o.price()).stop;
      return v === null ? null : pxText(v);
    },
    problem,
    missing: () => (applies() && mine === undefined && !follows() && state === "failed" ? EXIT_UNREAD : null),
    refresh,
    sent() {
      mine = undefined;
      bad = null;
      panel.hidden = true;
      edit.setAttribute("aria-expanded", "false");
      refresh();
      paint();
    },
    stop() {
      gone = true;
      if (typeof window !== "undefined") window.removeEventListener(EXIT_PRESET_EVENT, onSaved);
      o.onWords?.("");
      row.remove();
      panel.remove();
    },
  };
}

/** A Preview's facts as lines, its stop and target first: they are read before Send, wherever the room ends. */
export function factLines(d: any, without: string | null = null): HTMLElement[] {
  const facts = ((Array.isArray(d?.facts) ? d.facts : []) as unknown[]).map(String);
  const words = ((Array.isArray(d?.exit?.words) ? d.exit.words : []) as unknown[]).map(String);
  const line = (w: string) => h("p", { class: "small" }, w);
  const planned = d?.exit?.on === false;
  const big = (f: string) => f.startsWith("Over $5,000 ");
  return [
    ...(planned && !words.some((w) => /nothing will sell/i.test(w)) ? [note(EXIT_PLANNED, "warn")] : []),
    ...words.map((w) => (planned && /nothing will sell/i.test(w) ? note(w, "warn") : line(w))),
    ...(without === null ? [] : [note(without, "warn")]),
    ...facts.filter(big).map((f) => note(f, "warn")),
    ...facts.filter((f) => !big(f) && !words.includes(f)).map(line),
  ];
}

