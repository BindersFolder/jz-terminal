import { ticketName } from "./api";
import { pxWords } from "./brokercancel";
import type { ChartView, PriceMark } from "./chart";
import { isOpen, moveExit, reopens, rowQty, secondTrade, sellNow, unsold, type ExitBroker, type ExitMode, type ExitMoved, type ExitRow, type ExitWhich, type Got, type SentRow } from "./exitapi";
import { clock } from "./fmt";
import { h, note } from "./ui";

/** How long an answer is waited for, a question stands, and a row may go unheard before it no longer counts as watched: defaults. */
const ANSWER_MS = 15_000;
const ASK_MS = 60_000;
export const UNHEARD_MS = 90_000;
/** A stop's sale still open after this long is stuck: the server tells of it then too. */
const STUCK_MS = 120_000;
const LOOK_MS = 10_000;

/** Unlike a resting order's green or red and the browser's own amber, so a line says at a glance who watches it. */
const LOOKS = {
  stop: { line: "#ff4fd8", back: "rgba(48, 6, 40, 0.95)", text: "#ffc4f1" },
  target: { line: "#22e6ff", back: "rgba(2, 38, 46, 0.95)", text: "#bff7ff" },
  trail: { line: "#b388ff", back: "rgba(28, 14, 54, 0.95)", text: "#e2d2ff" },
} as const;
const ALARM = { back: "#ffe14d", text: "#000" };

const num = (v: unknown): number | null => {
  const n = typeof v === "string" && v.trim() ? Number(v) : typeof v === "number" ? v : NaN;
  return Number.isFinite(n) && n > 0 ? n : null;
};
const px = (v: unknown): string | null => {
  const n = num(v);
  return n === null ? null : pxWords(n);
};
const qtyOf = (v: unknown) => String(Math.round((num(v) ?? 0) * 1e9) / 1e9);

/** A share trades by the cent from $1.00, by a hundredth of a cent below. */
const tickAt = (p: number) => (p < 1 ? 0.0001 : 0.01);
/** The price a drop at `v` asks for, as the server takes it; null where there is none. */
export function snapPrice(v: number): string | null {
  if (!Number.isFinite(v) || v <= 0) return null;
  const p = v < 1 ? Math.round(v * 10_000) / 10_000 : Math.round(v * 100) / 100;
  return p > 0 ? (p < 1 ? p.toFixed(4) : p.toFixed(2)) : null;
}
const sameTick = (v: number, at: number | null) => at !== null && Math.abs(v - at) < tickAt(at) * 0.999;

const trails = (r: ExitRow, which: ExitWhich) => which === "stop" && !!r.stop?.kind.startsWith("trail_");
const legName = (r: ExitRow, which: ExitWhich) => (which === "target" ? "target" : trails(r, which) ? "trailing stop" : "stop");
const cap = (s: string) => s[0].toUpperCase() + s.slice(1);
const place = (r: ExitRow, who?: (r: ExitRow) => string) => [ticketName(r.broker, r.mode === "live"), who?.(r)].filter(Boolean).join(" · ");

/** How far a trailing stop would be from its high at `price`, the high worked out from where the row has it now. */
function trailWords(r: ExitRow, price: number): string {
  const at = num(r.stop?.price);
  const by = num(r.stop?.value);
  if (at === null || by === null) return "";
  const pct = r.stop!.kind === "trail_pct";
  if (pct && by >= 100) return "";
  const high = pct ? at / (1 - by / 100) : at + by;
  const gap = high - price;
  if (!(gap > 0)) return "";
  return pct ? ` · about ${Math.round((gap / high) * 1000) / 10}% under the high` : ` · about $${pxWords(Number(gap.toFixed(4)))} under the high`;
}

function stateWords(r: ExitRow): { words: string; alarm: boolean } {
  if (r.status === "needs_you") return { words: "NEEDS YOU", alarm: true };
  if (r.status === "waiting") return { words: `${num(r.qty) === null ? "" : `${qtyOf(r.qty)} · `}waits for your buy to fill`, alarm: false };
  if (r.status === "selling") return { words: rowQty(r) === null ? "selling" : qtyOf(rowQty(r)), alarm: false };
  if (r.watch === "yes") return { words: `${qtyOf(r.qty)} · your server`, alarm: false };
  if (r.watch === "closed") {
    const at = reopens(String(r.watch_words ?? ""));
    return { words: at ? `waits for ${at}` : "market closed", alarm: false };
  }
  if (r.watch === "halted") return { words: "HALTED", alarm: true };
  return { words: `NOT CHECKED${r.checked_at ? ` since ${clock(r.checked_at)}` : ""}`, alarm: true };
}

/** What is wrong with an open stop or target, in short; null while it does its work. */
export function exitTrouble(r: ExitRow): string | null {
  if (!isOpen(r)) return null;
  const kept = unsold(r);
  if (kept) return `NOT SOLD, ${kept.why}`;
  if (secondTrade(r)) return "one trade past it";
  // A sale the server cannot look after is as bad as a stop it cannot watch.
  if (r.status === "needs_you" || r.watch === "halted" || r.watch === "not_checked") return stateWords(r.status === "needs_you" ? r : { ...r, status: "on" }).words;
  const stuck = r.status === "selling" && r.selling?.kind !== "target" && Number(r.qty) > 0 && Date.now() - Date.parse(r.since) >= STUCK_MS;
  return stuck ? "NOT ALL SOLD" : null;
}

/** The same with the line it is about: "Stop 9.60 NEEDS YOU". */
export function troubleWords(r: ExitRow): string | null {
  const why = exitTrouble(r);
  if (!why) return null;
  const which = unsold(r)?.which ?? r.selling?.kind ?? (r.stop ? "stop" : "target");
  return [cap(which), px(r[which]?.price), why].filter(Boolean).join(" ");
}

/** Two brokers may number a row alike, and one chart may show both. */
const lineKey = (r: ExitRow, which: ExitWhich | "to") => `xl-${r.broker === "alpaca" ? "" : `${r.broker}-`}${r.mode}-${r.id}-${which}`;
const movable = (r: ExitRow) => r.status === "waiting" || r.status === "on" || r.status === "needs_you";

type Names = Pick<ExitLinesOpts, "who" | "tag">;
function legMark(r: ExitRow, which: ExitWhich, names: Names): PriceMark | null {
  const leg = r[which];
  const sale = r.status === "selling" && r.selling?.kind === which ? r.selling : null;
  const price = num(sale?.price) ?? num(leg?.price);
  if (price === null) return null;
  const trail = trails(r, which);
  const look = LOOKS[trail ? "trail" : which];
  const by = trail && num(leg?.value) !== null ? (leg!.kind === "trail_pct" ? ` (${qtyOf(leg!.value)}%)` : ` ($${qtyOf(leg!.value)})`) : "";
  // Under its price and not sold yet: the server says why, on the stop it is about.
  const one = which === "stop" ? secondTrade(r) : null;
  const kept = one ? null : unsold(r);
  const missed = kept?.which === which ? `NOT SOLD, ${kept.why}` : one;
  const s = missed ? { words: missed, alarm: true } : stateWords(r);
  const tag = names.tag?.(r);
  return {
    key: lineKey(r, which),
    price,
    badge: r.mode === "live" ? "LIVE" : "PAPER",
    words: (sale ? `Selling ${qtyOf(sale.qty)} ${num(sale.price) === null ? "at the market" : `at ${px(sale.price)}`}` : `${cap(legName(r, which))} ${pxWords(price)}${by} · ${s.words}`) + (tag ? ` · ${tag}` : ""),
    kind: "exit",
    drag: movable(r),
    cancel: false,
    src: [place(r, names.who), r.words, r.watch_words, num(r.bid) !== null ? `bid ${px(r.bid)}${r.src ? `, ${r.src}` : ""}` : ""].filter(Boolean).join(" · "),
    dragSays: trail ? "Drag and let go: your server changes how far it trails" : `Drag and let go: your server moves the ${legName(r, which)}`,
    edge: { name: sale ? `Selling at ${px(price)}` : `${cap(legName(r, which))} ${pxWords(price)}`, ...(tag ? { tag } : {}), ...(s.alarm && !sale ? { state: missed && one ? "one trade past it" : s.words } : {}) },
    look: s.alarm && !sale ? { line: look.line, ...ALARM } : look,
    ...(missed ? { long: true } : {}),
  };
}

/** The lines of one mode's open rows: a sold or ended one has none. */
export function exitMarks(rows: ExitRow[], mode: ExitMode, names: Names = {}): PriceMark[] {
  return rows
    .filter((r) => r.mode === mode && isOpen(r))
    .flatMap((r) => [legMark(r, "stop", names), legMark(r, "target", names)])
    .filter((m): m is PriceMark => m !== null);
}

/** Which of the server's lines a stock has: the browser's own rule for the same thing is then not drawn beside it. */
export function serverLegs(rows: SentRow[], symbol: string): { stop: boolean; target: boolean } {
  const own = rows.filter((r) => isOpen(r) && sameStock(r.symbol, symbol));
  return { stop: own.some((r) => r.stop), target: own.some((r) => r.target) };
}

/** BRK.B however it is written, and never one stock for another. */
function sameStock(a: string, b: string): boolean {
  const name = (s: string) => String(s ?? "").trim().toUpperCase().replace(/[\s/-]+/g, ".");
  return name(a) !== "" && name(a) === name(b);
}

const isRow = (r: any): r is ExitRow => !!r && typeof r === "object" && typeof r.id === "number" && typeof r.version === "number" && typeof r.status === "string" && typeof r.symbol === "string";

export interface ExitLinesOpts {
  chart: ChartView;
  broker: ExitBroker;
  mode: ExitMode;
  /** The stock whose prices the chart shows now. */
  symbol(): string;
  /** The rows of the last ticket read, as it gave them. */
  rows(): ExitRow[];
  /** The account a row is in, in words; "" where the broker has one. */
  who?(r: ExitRow): string;
  /** The same in short, on the line itself: for a chart that does not say the account anywhere else. */
  tag?(r: ExitRow): string;
  /** Shows these in a place of their own, in place of the last ones; none: clears it. */
  say(nodes: HTMLElement[]): void;
  /** Reads the ticket again now. */
  reread(): void;
}

type Late = { late: true };
/** An answer within its time; the answer itself is still heard when it comes after. */
async function within<T>(asked: Promise<Got<T>>): Promise<Got<T> | Late> {
  let t: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<Late>((done) => (t = setTimeout(() => done({ late: true }), ANSWER_MS)));
  const none = asked.catch((): Got<T> => ({ ok: false, why: "The answer could not be read." }));
  return Promise.race([none, late]).finally(() => clearTimeout(t));
}

/** The server's stops and targets on a chart, and their moves. A line stands where the server last said, never where a drag hopes. */
export function attachExitLines(o: ExitLinesOpts): { paint(): void; stop(): void } {
  /** The newest version heard of each row, from a read or an answer: a read asked before a move never brings the old price back. */
  const newest = new Map<number, ExitRow>();
  /** When each row was last heard, by this page's clock, and the look it was heard with. */
  const heard = new Map<number, { row: ExitRow; look: string | null; at: number }>();
  /** One change of a row on its way: stop and target share its version. */
  const busy = new Map<number, { which: ExitWhich; to: string | null }>();
  /** An answer that never came: the read there was then. The line is held until another one comes. */
  const doubt = new Map<number, ExitRow | undefined>();
  let drag: { row: ExitRow; which: ExitWhich; at: number; raw: number | null } | null = null;
  let ask: { row: ExitRow; which: ExitWhich; read: ExitRow | undefined; timer: ReturnType<typeof setTimeout> } | null = null;
  let legs = new Map<string, { id: number; which: ExitWhich }>();
  let drawn = "[]";
  let said = 0;
  let timer: ReturnType<typeof setInterval> | null = null;
  let stopped = false;

  const layer = o.chart.markLayer?.({ drag: onDrag, edge: onEdge });
  if (!layer) return { paint() {}, stop() {} };

  function read(): ExitRow[] {
    const now = Date.now();
    const list = o.rows().filter((r) => isRow(r) && r.broker === o.broker && r.mode === o.mode);
    for (const r of list) {
      const was = newest.get(r.id);
      if (!was || r.version >= was.version) newest.set(r.id, r);
      const h0 = heard.get(r.id);
      if (!h0 || (h0.row !== r && (r.watch !== "yes" || h0.look !== r.checked_at))) heard.set(r.id, { row: r, look: r.checked_at, at: now });
      if (doubt.has(r.id) && doubt.get(r.id) !== r) doubt.delete(r.id);
    }
    return list.map((r) => newest.get(r.id)!);
  }
  /** The row in the last read itself, whatever was heard since. */
  const lastRead = (id: number) => o.rows().find((r) => isRow(r) && r.id === id);
  const rowNow = (id: number) => read().find((r) => r.id === id) ?? null;
  const here = (r: ExitRow) => sameStock(r.symbol, o.symbol());
  const learn = (r: ExitRow) => {
    const was = newest.get(r.id);
    if (!was || r.version >= was.version) newest.set(r.id, r);
  };
  /** Its answer names the row it was asked about, or it is no answer. */
  const answers = (row: ExitRow, got: any): got is { exit: ExitRow } => isRow(got?.exit) && got.exit.id === row.id;

  /** Its own line, named: several rows and both modes speak in one place. */
  function tell(row: ExitRow, which: ExitWhich, ...words: HTMLElement[]) {
    endAsk();
    said += 1;
    o.say([h("strong", {}, `${row.symbol} ${legName(row, which)} · ${place(row, o.who)}`), ...words, h("button", { type: "button", class: "mini", onclick: () => clearSaid() }, "OK")]);
    return said;
  }
  function clearSaid() {
    endAsk();
    said += 1;
    o.say([]);
  }
  function endAsk() {
    if (ask) clearTimeout(ask.timer);
    ask = null;
  }
  const stays = (row: ExitRow, which: ExitWhich) => {
    const r = newest.get(row.id) ?? row;
    const at = px(r[which]?.price);
    return at && isOpen(r) ? `The ${legName(r, which)} stays at ${at}.` : "";
  };

  function paint() {
    if (stopped) return;
    const now = Date.now();
    const rows = read().filter(here);
    legs = new Map();
    for (const r of rows) for (const which of ["stop", "target"] as const) legs.set(lineKey(r, which), { id: r.id, which });
    const marks = exitMarks(
      // Nothing heard for this long, by a page or a server that stopped: no line goes on saying it is watched.
      rows.map((r) => (now - (heard.get(r.id)?.at ?? now) > UNHEARD_MS ? { ...r, watch: "not_checked" as const } : r)),
      o.mode,
      o,
    ).map((m) => {
      const id = legs.get(m.key)!.id;
      if (doubt.has(id)) return { ...m, drag: false, words: `${m.words} · reading it again` };
      return busy.has(id) ? { ...m, drag: false } : m;
    });
    for (const r of rows) {
      const b = busy.get(r.id);
      if (b?.to) marks.push(ghost(r, b.which, Number(b.to), `moving to ${b.to}...`));
    }
    if (drag && rows.some((r) => r.id === drag!.row.id)) {
      const { row, which, at } = drag;
      const to = dropPrice(drag);
      const what = cap(legName(row, which));
      marks.push(to === null ? ghost(row, which, at, `${what} ${pxWords(at)} · drag to a new price`) : ghost(row, which, Number(to), `${what} ${to}${trails(row, which) ? trailWords(row, Number(to)) : ""}`));
    }
    const next = JSON.stringify(marks);
    if (next !== drawn) {
      drawn = next;
      layer!.set(marks);
    }
    if (marks.length && !timer) timer = setInterval(paint, LOOK_MS);
    if (!marks.length && timer) {
      clearInterval(timer);
      timer = null;
    }
    if (ask) checkAsk();
  }

  function ghost(r: ExitRow, which: ExitWhich, price: number, words: string): PriceMark {
    return { key: lineKey(r, "to"), price, badge: r.mode === "live" ? "LIVE" : "PAPER", words, kind: "exit", ghost: true, look: LOOKS[trails(r, which) ? "trail" : which] };
  }

  /** What letting go now would ask for: nothing within a tick of where the line was taken or is now. */
  function dropPrice(d: { row: ExitRow; which: ExitWhich; at: number; raw: number | null }): string | null {
    if (d.raw === null || sameTick(d.raw, d.at) || sameTick(d.raw, num(newest.get(d.row.id)?.[d.which]?.price))) return null;
    return snapPrice(d.raw);
  }

  function onDrag(key: string, price: number) {
    const l = legs.get(key);
    if (!drag || !l || l.id !== drag.row.id || l.which !== drag.which) return;
    drag.raw = price;
    paint();
  }

  function onEdge(key: string, edge: "start" | "end" | "cut") {
    if (stopped) return;
    if (edge === "start") {
      const l = legs.get(key);
      const row = l ? rowNow(l.id) : null;
      const at = row && num(row[l!.which]?.price);
      drag = row && at && movable(row) && !busy.has(row.id) && !doubt.has(row.id) ? { row, which: l!.which, at, raw: null } : null;
      return paint();
    }
    const d = drag;
    drag = null;
    if (!d) return paint();
    const row = rowNow(d.row.id);
    const gone = !row || !movable(row);
    if (edge === "cut" || gone || !here(row)) {
      // The row ended or began to sell under the pointer; an interrupted touch or Esc needs no words.
      if (gone && sameStock(d.row.symbol, o.symbol())) tell(d.row, d.which, note(`${row?.words || `The ${legName(d.row, d.which)} is no longer listed.`} Nothing was moved.`, "warn"));
      return paint();
    }
    const to = dropPrice(d);
    if (to === null) return paint();
    // The version it was taken at: a change made meanwhile is told, never written over.
    void move(d.row, d.which, to);
  }

  async function move(row: ExitRow, which: ExitWhich, to: string) {
    clearSaid();
    busy.set(row.id, { which, to });
    paint();
    const asked = moveExit(row, which, to);
    const r = await within(asked);
    if (stopped) return;
    busy.delete(row.id);
    if ("late" in r) {
      const mine = unheard(row, which, note(`No answer yet: the move to ${to} may or may not have been made. The line shows where your server last said it is.`, "bad"));
      void asked.then(
        (l) => {
          if (stopped || !l.ok || !answers(row, l.data)) return;
          learn(l.data.exit);
          if (said === mine) tell(row, which, note(l.data.moved ? `Your server has answered: now ${px(l.data.exit[which]?.price) ?? to}.` : `Your server has answered: it was not moved. ${stays(row, which)}`, "info"));
          again();
        },
        () => {},
      );
      return;
    }
    if (!r.ok) return void unheard(row, which, note(r.why, "bad"), note("The line shows where your server last said it is.", "info"));
    if (!answers(row, r.data) || typeof r.data.moved !== "boolean") return void unheard(row, which, note(`The answer could not be read: the move to ${to} may or may not have been made.`, "bad"));
    learn(r.data.exit);
    if (!r.data.moved) refused(row, which, to, r.data);
    again();
  }

  /** Nothing is taken for granted: the line is held until the ticket is read again. */
  function unheard(row: ExitRow, which: ExitWhich, ...words: HTMLElement[]) {
    doubt.set(row.id, lastRead(row.id));
    const mine = tell(row, which, ...words);
    again();
    return mine;
  }
  function again() {
    paint();
    o.reread();
  }

  function refused(row: ExitRow, which: ExitWhich, to: string, a: ExitMoved) {
    const words = String(a.words ?? "").trim();
    // Nothing sells while the market is closed: a Sell now that cannot work is not offered.
    const shut = a.why === "would_sell" && a.exit.watch === "closed";
    // Asked only beside the prices it is about.
    if (a.why === "would_sell" && !shut && movable(a.exit) && here(row)) return question(a.exit, which, to, words);
    if (a.why === "version") {
      const at = px(a.exit[which]?.price);
      const now = !isOpen(a.exit) || a.exit.status === "selling" ? a.exit.words || words : at ? `now ${at}.` : `the ${legName(row, which)} was taken off.`;
      return void tell(row, which, note(`Changed elsewhere, ${now}`, "warn"));
    }
    tell(row, which, note(`${words || (shut ? "Nothing can be sold until trading opens." : "Your server did not move it.")} ${stays(row, which)}`.trim(), "warn"));
  }

  /** It would sell at once: nothing has changed, and only a tap here sells. */
  function question(row: ExitRow, which: ExitWhich, to: string, words: string) {
    endAsk();
    said += 1;
    const bid = num(row.bid);
    const least = num(row.no_lower);
    const plain = bid !== null && (row.sale === "market" || (least !== null && bid >= least));
    const asks = plain ? `${row.symbol} is ${pxWords(bid)}. A ${legName(row, which)} at ${to} sells ${qtyOf(row.qty)} now at about ${pxWords(bid)}. Sell now?` : `${words || `A ${legName(row, which)} at ${to} sells ${qtyOf(row.qty)} ${row.symbol} now.`} Sell now?`;
    const mine = {
      row,
      which,
      read: lastRead(row.id),
      timer: setTimeout(() => {
        if (ask === mine) tell(row, which, note(`That price is a minute old, so the question is gone. Nothing was sold. ${stays(row, which)}`.trim(), "info"));
      }, ASK_MS),
    };
    ask = mine;
    const head = h("strong", {}, `${row.symbol} · ${place(row, o.who)}${row.mode === "live" ? " · REAL MONEY" : ""}`);
    o.say([
      head,
      note(asks, row.mode === "live" ? "bad" : "warn"),
      h(
        "div",
        { class: "co-banner-acts" },
        h("button", { type: "button", class: "mini primary", onclick: () => ask === mine && void sell(row, which) }, "Sell now"),
        h("button", { type: "button", class: "mini", onclick: () => ask === mine && (clearSaid(), paint()) }, `Keep the old ${which}`),
      ),
    ]);
    // On a phone the place above the chart can be out of sight.
    (head.parentElement ?? head).scrollIntoView?.({ block: "nearest" });
  }

  /** Its question stands only for the row it was asked of. */
  function checkAsk() {
    const { row, which, read: then } = ask!;
    if (!here(row)) return clearSaid();
    const now = rowNow(row.id);
    if (!now || !movable(now) || now.version !== row.version) tell(row, which, note(`${now && movable(now) ? "It changed meanwhile." : now?.words || "It is no longer listed."} Nothing was sold from here.`, "warn"));
    // Said by a read made since, not by the one from before the question.
    else if (now.watch === "closed" && now !== then) tell(row, which, note(`Trading has closed: nothing can be sold until it opens. Nothing was sold. ${stays(row, which)}`.trim(), "warn"));
  }

  async function sell(row: ExitRow, which: ExitWhich) {
    endAsk();
    busy.set(row.id, { which, to: null });
    said += 1;
    o.say([h("strong", {}, `${row.symbol} · ${place(row, o.who)}`), note(`Asking your server to sell ${qtyOf(row.qty)} now...`)]);
    paint();
    const asked = sellNow(row);
    const r = await within(asked);
    if (stopped) return;
    busy.delete(row.id);
    const look = "Look at your position and the line before you sell again.";
    if ("late" in r) {
      const mine = unheard(row, which, note(`No answer yet: the sale may have been sent. ${look}`, "bad"));
      void asked.then(
        (l) => {
          if (stopped || !l.ok || !answers(row, l.data)) return;
          learn(l.data.exit);
          if (said === mine) tell(row, which, note(l.data.exit.words || "Your server has answered.", "info"));
          again();
        },
        () => {},
      );
      return;
    }
    if (!r.ok) return void unheard(row, which, note(r.why, "bad"), note(look, "warn"));
    if (!answers(row, r.data)) return void unheard(row, which, note(`The answer could not be read: the sale may have been sent. ${look}`, "bad"));
    learn(r.data.exit);
    tell(row, which, note(r.data.exit.words || "Your server is selling.", "info"));
    again();
  }

  paint();
  return {
    paint,
    stop() {
      if (stopped) return;
      stopped = true;
      drag = null;
      endAsk();
      if (timer) clearInterval(timer);
      layer.stop();
      o.say([]);
    },
  };
}
