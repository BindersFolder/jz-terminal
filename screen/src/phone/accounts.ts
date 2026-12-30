import "./accounts.css";
import { errorOf, get } from "../api";
import { money, price } from "../fmt";
import { availableWords, isOld, moneyMode, moneyStrip, onAccounts, shortName, signed, STALE_AFTER_S, stripSees, tone, type Acct, type Work } from "../money";
import { noPeriod, periodsOf, PERIODS, sinceWords } from "../periods";
import { isHeld, POLL_EVERY_MS, POLL_FOR_MS, REFRESH_AFTER_MS, sayLacks, stillReading } from "../pages/accounts";
import { clear, h } from "../ui";
import { SYMBOL_RE, type PhoneView } from "./views";

/** Builder defaults: how often the ages are drawn again, and how long after a finger lifts its tap can still land. */
export const AGES_EVERY_MS = 5_000;
export const TAP_LANDS_MS = 350;

type Part = HTMLElement | string | null;
/** uncounted: a card that only says what is missing, in no sum of the program's either. */
type Card = Acct & { uncounted?: boolean };

const line = (cls: string, ...parts: Part[]) => h("p", { class: `ph-sm ${cls}` }, ...parts);
/** What the figures above count and what they leave out, behind a "?" at the top right. */
const why = (about: string, ...notes: Part[]) => (notes.some(Boolean) ? h("details", { class: "ph-why" }, h("summary", { "aria-label": `About ${about}` }, "?"), ...notes) : null);
const side = (live: boolean) => h("b", { class: live ? "bad" : "cyan" }, live ? "LIVE · REAL MONEY" : "PAPER · DEMO");
const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
const words = (s: unknown) => String(s ?? "").replace(/_/g, " ").toLowerCase();
const number = (x: unknown): number | null => (typeof x === "number" && Number.isFinite(x) ? x : null);
const qty = (x: unknown) => (number(x) === null ? "?" : Math.abs(x as number).toLocaleString("en-US", { maximumFractionDigits: 8 }));
const nyDay = (ms: number) => new Date(ms).toLocaleDateString("en-US", { timeZone: "America/New_York" });

export function ago(s: number): string {
  const t = Math.max(0, Math.floor(s));
  if (t < 60) return `${t} s ago`;
  return t < 3600 ? `${Math.floor(t / 60)} min ago` : t < 172_800 ? `${Math.floor(t / 3600)} h ago` : `${Math.floor(t / 86_400)} days ago`;
}

const DAY_PL = "Day's P&L";
const OPEN_PL = "Open P&L";
const NO_DAY = "no day figure";
const dayRow = (a: Acct) => a.pnls.find((p) => p.key === "day");
/** After a day figure this program works out, as the full layout marks it: it is not the broker's own. */
const mark = (worked: boolean) => (worked ? " ≈" : "");
/** What such a figure counts. */
const COUNTS: Record<string, string> = { Alpaca: "change in account value, deposits included", Schwab: "the positions it lists now" };

/** The day's profit or loss as last read, or in words why there is none for today. */
export function dayOf(a: Acct, since_s: number): number | string {
  if (!a.read) return a.reading ? "being read now" : "not read";
  const d = number(dayRow(a)?.dollars);
  if (d === null) return NO_DAY;
  const at = Date.parse(a.read_at ?? "");
  return nyDay(at) === nyDay(at + ((a.age_s ?? 0) + since_s) * 1000) ? d : "last read on an earlier day";
}

/** The words for the marked day figures of these accounts; none when none is marked. */
function workedWords(accts: Acct[], since_s: number): HTMLElement | null {
  const worked = accts.filter((a) => dayRow(a)?.worked && typeof dayOf(a, since_s) === "number");
  if (!worked.length) return null;
  return line("ph-dim", [`${DAY_PL} ≈ is worked out here.`, ...[...new Set(worked.map((a) => a.broker))].flatMap((b) => (COUNTS[b] ? [`${b}: ${COUNTS[b]}.`] : []))].join(" "));
}

/** Webull gives its figure whole, and does not say what it counts. */
const webullWords = (accts: Acct[], since_s: number) =>
  accts.some((a) => a.broker === "Webull" && typeof dayOf(a, since_s) === "number") ? line("ph-dim", `Webull's ${DAY_PL} is its own figure.`) : null;

const periodRow = (cls: string, label: string, dollars: number, worked: boolean, note: string) =>
  h("div", { class: `ph-row ph-span ${cls}` }, h("span", { class: cls ? "" : "ph-dim" }, label), h(cls ? "b" : "span", { class: `ph-gap ${tone(dollars)}` }, signed(dollars) + mark(worked)), note ? h("span", { class: "ph-sm ph-dim" }, note) : null);

/** Alpaca's day figure has deposits in it; its longer ones do not. */
const depositWords = (labels: string[]) => line("ph-dim", `Alpaca deposits and withdrawals are not in ${labels.join(", ")}.`);

/** Week's, Month's and Year's P&L of the live accounts that have them, and the words that name the others. */
function periodTotals(live: Card[]): { rows: Part[]; notes: Part[] } {
  if (!live.some((a) => a.read && a.periods)) return { rows: [], notes: [] };
  const rows: Part[] = [];
  const notes: Part[] = [];
  const days = new Set<string>();
  const left = new Map<string, string[]>();
  const alpaca: string[] = [];
  for (const label of PERIODS) {
    const all = live.map((a) => ({ a, name: shortName(a), p: a.periods?.find((p) => p.label === label) }));
    const has = all.flatMap(({ a, name, p }) => (p ? [{ a, name, p }] : []));
    const covers = has.map(({ a, p }) => `${a.key} ${p.from}`).join();
    if (!has.length || days.has(covers)) continue;
    days.add(covers);
    const since = has.map(({ p }) => sinceWords(p));
    const same = since.every((w) => w === since[0]);
    rows.push(periodRow("ph-day", label, has.reduce((x, { p }) => x + p.dollars, 0), has.some(({ p }) => p.worked), same ? since[0] : ""));
    if (!same) notes.push(line("ph-dim", `${label}: ${has.flatMap(({ name, p }) => (sinceWords(p) ? [`${name} ${sinceWords(p)}`] : [])).join("; ")}.`));
    if (has.some(({ a }) => a.broker === "Alpaca")) alpaca.push(label);
    const out = all.filter(({ p }) => !p).map(({ a, name }) => `${name} (${a.periods_why ?? "no days kept yet"})`).join(", ");
    if (out) left.set(out, [...(left.get(out) ?? []), label]);
  }
  if (!rows.length) notes.push(line("ph-dim", `No ${PERIODS[0]}: ${live.map((a) => `${shortName(a)} (${a.periods_why ?? "no days kept yet"})`).join(", ")}.`));
  return { rows, notes: [...notes, alpaca.length ? depositWords(alpaca) : null, ...[...left].map(([names, labels]) => line("ph-dim", `Not in ${labels.join(", ")}: ${names}.`))] };
}

const worth = (a: Acct) => (a.read ? number(a.figures.find((f) => f.key === "equity")?.value) : null);

/** What one side can buy with; the two sides are never added up. */
const available = (accts: Card[], since_s: number): HTMLElement | null =>
  accts.some((a) => number(a.available) !== null) ? h("div", { class: "ph-row ph-avail" }, h("span", { class: "ph-dim" }, "Available"), h("span", { class: "ph-gap" }, availableWords(accts, since_s).replace(/^available /, ""))) : null;

/** Real money only: what the accounts are worth, then the day's profit or loss under its own name, with every live account either leaves out named. */
function total(accts: Card[], since_s: number): HTMLElement {
  const live = accts.filter((a) => a.live && !a.uncounted);
  const worked = workedWords(live, since_s);
  const days: number[] = [];
  const left = new Map<string, string[]>();
  const old: string[] = [];
  for (const a of live) {
    const d = dayOf(a, since_s);
    if (typeof d === "number") days.push(d);
    else left.set(d, [...(left.get(d) ?? []), shortName(a)]);
    if ((typeof d === "number" || worth(a) !== null) && isOld(a, since_s)) old.push(`${shortName(a)}, read ${ago((a.age_s ?? 0) + since_s)}`);
  }
  const valued = live.filter((a) => worth(a) !== null);
  const value = valued.reduce((x, a) => x + worth(a)!, 0);
  const none = live.filter((a) => !valued.includes(a)).map(shortName);
  const day = days.reduce((x, y) => x + y, 0);
  const periods = periodTotals(live);
  return h(
    "section",
    { class: "ph-total", "aria-label": "Real money" },
    side(true),
    h("b", { class: `ph-sum ${valued.length ? "" : "ph-dim"}` }, valued.length ? money(value) : !live.length ? "No live account" : live.some((a) => !a.read && a.reading) || !live.some((a) => a.read) ? "Not read yet" : "No value given"),
    valued.length ? line("ph-dim", `in ${none.length ? `${valued.length} of ` : ""}${count(live.length, "live account")}`) : null,
    live.length ? h("div", { class: "ph-row ph-day" }, h("span", {}, DAY_PL), h("b", { class: `ph-gap ${days.length ? tone(day) : "ph-dim"}` }, days.length ? signed(day) + mark(worked !== null) : "No figure")) : null,
    ...periods.rows,
    available(live, since_s),
    old.length ? line("ph-warn", `Old: ${old.join("; ")}.`) : null,
    why(
      "these sums",
      valued.length && none.length ? line("ph-dim", `No value from ${none.join(", ")}.`) : null,
      webullWords(live, since_s),
      worked,
      left.size ? line("ph-dim", `Not in ${DAY_PL}: ${[...left].map(([words, names]) => `${names.join(", ")} (${words})`).join("; ")}.`) : null,
      ...periods.notes,
    ),
  );
}

const paperHead = (accts: Card[], since_s: number) => h("div", { class: "ph-total ph-paper" }, side(false), available(accts, since_s));

function position(a: Acct, p: any, k: string, old: boolean): HTMLElement {
  const sym = String(p.symbol ?? "").trim();
  const stock = a.kind === "stock" && !/\d|^\//.test(sym);
  // Both are the server's: it knows how many shares an option stands for, and gives neither where the broker does not say.
  const pl = number(p.pl);
  const cost = Math.abs(number(p.cost) ?? 0);
  const pct = pl !== null && cost > 0 ? (pl / cost) * 100 : null;
  const held = `${Number(p.qty) < 0 ? "short " : ""}${qty(p.qty)}${number(p.avg) === null ? ", average not given" : ` at ${price(p.avg)}`}`;
  const at = number(p.price) !== null ? `now ${price(p.price)}` : number(p.value) !== null ? `worth ${money(p.value)}` : "no price given";
  // A value with no price: the server does not know what one share of it is.
  const unknown = number(p.price) === null && number(p.value) !== null;
  const now = pl === null && (!stock || unknown) ? `${at}, no profit given for this` : at;
  const parts = [
    h("span", { class: "ph-held" }, h("span", { class: "ph-sym" }, sym), " ", held),
    h("span", { class: `ph-pl ${pl === null ? "ph-dim" : tone(pl)}` }, pl === null ? "" : signed(pl)),
    h("span", { class: "ph-sm ph-dim" }, now),
    h("span", { class: `ph-pl ph-sm ${pl === null ? "ph-dim" : tone(pl)}` }, pct === null ? "" : `${pct < 0 ? "−" : "+"}${Math.abs(pct).toFixed(2)}%`),
  ];
  const cls = `ph-li ph-pos${old ? " is-old" : ""}`;
  return stock && SYMBOL_RE.test(sym)
    ? h("button", { type: "button", class: cls, "data-k": k, "data-sym": sym }, ...parts, h("span", { class: "ph-go", "aria-hidden": "true" }, "›"))
    : h("div", { class: cls, "data-k": k }, ...parts);
}

function order(w: Work, k: string): HTMLElement {
  const kind = words(w.kind);
  const at = number(w.price) !== null ? `${kind} ${price(w.price)}` : kind === "market" ? kind : `${kind}, price not given`;
  const more = [words(w.status), (number(w.filled) ?? 0) > 0 ? `${qty(w.filled)} filled` : "", typeof w.id === "number" ? "" : "cancel it at the broker"];
  const side = words(w.side);
  return h("div", { class: "ph-li", "data-k": k }, h("span", {}, `${side.charAt(0).toUpperCase()}${side.slice(1)} ${qty(w.qty)} `, h("b", {}, String(w.symbol)), `, ${at}`), h("span", { class: "ph-sm ph-dim" }, more.filter(Boolean).join(", ")));
}

/** A read of its own is said with its own age. */
function readAt(what: string, a: Acct, age: number | null | undefined, since_s: number): HTMLElement | null {
  if (typeof age !== "number" || age === a.age_s) return null;
  const s = age + since_s;
  return s > STALE_AFTER_S ? line("ph-warn", `${what} are old: read ${ago(s)}`) : line("ph-dim", `${what} read ${ago(s)}`);
}

function card(a: Acct, since_s: number, i: number): HTMLElement {
  const old = isOld(a, since_s);
  const day = dayOf(a, since_s);
  const open = a.pnls.find((p) => p.key === "open" && number(p.dollars) !== null);
  const age = ago((a.age_s ?? 0) + since_s);
  const periods = a.read ? periodsOf(a) : [];
  const lacks = noPeriod(a);
  const name = [shortName(a).slice(a.broker.length).trim(), a.read ? (old ? `old: read ${age}` : `read ${age}`) : "not read", a.reading ? "reading now" : ""];
  const pair = (k: string, v: number | null) => h("div", { class: "ph-row" }, h("span", { class: "ph-dim" }, k), h("span", { class: `ph-gap ${v === null ? "ph-dim" : ""}` }, v === null ? "not given" : money(v)));
  const oldRows = (a.positions_age_s ?? a.age_s ?? 0) + since_s > STALE_AFTER_S;
  // Worked out from the positions, it is as old as they are.
  const openOld = open?.worked === true && oldRows;
  const longs = /long (stock )?positions only/.test(a.positions_src);
  const rows = a.read && a.positions_read ? a.positions : [];
  const working = a.read && a.working_read ? (a.working ?? []) : [];
  const sent = a.orders?.working ?? 0;
  const heldAt = a.positions_read ? readAt("Positions", a, a.positions_age_s, since_s) : null;
  const workingAt = a.working_read ? readAt("Orders", a, a.working_age_s, since_s) : null;
  // What has no rows is said in words under them.
  const said = [
    ...(!a.read
      ? []
      : !a.positions_read
        ? [line("ph-warn", "Positions not read")]
        : [rows.length ? null : heldAt, rows.length ? null : line("ph-dim", longs ? "No long positions" : "Nothing held")]),
    ...(a.read && a.working_read
      ? working.length
        ? []
        : [workingAt, line("ph-dim", "No working orders")]
      : a.orders && (a.read || sent)
        ? [line(sent ? "ph-warn" : "ph-dim", `${sent ? count(sent, "working order") : "No working orders"} from this program. Orders placed elsewhere are not read here.`)]
        : [a.read ? line("ph-warn", "Working orders not read") : null]),
    a.held_why && a.held_why !== a.problem ? line("ph-dim", a.held_why) : null,
  ];
  return h(
    "section",
    { class: `ph-card ph-acct${old ? " is-old" : ""}`, "data-k": `${i}`, "aria-label": `${shortName(a)}, ${words(moneyMode(a))}` },
    h(
      "div",
      { class: "ph-in" },
      h(
        "div",
        { class: "ph-row" },
        h("b", { class: "ph-broker" }, a.broker),
        h("span", { class: `ph-tag ${a.live ? "is-live" : "is-paper"}` }, moneyMode(a)),
      ),
      // One never read is a warning only while it holds something.
      line(a.reading || (a.read ? !old : !isHeld(a)) ? "ph-dim" : "ph-warn", name.filter(Boolean).join(" · ")),
      a.problem ? line(a.read || isHeld(a) ? "ph-warn" : "ph-dim", a.problem) : null,
      a.blocked ? line("ph-warn", a.blocked) : null,
      a.read ? pair("Account value", worth(a)) : null,
      a.read ? h("div", { class: "ph-row" }, h("span", { class: "ph-dim" }, DAY_PL), h("span", { class: `ph-gap ${typeof day === "number" ? tone(day) : "ph-dim"}` }, typeof day === "number" ? signed(day) + mark(dayRow(a)?.worked === true) : day === NO_DAY ? "not given" : day)) : null,
      ...periods.map((p) => periodRow("", p.label, p.dollars, p.worked, sinceWords(p))),
      a.read && open ? h("div", { class: "ph-row" }, h("span", { class: "ph-dim" }, OPEN_PL), h("span", { class: `ph-gap ${openOld ? "ph-dim" : tone(open.dollars)}` }, signed(open.dollars) + mark(open.worked === true) + (openOld ? `, ${ago((a.positions_age_s ?? a.age_s ?? 0) + since_s)}` : ""))) : null,
      a.read ? pair("Can buy with", number(a.available)) : null,
      a.read && worth(a) === null && a.cash !== a.available && number(a.cash) !== null ? pair("Cash", a.cash) : null,
      why(
        shortName(a),
        lacks ? line("ph-dim", lacks) : null,
        // A live account's words stand under the sum it is in.
        a.live ? null : webullWords([a], since_s),
        a.live ? null : workedWords([a], since_s),
        !a.live && a.broker === "Alpaca" && periods.length ? depositWords(periods.map((p) => p.label)) : null,
        a.read && open?.worked ? line("ph-dim", `${OPEN_PL} ≈ is worked out here: price less average cost, times what is held.`) : null,
        a.note ? line("ph-dim", a.note) : null,
        longs ? line("ph-dim", a.broker === "Alpaca" ? "Shorts and coins are not listed here." : "Shorts are not listed here.") : null,
      ),
    ),
    rows.length && heldAt ? h("div", { class: "ph-in" }, heldAt) : null,
    ...rows.map((p, n) => position(a, p, `${i} ${p.symbol} ${rows.findIndex((x) => x.symbol === p.symbol) === n ? "" : n}`, oldRows)),
    working.length
      ? h("div", { class: "ph-in" }, h("div", { class: "ph-row" }, h("b", {}, "Working orders"), working.some((w) => typeof w.id === "number") ? h("span", { class: "ph-gap ph-sm ph-dim" }, "Cancel in Trade") : null), workingAt)
      : null,
    ...working.map((w, n) => order(w, `${i} order ${n}`)),
    said.some(Boolean) ? h("div", { class: "ph-in" }, ...said) : null,
  );
}

/** Makes `old` say what `next` says, keeping every element that can stay. */
export function morph(old: Element, next: Element): void {
  if (old.isEqualNode(next)) return;
  if (old.tagName !== next.tagName) return old.replaceWith(next);
  // What the finger opened stays open.
  for (const { name } of [...old.attributes]) if (!next.hasAttribute(name) && name !== "open") old.removeAttribute(name);
  for (const { name, value } of [...next.attributes]) if (old.getAttribute(name) !== value) old.setAttribute(name, value);
  const was = [...old.childNodes];
  const now = [...next.childNodes];
  now.forEach((n, i) => {
    const o = was[i];
    if (!o) old.append(n);
    else if (o instanceof Element && n instanceof Element) morph(o, n);
    else if (o instanceof Text && n instanceof Text) o.data !== n.data && (o.data = n.data);
    else o.replaceWith(n);
  });
  for (const o of was.slice(now.length)) o.remove();
}

/** Notes the row at the top of the view; the function it gives puts that row back there. */
function place(scroller: HTMLElement, list: HTMLElement): () => void {
  const top = (r: Element) => r.getBoundingClientRect().top;
  const rows = () => [...list.querySelectorAll<HTMLElement>("[data-k]")];
  const at = scroller.scrollTop > 0 ? rows().find((r) => top(r) >= top(scroller)) : undefined;
  if (!at) return () => {};
  const key = at.dataset.k;
  const was = top(at);
  return () => {
    const row = rows().find((r) => r.dataset.k === key);
    if (row && top(row) !== was) scroller.scrollTop += top(row) - was;
  };
}

/** When this window last asked the brokers for new readings: a tab opened again soon after shows the kept ones. */
let asked = -Infinity;

export const accountsView: PhoneView = (root, to) => {
  let accts: Acct[] = [];
  let at = 0;
  let failed = "";
  let reading = false;
  let ended = false;
  let down = false;
  let lift: ReturnType<typeof setTimeout> | undefined;
  let poll: ReturnType<typeof setTimeout> | undefined;

  const when = h("span", { class: "ph-gap ph-sm ph-dim" });
  const again = h("button", { type: "button", class: "ph-again", onclick: () => void read(true) }, "Refresh") as HTMLButtonElement;
  const said = h("p", { class: "ph-sm ph-warn", role: "status" });
  const list = h("div", { class: "ph-stack" });

  const draw = () => {
    if (ended) return;
    const since = Math.max(0, (Date.now() - at) / 1000);
    again.disabled = reading || Date.now() - asked < REFRESH_AFTER_MS;
    when.textContent = reading ? "reading…" : at ? `checked ${ago(since)}` : "";
    // Only what moves no row under the finger.
    if (down) return;
    said.hidden = !failed;
    said.textContent = failed && `Could not read the accounts just now: ${/[.?!]$/.test(failed) ? failed : `${failed}.`}${at ? ` What follows is from ${ago(since)}.` : ""}`;
    const shown = accts.filter((a) => !a.hidden);
    const back = place(root, list);
    morph(
      list,
      h(
        "div",
        { class: "ph-stack" },
        ...(at
          ? [
              total(shown, since),
              ...shown.flatMap((a, i) => (!a.live && shown[i - 1]?.live !== false ? [paperHead(shown.filter((x) => !x.live), since), card(a, since, i)] : [card(a, since, i)])),
              line("ph-dim", "IBKR is not on this page."),
            ]
          : [failed ? null : line("ph-dim", "Reading the accounts…")]),
      ),
    );
    back();
  };

  async function read(brokers: boolean) {
    if (brokers) {
      asked = Date.now();
      reading = true;
      draw();
    }
    const r = await get(`/api/accounts${brokers ? "?read=1" : ""}`);
    if (ended) return;
    if (brokers) reading = false;
    const e = errorOf(r) ?? (Array.isArray(r.data?.accounts) ? null : "the answer could not be used");
    if (e) {
      failed = e;
      draw();
    } else stripSees(r.data);
  }

  clear(root, h("div", { class: "ph-row ph-top" }, h("h1", {}, "Accounts"), when, again), said, list);
  // The strip asks for the kept readings and hands them to every listener of onAccounts.
  const feed = document.querySelector(".money-strip") ? null : h("div", { hidden: true }, moneyStrip());
  if (feed) root.append(feed);

  const stop = onAccounts(
    (all, t) => {
      accts = [...all.filter((a) => a.live), ...all.filter((a) => !a.live)];
      sayLacks(accts);
      at = t;
      failed = "";
      clearTimeout(poll);
      if (stillReading(all) && Date.now() < asked + POLL_FOR_MS) poll = setTimeout(() => document.hidden || void read(false), POLL_EVERY_MS);
      draw();
    },
    () => {
      failed ||= "the last check did not come through";
      draw();
    },
  );
  const ages = setInterval(() => document.hidden || draw(), AGES_EVERY_MS);
  const back = () => {
    // A finger lifted while the page was away is never told of here.
    clearTimeout(lift);
    down = false;
    if (!document.hidden) void read(false);
  };
  const press = () => {
    down = true;
    clearTimeout(lift);
  };
  const up = (e: Event) => {
    if ((e as TouchEvent).touches?.length) return;
    clearTimeout(lift);
    lift = setTimeout(() => {
      down = false;
      draw();
    }, TAP_LANDS_MS);
  };
  list.addEventListener("touchstart", press, { passive: true });
  list.addEventListener("mousedown", press);
  list.addEventListener("click", (e) => {
    const sym = (e.target as Element).closest<HTMLElement>("[data-sym]")?.dataset.sym;
    if (sym) to.trade(sym);
  });
  const LIFTS = ["touchend", "touchcancel", "mouseup"];
  for (const t of LIFTS) window.addEventListener(t, up);
  document.addEventListener("visibilitychange", back);

  if (Date.now() - asked >= REFRESH_AFTER_MS) void read(true);
  else void read(false);

  return () => {
    ended = true;
    stop();
    feed?.remove();
    clearInterval(ages);
    clearTimeout(poll);
    clearTimeout(lift);
    for (const t of LIFTS) window.removeEventListener(t, up);
    document.removeEventListener("visibilitychange", back);
  };
};
