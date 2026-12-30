import { h, clear, note } from "./ui";
import { orderNotice, exitSaid, ticketName } from "./orderreq";
import { bare, brokerWord, isOpen, offAllExits, previewExit, readLiveExits, removeExit, reopens, resumeExit, rowQty, secondTrade, sellNow, startExit, unsold, within, type ExitBroker, type ExitMode, type ExitPlace, type ExitPlan, type ExitRow, type ExitSaid, type Got } from "./exitapi";
import { EXITS_UNREAD, exitsOf, planEditor, planSums, pxText, sameStock, stopWord, usd } from "./exitrow";
import { priceNow, readFresh, sidePrice } from "./freshquote";
import { webullName } from "./webullname";

const LOOK = "Look at the position, its orders and this list before you try again.";
const REAL = "REAL MONEY. ";
const named = (r: ExitRow, who = "") => `${r.symbol}${r.mode === "live" ? " · LIVE" : ""}${who && ` · ${who}`}`;

/** The account a row is in, in words, at a broker whose login has several; "" at one with one. `view`: a read that lists them. */
export const accountWords = (r: ExitRow, view?: unknown): string => (r.broker === "webull" ? webullName(view, r.account) || "its account is not said" : "");
/** A row's prices with its account, for a list of several accounts' rows. */
export const rowWhere = (r: ExitRow, view?: unknown): string => [rowPrices(r), accountWords(r, view)].filter(Boolean).join(" · ");
/** Its stock with its account: two accounts can each have a stop on one stock. */
export const stockWhere = (r: ExitRow, view?: unknown): string => [r.symbol, accountWords(r, view)].filter(Boolean).join(" · ");

/** Where a row stands, in prices. */
export function rowPrices(r: ExitRow): string {
  const trails = r.stop && (r.stop.kind === "trail_pct" || r.stop.kind === "trail_dollars");
  const parts = [r.stop ? `Stop ${r.stop.price}${trails ? ` (${stopWord(r.stop).toLowerCase()})` : ""}` : null, r.target ? `Target ${r.target.price}` : null].filter(Boolean);
  return `${parts.join(" · ") || "No stop or target"} · ${sharesOf(r)}`;
}
/** "100 ABCD"; the stock alone while the row covers no shares yet. */
const sharesOf = (r: ExitRow) => [rowQty(r), r.symbol].filter(Boolean).join(" ");

/** What selling now does, in dollars where the bid is known. */
export function sellQuestion(r: ExitRow, who = ""): string {
  const [qty, bid] = [Number(rowQty(r)), Number(r.bid)];
  const about = qty > 0 && bid > 0 ? ` About ${usd(qty * bid)}, at a bid of ${r.bid}.` : " No price is known now.";
  return `${r.mode === "live" ? REAL : ""}Sell ${sharesOf(r)} now${who && ` from ${who}`}?${about}`;
}

/** What Resume would do at this bid; null: only watch again. `bid`: read just now, or null. */
export function resumeQuestion(r: ExitRow, bid: number | null, who = ""): string | null {
  const [stop, target] = [Number(r.stop?.price), Number(r.target?.price)];
  const it = `${rowQty(r) ?? "it"}${who && ` from ${who}`}`;
  const real = r.mode === "live" ? REAL : "";
  if (bid === null) {
    const past = [stop > 0 ? `at or under your stop of ${r.stop!.price}` : null, target > 0 ? `at or over your target of ${r.target!.price}` : null].filter(Boolean).join(", or ");
    return `${real}No fresh price of ${r.symbol} now${r.bid ? ` (last read ${r.bid})` : ""}. If it is ${past}, Resume sells ${it} as soon as a price is read.`;
  }
  const at = (line: number, side: string) => (bid === line ? "at" : side);
  if (stop > 0 && bid <= stop) return `${real}${r.symbol} is ${pxText(bid)}, ${at(stop, "under")} your stop of ${r.stop!.price}. Resume sells ${it} now.`;
  if (target > 0 && bid >= target) return `${real}${r.symbol} is ${pxText(bid)}, ${at(target, "over")} your target of ${r.target!.price}. Resume sells ${it} now.`;
  return null;
}

/** A tap this soon after the buttons moved or changed was aimed at what was there before: a default. */
const SETTLE_MS = 1000;
const RESUME_PRICE_MS = 4000;
export const JUST_MOVED = "The buttons had just changed, so nothing was done. Look, then tap again.";

export interface ExitListOpts {
  rows: () => ExitRow[];
  /** The stock shown; null: every one. */
  symbol: () => string | null;
  /** The read these rows came from is a good one of now. */
  fresh: () => boolean;
  /** The last read left the rows out: these are older ones, and there may be others. */
  unread?: () => boolean;
  /** Said on a row that needs its owner: where its shares can be sold from. */
  sellAt?: (r: ExitRow) => string;
  /** The account a row is in, in words; "" where the broker has one. */
  who?: (r: ExitRow) => string;
  /** Reads the ticket again. */
  reread: () => void;
}

type Act = "stop" | "sell" | "resume" | "remove";
interface Line {
  r: ExitRow;
  el: HTMLElement;
  words: HTMLElement;
  acts: HTMLElement;
  btn: Record<Act, HTMLButtonElement>;
  ask: HTMLElement;
  told: HTMLElement;
  /** The state the row had, and has once its answer is read, when `told` was said: in any other it is old. */
  saidIn: { from: string; to: string } | null;
  /** The row a question was asked of, as it was then. */
  asked: string | null;
  busy: boolean;
  drawn: string;
}

const OFFERS: Record<ExitRow["status"], Act[]> = {
  waiting: ["remove"],
  on: ["sell", "remove"],
  selling: ["stop"],
  // The server sells for the owner only from a row it watches or sells.
  needs_you: ["resume", "remove"],
  sold: [],
  ended: [],
};

/** The stops and targets the server watches on this stock: what each does now, and what can be done with it. */
export function exitList(o: ExitListOpts): { el: HTMLElement; paint(): void; stop(): void } {
  const unread = h("div");
  const el = h("div", { class: "xl", role: "group", "aria-label": "Stops your server watches" }, unread);
  const lines = new Map<string, Line>();
  let gone = false;
  let stood = "";
  let movedAt = 0;

  /** Two brokers may number a row alike: what stood on one is never the other's. */
  const idOf = (r: ExitRow) => `${r.broker}:${r.id}`;
  const who = (r: ExitRow) => o.who?.(r) ?? "";
  const was = (r: ExitRow) => `${r.version}|${r.status}|${r.qty}`;
  const readNow = () => o.fresh() && o.unread?.() !== true;
  /** Which buttons there are, and how far down the list each row's are. */
  const places = () => {
    // From where the list itself is now: what lies over it may grow or go, and moves no button in it.
    const top = el.getBoundingClientRect().top;
    const down = (l: Line) => Math.round(l.acts.getBoundingClientRect().top - top);
    return JSON.stringify([...lines].map(([id, l]) => [id, OFFERS[l.r.status] ?? [], l.acts.hidden ? null : down(l)]));
  };
  const tell = (l: Line, said: HTMLElement | null, to: string = l.r.status) => {
    clear(l.told, said);
    l.saidIn = said && { from: l.r.status, to };
  };
  const close = (l: Line, why?: string) => {
    l.asked = null;
    l.ask.hidden = true;
    clear(l.ask);
    if (why) tell(l, note(why, "warn"));
  };
  /** What the owner's own tap opened or said moves nothing out from under the next one unseen. */
  const drawn = (l: Line) => (draw(l), (stood = places()));

  function tapped(l: Line, go: (l: Line) => void) {
    if (l.busy || gone) return;
    // A stop fires by itself: a tap on its way to one button must never press what came in its place.
    if (Date.now() - movedAt < SETTLE_MS) tell(l, note(JUST_MOVED, "warn"));
    else go(l);
    drawn(l);
  }

  async function act(l: Line, name: string, go: (r: ExitRow) => Promise<Got<{ exit: ExitRow }>>, now: ExitRow["status"][], done: string) {
    if (l.busy || gone) return;
    const r = l.r;
    l.busy = true;
    close(l);
    tell(l, note("Asking your server…"));
    drawn(l);
    const a = await within(go(r));
    l.busy = false;
    // Done only when the row that came back says so.
    const got = a.ok ? a.data.exit : null;
    const good = !!got && now.includes(got.status);
    // Stopped by its owner, and one sale may still go through: the row says so itself.
    const left = good && got.status === "needs_you" ? String(got.words || "One sale may still go through: look at your orders.") : null;
    const said = left !== null ? note(left, "warn") : good ? note(done, "good") : !a.ok && !a.unsure ? note(a.why, "bad") : note(`${a.ok ? "The answer does not say it is done" : bare(a.why)}. It is not known whether that was done. ${LOOK}`, "warn");
    if (gone || !l.el.isConnected) orderNotice(`${name} · ${named(r, who(r))}:`, said);
    else {
      tell(l, said, good ? got.status : l.r.status);
      drawn(l);
    }
    o.reread();
  }

  function ask(l: Line, question: string, yesWords: string, go: () => void) {
    if (l.busy || gone) return;
    const live = l.r.mode === "live";
    l.asked = was(l.r);
    tell(l, null);
    const no = h("button", { type: "button", onclick: () => (close(l), drawn(l)) }, "Keep");
    const yes = h(
      "button",
      {
        type: "button",
        class: live ? "primary real" : "primary",
        onclick: () =>
          tapped(l, () => {
            // Only what the question said is ever done.
            if (l.asked !== was(l.r)) return close(l, "It changed: look again.");
            go();
          }),
      },
      yesWords,
    );
    clear(l.ask, h("p", { class: live ? "note bad" : "note warn" }, question), h("div", { class: "xl-acts" }, no, yes));
    l.ask.hidden = false;
    drawn(l);
    no.focus({ preventScroll: true });
  }

  const askSell = (l: Line) => ask(l, sellQuestion(l.r, who(l.r)), "Yes, sell", () => void act(l, "Sell now", sellNow, ["selling", "sold"], `Your server is selling ${sharesOf(l.r)}.`));

  /** Resume at a price already through a line sells within seconds: that is asked first, at a bid read now. */
  async function resume(l: Line) {
    const r = l.r;
    const go = () => void act(l, "Resume", resumeExit, ["on", "waiting"], `Your server watches ${r.symbol} again.`);
    l.busy = true;
    tell(l, note("Reading the price…"));
    drawn(l);
    // The newest of the prices a stop is watched by, whichever broker sells it.
    const bid = sidePrice(priceNow(await readFresh(r.symbol, RESUME_PRICE_MS, "alpaca")), "sell");
    l.busy = false;
    if (gone || !l.el.isConnected) return;
    if (was(r) !== was(l.r)) return (tell(l, note("It changed: look again.", "warn")), void drawn(l));
    const q = resumeQuestion(r, bid, who(r));
    if (q === null) return go();
    ask(l, q, "Yes, resume", go);
  }

  const off = (r: ExitRow) => removeExit(r, "both");
  const does: Record<Act, [string, (l: Line) => void]> = {
    stop: ["Stop selling", (l) => void act(l, "Stop selling", off, ["ended", "sold", "needs_you"], `Stopped. A sale already at ${brokerWord(l.r.broker)} may still fill: look at your orders.`)],
    sell: ["Sell now", askSell],
    resume: ["Resume", (l) => void resume(l)],
    // Another account's stop on the same stock may still be on.
    remove: ["Remove", (l) => void act(l, "Remove", off, ["ended"], `Off: nothing sells ${l.r.symbol}${who(l.r) && ` in ${who(l.r)}`} for you now.`)],
  };

  function line(r: ExitRow): Line {
    const [words, ask, told] = [h("div", { class: "xl-words" }), h("div", { class: "xl-ask", hidden: true }), h("div", { class: "xl-told", "aria-live": "polite" })];
    // Made once, and each kept in its own place whatever the others do: Stop selling acts at once, so it shares its place with none.
    const btn = Object.fromEntries((Object.keys(does) as Act[]).map((a) => [a, h("button", { type: "button", class: `mini xl-b-${a}${a === "remove" ? " quiet" : ""}`, onclick: () => tapped(l, does[a][1]) }, does[a][0])])) as Record<Act, HTMLButtonElement>;
    const acts = h("div", { class: "xl-btns" }, btn.stop, btn.sell, btn.resume, btn.remove);
    const l: Line = { r, words, acts, btn, ask, told, el: h("div", {}, words, acts, ask, told), saidIn: null, asked: null, busy: false, drawn: "" };
    return l;
  }

  function draw(l: Line) {
    const r = l.r;
    const said = typeof r.words === "string" ? r.words : "";
    const watched = typeof r.watch_words === "string" && isOpen(r) && !said.includes(r.watch_words) ? r.watch_words : "";
    // As a read of now says it: an old "closed" keeps nobody from selling after the open.
    const shut = r.status === "on" && r.watch === "closed" && readNow();
    const opens = shut ? `Sell now works again ${reopens(r.watch_words) ?? "when trading opens"}.` : "";
    const ticket = r.status === "needs_you" ? (o.sellAt?.(r) ?? "To sell now, use SELL on the ticket.") : "";
    const old = isOpen(r) && !readNow() ? "As last read." : "";
    const warn = r.status === "needs_you" || unsold(r) !== null || (isOpen(r) && (r.watch === "not_checked" || r.watch === "halted" || secondTrade(r) !== null));
    const offers = OFFERS[r.status] ?? [];
    for (const [a, b] of Object.entries(l.btn) as [Act, HTMLButtonElement][]) {
      const on = offers.includes(a);
      b.classList.toggle("xl-away", !on);
      b.disabled = !on || l.busy || l.asked !== null || (a === "sell" && shut);
    }
    l.acts.hidden = !offers.length;
    const sentence = (w: string) => (w && !/[.!?]$/.test(w) ? `${w}.` : w);
    const all = [said, opens || ticket ? sentence(watched) : watched, opens, ticket, old].filter(Boolean).join(" ");
    const head = [isOpen(r) ? rowPrices(r) : r.symbol, who(r)].filter(Boolean).join(" · ");
    const sig = JSON.stringify([head, all, r.status, warn]);
    if (sig === l.drawn) return;
    l.drawn = sig;
    l.el.className = `xl-row xl-${r.status}${warn ? " xl-warn" : ""}`;
    clear(l.words, h("strong", {}, head), " ", h("span", { class: warn ? "warn" : "" }, all));
  }

  function paint() {
    if (gone) return;
    const sym = o.symbol();
    const rows = o.rows().filter((r) => sym === null || sameStock(r.symbol, sym));
    const seen = new Set<string>();
    for (const r of rows) {
      const id = idOf(r);
      seen.add(id);
      let l = lines.get(id);
      if (!l) {
        l = line(r);
        lines.set(id, l);
        el.append(l.el);
      }
      l.r = r;
      if (l.asked !== null && l.asked !== was(r)) close(l, "It changed: look again.");
      else if (l.saidIn && !l.busy) {
        if (r.status === l.saidIn.to) l.saidIn.from = l.saidIn.to;
        else if (r.status !== l.saidIn.from) tell(l, null);
      }
      draw(l);
    }
    // A line whose answer is awaited stays until it is in.
    for (const [id, l] of lines) if (!seen.has(id) && !l.busy) (l.el.remove(), lines.delete(id));
    const lost = o.unread?.() === true && sym !== "";
    const why = lost ? `${EXITS_UNREAD}: ${lines.size ? "these are the last ones read." : `there may be one${sym === null ? "" : ` on ${sym}`}.`}` : "";
    if (unread.textContent !== why) clear(unread, why ? note(why, "warn") : null);
    el.hidden = !lines.size && !lost;
    const now = places();
    if (now !== stood) [stood, movedAt] = [now, Date.now()];
  }

  el.hidden = true;
  return {
    el,
    paint,
    stop: () => {
      gone = true;
    },
  };
}

/** Where to sell a stock from while its broker's trading is off: the ticket sends nothing then. */
export const sellWhileOff = (b: ExitBroker, mode: ExitMode = "live") =>
  `To sell now, turn ${brokerWord(b)} ${mode} trading on and use SELL on the ticket${mode === "live" ? `, or sell in ${brokerWord(b)}'s own app` : ""}.`;
/** Where to sell a stock from that is in another account than the one shown: SELL there sells the shown one's. `pick`: its account by name, where it can be picked. */
export const sellElsewhere = (r: ExitRow, pick: string | null) =>
  `SELL here is for another account.${pick ? ` To sell now, pick ${pick} first.` : r.mode === "live" ? ` To sell now, use ${brokerWord(r.broker)}'s own app.` : ""}`;
const LEFT_READ_MS = 10_000;

/**
 * The LIVE stops still on while the broker's live trading is off: they go on selling, and no ticket or
 * tile shows them then. `show` takes the rows an answer named; null reads them.
 */
export function stopsLeft(broker: ExitBroker): { el: HTMLElement; show(rows: ExitRow[] | null): void; hide(): void } {
  let rows: ExitRow[] = [];
  let err: string | null = null;
  let on = false;
  let turn = 0;
  let going = false;
  let shown = "";
  let shownAt = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const list = exitList({ rows: () => rows, symbol: () => null, fresh: () => err === null, reread: () => void read(), sellAt: () => sellWhileOff(broker) });
  const head = h("div");
  const said = h("div", { "aria-live": "polite" });
  const all = h("button", { type: "button", class: "mini real", onclick: () => void offAll() }, "Turn off all") as HTMLButtonElement;
  const foot = h("p", { hidden: true });
  const el = h("div", { class: "xl-left", hidden: true }, head, list.el, foot, said);

  function paint() {
    const n = rows.length;
    clear(
      head,
      n ? note(`${n === 1 ? "This LIVE stop is" : `These ${n} LIVE stops are`} still on: your server still sells ${n === 1 ? "it" : "them"} with live trading off.`, "warn") : null,
      err === null ? null : note(`LIVE stops could not be read: ${bare(err)}. ${n ? "These are the last ones read." : "Some may still be on, and would still sell."}`, "warn"),
      err === null ? null : h("button", { type: "button", class: "mini", onclick: () => void read() }, "Try again"),
    );
    list.paint();
    // On the page only with something to turn off, and never put back under a finger.
    if (foot.hidden === n > 0) (foot.hidden = !n), clear(foot, n ? all : null);
    all.disabled = going;
    el.hidden = !on || (!n && err === null && !said.firstChild);
    const now = rows.map((r) => r.id).join();
    if (now !== shown) [shown, shownAt] = [now, Date.now()];
  }

  async function read() {
    clearTimeout(timer);
    const mine = ++turn;
    const a = await within(readLiveExits(broker));
    if (mine !== turn || !on) return;
    const whole = a.ok && Array.isArray(a.data.open);
    if (whole) rows = exitsOf({ exits: a.data.open }, broker).filter(isOpen);
    err = whole ? null : a.ok ? "the answer was not whole" : a.why;
    paint();
    // A stop fires by itself: what is listed is read again while it is on the page.
    if (el.isConnected && (rows.length || err !== null)) timer = setTimeout(() => el.isConnected && void read(), LEFT_READ_MS);
  }

  async function offAll() {
    if (going || !rows.length) return;
    // Only what stood there long enough to be read is ended.
    if (Date.now() - shownAt < SETTLE_MS) return clear(said, note(JUST_MOVED, "warn"));
    const named = rows;
    going = true;
    clear(said, note("Asking your server…"));
    paint();
    const a = await within(offAllExits(broker, "live", named.map((r) => r.id)));
    going = false;
    if (a.ok && Array.isArray(a.data.ended) && Array.isArray(a.data.left)) {
      const { ended } = a.data;
      rows = exitsOf({ exits: a.data.left }, broker).filter(isOpen);
      err = null;
      const gone = named.filter((r) => ended.includes(r.id)).map((r) => r.symbol);
      const still = rows.filter((r) => named.some((x) => x.id === r.id)).map((r) => `${r.symbol}${r.status === "selling" ? " is selling: Stop selling ends that" : " is still on"}`);
      clear(said, gone.length ? note(`Off: ${gone.join(", ")}. Nothing sells ${gone.length === 1 ? "it" : "them"} for you now.`, "good") : null, still.length ? note(`${still.join("; ")}.`, "warn") : null);
    } else {
      const lost = a.ok || a.unsure;
      clear(said, note(lost ? `${a.ok ? "The answer could not be read" : bare(a.why)}. It is not known whether they are off: look at the list.` : a.why, lost ? "warn" : "bad"));
    }
    paint();
    void read();
  }

  return {
    el,
    show(named) {
      if (!on) clear(said);
      on = true;
      if (named) {
        turn++;
        rows = named.filter(isOpen);
        err = null;
        paint();
      }
      void read();
    },
    hide() {
      on = false;
      turn++;
      clearTimeout(timer);
      rows = [];
      err = null;
      clear(said);
      paint();
    },
  };
}

export interface ProtectOpts {
  symbol: string;
  /** Where it may be: one account, or several to pick from. */
  places: ExitPlace[];
  start: ExitPlan | null;
  price?: () => number | null;
  qty?: () => number | null;
  /** Why it cannot be asked for now, or null. */
  may?: (at: ExitPlace) => string | null;
  /** What the owner should know of this Preview beside its own words. */
  beside?: (d: { qty: string; exit: ExitSaid }) => string[];
  /** On, as the server says. */
  started: (r: ExitRow) => void;
  /** Shut, or an answer that was not clear: read again. */
  shut: () => void;
  reread?: () => void;
}

const placeName = (p: ExitPlace) => [ticketName(p.broker, p.mode === "live"), p.name].filter(Boolean).join(" · ");

/** A stop or target for shares already held: Preview, then Turn on. */
export function protectPanel(o: ProtectOpts): { el: HTMLElement; focus(): void; stop(): void } {
  let gone = false;
  let at: ExitPlace | null = o.places.length === 1 ? o.places[0] : null;
  let ref: string | null = null;
  let gen = 0;
  let going = false;
  const out = h("div", { class: "xp-out", "aria-live": "polite" });
  const sums = h("p", { class: "small xe-sums" });
  const ed = planEditor({ prices: true, from: o.price, onChange: () => changed() });
  const look = h("button", { type: "button", onclick: () => void preview() }, "Preview") as HTMLButtonElement;
  const on = h("button", { type: "button", class: "primary", disabled: true, onclick: () => void start() }, "Turn on") as HTMLButtonElement;
  const x = h("button", { type: "button", class: "quiet", onclick: () => o.shut() }, "Close") as HTMLButtonElement;
  const picks = (o.places.length > 1 ? o.places : []).map((p) => ({ p, el: h("button", { type: "button", "data-mode": p.mode, "aria-pressed": "false", onclick: () => pick(p) }, placeName(p)) }));
  const el = h(
    "div",
    { class: "xp", role: "group", "aria-label": `Protect ${o.symbol}` },
    h("strong", {}, [`Protect ${o.symbol}`, o.places.length === 1 ? o.places[0].name : null].filter(Boolean).join(" · ")),
    picks.length ? h("div", { class: "seg", role: "group", "aria-label": "Account" }, ...picks.map((x) => x.el)) : null,
    ed.el,
    sums,
    // Over the buttons, in room that is always there: read first, and nothing moves when they come.
    out,
    h("div", { class: "xl-acts" }, look, on, x),
  );

  function shape() {
    for (const b of picks) b.el.setAttribute("aria-pressed", String(b.p === at));
    on.textContent = at?.mode === "live" ? "Turn on · LIVE" : "Turn on";
    on.className = at?.mode === "live" ? "primary real" : "primary";
    on.disabled = ref === null || going;
    look.disabled = going;
    const r = ed.read();
    sums.textContent = r.why ?? (r.plan ? planSums(r.plan, o.price?.() ?? null, o.qty?.() ?? null) : "");
  }
  /** Any change ends what was previewed: Turn on is only ever for the words shown. */
  function changed() {
    gen++;
    if (ref !== null) clear(out, note("Changed: preview again.", "warn"));
    ref = null;
    shape();
  }
  function pick(p: ExitPlace) {
    if (going || p === at) return;
    at = p;
    changed();
  }

  async function preview() {
    if (gone || going) return;
    changed();
    const r = ed.read();
    if (at === null) return clear(out, note(o.places.some((p) => p.name) ? "Pick the account first." : "Pick the account: paper or LIVE.", "warn"));
    if (r.why || !r.plan) return clear(out, note(r.why ?? "Pick a stop or a target first.", "warn"));
    const no = o.may?.(at) ?? null;
    if (no) return clear(out, note(no, "warn"));
    const g = gen;
    clear(out, note("Checking…"));
    const a = await within(previewExit(at, o.symbol, r.plan));
    if (gone || g !== gen) return;
    if (!a.ok) return clear(out, note(a.why, "bad"));
    const [d, e] = [a.data, exitSaid(a.data.exit)];
    const words = Array.isArray(d.words) && d.words.length ? d.words : (e?.words ?? []);
    if (!e || typeof d.ref !== "string" || !d.ref || !words.every((w) => typeof w === "string")) return clear(out, note("Your server's answer was not whole: nothing is on. Preview again.", "bad"));
    const lines = [...(o.beside?.({ qty: d.qty, exit: e }) ?? []).map((w) => note(w, "warn")), ...words.map((w) => h("p", { class: "small" }, w))];
    if (!e.on) return clear(out, note("Stops for real money are off: nothing would sell for you. Turn them on in Setup.", "warn"), ...lines);
    ref = d.ref;
    clear(out, ...lines);
    shape();
  }

  async function start() {
    const [p, to] = [ref, at];
    if (p === null || to === null || going || gone) return;
    const no = o.may?.(to) ?? null;
    if (no) {
      changed();
      return clear(out, note(no, "warn"));
    }
    // Posted once: whatever comes back, this ref is not used again.
    ref = null;
    going = true;
    shape();
    const a = await within(startExit(to.broker, p));
    going = false;
    const r = a.ok ? a.data.exit : null;
    const good = !!r && Number.isSafeInteger(r.id) && sameStock(String(r.symbol), o.symbol) && r.mode === to.mode && (!to.account || !r.account || r.account === to.account) && isOpen(r);
    const said = good
      ? note(`On: ${rowPrices(r)}.`, "good")
      : a.ok || a.unsure
        ? note(`${a.ok ? "The answer could not be read" : bare(a.why)}. It may be on. ${LOOK}`, "warn")
        : note(a.why, "bad");
    if (gone || !el.isConnected) orderNotice(`Protect ${o.symbol}${to.mode === "live" ? " · LIVE" : ""}:`, said);
    else {
      clear(out, said);
      shape();
    }
    if (good) o.started(r);
    else o.reread?.();
  }

  ed.set(o.start);
  shape();
  return {
    el,
    focus: () => ed.focus(),
    stop: () => {
      gone = true;
      gen++;
    },
  };
}
