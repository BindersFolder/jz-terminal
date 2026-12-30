import "./daytrade.css";
import { get, errorOf } from "../api";
import { h, clear, note, num, hint } from "../ui";
import { windowMode, openWindow, HOLDINGS_SIZE } from "../windows";
import { say } from "../notices";
import { BUCKETS, follow, subAccounts, maskedOf, viewUrl, type Bucket, type BucketId } from "./buckets";
import { loadKept, sendToTile, OFF_WORDS } from "./page";
import { checkTile } from "./tile";

export const KEPT_HOLDINGS = "daytrade.holdings";
/** A read older than this is marked stale. */
export const STALE_MS = 30_000;
/** The accounts Holdings shows. */
export const HELD_BUCKETS: Bucket[] = BUCKETS.filter((b) => b.broker === "alpaca" || b.broker === "webull");
const HELP =
  "What each Alpaca and Webull account whose ticket is on in Setup holds, asked of that ticket's own view every 10 seconds, the same read the tiles use. $ and % are worked out from average, last and shares. A read is marked stale 30 seconds after it first reached this window, counted by this window's own timer, or at once when the view says its positions are not current or the read failed. The total says what it counts and leaves out. A symbol listed on more than one line is shown on each and flagged, never added together. The views list long positions only. Click a symbol to put it in the day-trade tile picked under To tile (that ends an unsent Preview in that tile). Nothing here sends, changes or cancels an order. Which accounts show, the tile and this window's size are kept in this browser.";

export interface Line {
  symbol: string;
  /** Negative for a short. */
  qty: number;
  avg: number | null;
  last: number | null;
  pl: number | null;
  plPct: number | null;
  src: string;
  lastSrc: string;
  /** Said when the account lists this symbol on more than one line. */
  flag: string | null;
}

const n = (x: unknown): number | null => {
  const v = typeof x === "string" && x.trim() !== "" ? Number(x) : typeof x === "number" ? x : NaN;
  return Number.isFinite(v) ? v : null;
};

/** The holdings a ticket's view lists, one line per listed row. */
export function linesOf(b: Bucket, v: any): Line[] {
  if (!v) return [];
  const rows = ((v.positions ?? []) as any[]).map((p) => ({ p, qty: n(p.qty) ?? 0 })).filter(({ qty }) => qty !== 0);
  const bySymbol = new Map<string, number[]>();
  for (const { p, qty } of rows) {
    const s = String(p.symbol ?? "").toUpperCase();
    bySymbol.set(s, [...(bySymbol.get(s) ?? []), qty]);
  }
  return rows.map(({ p, qty }) => {
    const symbol = String(p.symbol ?? "").toUpperCase();
    const src = String(p.src ?? `${b.name} positions`);
    const qs = bySymbol.get(symbol) ?? [];
    const flag = qs.length < 2 ? null : qs.some((q) => q > 0) && qs.some((q) => q < 0) ? "long and short both held" : `listed on ${qs.length} lines`;
    const avg = n(p.avg_cost);
    const last = n(p.current_price);
    const pl = avg !== null && last !== null ? (last - avg) * qty : null;
    const cost = avg !== null ? Math.abs(avg * qty) : null;
    const plPct = pl !== null && cost ? (pl / cost) * 100 : null;
    return { symbol, qty, avg, last, pl, plPct, src, lastSrc: `${b.broker === "webull" ? "Webull's last price for the position" : "market value ÷ shares"}, from ${src}`, flag };
  });
}

export interface Sum {
  pl: number | null;
  plPct: number | null;
  /** Lines without an average or a last, left out of $ and %. */
  left: number;
}

/** $ and % over the lines that have them. */
export function sumOf(lines: Line[]): Sum {
  const priced = lines.filter((l) => l.pl !== null && l.avg !== null);
  const pl = priced.length ? priced.reduce((s, l) => s + l.pl!, 0) : null;
  const cost = priced.reduce((s, l) => s + Math.abs(l.avg! * l.qty), 0);
  return { pl, plPct: pl !== null && cost ? (pl / cost) * 100 : null, left: lines.length - priced.length };
}

/** Positions the view has not read: not current, and no read time or a problem. */
export function notRead(v: any): boolean {
  return !!v && v.positions_fresh === false && (!v.read_at || !!v.problem);
}

/** When the broker was read, as the view says; for showing only. */
export function readTime(v: any): number | null {
  const t = v?.read_at ? Date.parse(String(v.read_at)) : NaN;
  return Number.isFinite(t) ? t : null;
}

/** Time since a read first reached this window, by this window's own timer. */
export function ageOf(seenAt: number | null, now = performance.now()): number | null {
  return seenAt === null ? null : Math.max(0, now - seenAt);
}

/** The switches read now; one that could not be read keeps what it was and is named. */
async function readSwitches(prev: BucketId[]): Promise<{ open: BucketId[]; unread: string[] }> {
  const rs = await Promise.all(HELD_BUCKETS.map((b) => get(b.switchPath)));
  const open: BucketId[] = [];
  const unread: string[] = [];
  HELD_BUCKETS.forEach((b, i) => {
    const err = errorOf(rs[i]);
    if (err) {
      unread.push(`${b.name} (${err})`);
      if (prev.includes(b.id)) open.push(b.id);
    } else if (rs[i].data?.on === true) open.push(b.id);
  });
  return { open, unread };
}

export const money = (x: number | null): string => (x === null ? "—" : `${x < 0 ? "−" : "+"}$${Math.abs(x).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`);
export const pct = (x: number | null): string => (x === null ? "—" : `${x < 0 ? "−" : "+"}${Math.abs(x).toFixed(2)}%`);
const price = (x: number | null): string => (x === null ? "—" : x.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 4 }));
const shares = (q: number): string => `${q < 0 ? "short " : ""}${Math.abs(q).toLocaleString("en-US", { maximumFractionDigits: 6 })}`;
const tone = (x: number | null) => (x === null || x === 0 ? "" : x > 0 ? "up" : "down");

export function clock(t: number | string | null): string {
  if (t === null) return "never";
  const d = new Date(t);
  if (Number.isNaN(d.getTime())) return String(t);
  return d.toLocaleTimeString("en-US", { timeZone: "America/New_York", hour12: false });
}

interface KeptHoldings {
  hidden: string[];
  tile: number;
}

export function loadHoldings(): KeptHoldings {
  try {
    const v = JSON.parse(localStorage.getItem(KEPT_HOLDINGS) ?? "null");
    const hidden = Array.isArray(v?.hidden) ? v.hidden.filter((x: unknown) => typeof x === "string").slice(0, 50) : [];
    const tile = Number.isInteger(v?.tile) && v.tile >= 0 && v.tile < 8 ? v.tile : 0;
    return { hidden, tile };
  } catch {
    return { hidden: [], tile: 0 };
  }
}

function keepHoldings(k: KeptHoldings) {
  try {
    localStorage.setItem(KEPT_HOLDINGS, JSON.stringify(k));
  } catch {
    // kept in this browser only
  }
}

interface Acct {
  key: string;
  b: Bucket;
  sub: string;
  words: string;
  v: any;
  err: string | null;
  /** The read time last seen, and when it first reached this window by its own timer. */
  seen: string | null;
  seenAt: number | null;
  heard: boolean;
  /** Its ticket's account list could not be read: listed again at the next minute. */
  unlisted: boolean;
  stop: (() => void) | null;
  el: HTMLElement;
  stale: boolean;
}

const SRC_TOTAL = "computed: the sum of the rows above";

function offView(root: HTMLElement, words: string) {
  clear(root, note(words, "warn"), h("a", { class: "button", href: "/setup?tab=brokers", "data-nav": "1" }, "Setup"));
}

/** The Holdings window: read only, from the tickets' own views. */
export async function holdingsPage(root: HTMLElement) {
  const gate = await get("/api/daytrade");
  if (errorOf(gate)) return offView(root, gate.status === 404 ? OFF_WORDS : String(errorOf(gate)));
  const kept = loadHoldings();
  let sw = await readSwitches([]);
  let open: BucketId[] = sw.open;
  let accts: Acct[] = [];
  let ended = false;

  const shows = h("div", { class: "hd-shows", role: "group", "aria-label": "Accounts shown" });
  const said = h("span", { class: "small dim", "aria-live": "polite" });
  const tileSel = h("select", { class: "hd-tile", "aria-label": "Tile a clicked symbol goes to" }) as HTMLSelectElement;
  const list = h("div", { class: "hd-list" });
  const saySwitches = () => {
    if (sw.unread.length && accts.length) say("holdings.switch", `Switch not read, shown as before: ${sw.unread.join(", ")}`, { still: () => !ended && root.isConnected && sw.unread.length > 0 });
  };
  const total = h("div", { class: "hd-total" });

  function fillTiles() {
    const k = loadKept();
    clear(tileSel, ...Array.from({ length: k.layout }, (_, i) => h("option", { value: String(i), selected: i === kept.tile }, `Tile ${i + 1}${k.tiles[i].symbol ? ` (${k.tiles[i].symbol})` : ""}`)));
    if (kept.tile >= k.layout) tileSel.value = "0";
  }
  tileSel.addEventListener("change", () => {
    kept.tile = Number(tileSel.value) || 0;
    keepHoldings(kept);
  });
  fillTiles();

  const hidden = (a: Acct) => kept.hidden.includes(a.key);

  function staleNow(a: Acct): boolean {
    if (a.err || a.v?.problem || notRead(a.v)) return true;
    if (a.v && a.v.positions_fresh === false) return true;
    const age = ageOf(a.seenAt);
    return age === null || age > STALE_MS;
  }

  /** Its numbers can be counted: positions were read, even if a later read failed. */
  const counted = (a: Acct) => !!a.v && Array.isArray(a.v.positions) && !notRead(a.v);

  function heard(a: Acct, v: any, err: string | null) {
    if (ended) return;
    a.heard = true;
    a.v = v;
    a.err = err;
    const at = v?.read_at ? String(v.read_at) : null;
    if (!err && at !== a.seen) {
      a.seen = at;
      a.seenAt = at === null ? null : performance.now();
    }
    paint(a);
    paintTotal();
  }

  function startRead(a: Acct) {
    if (a.stop || hidden(a)) return;
    a.stop = follow(a.b, a.sub, (v, err) => heard(a, v, err));
  }

  function stopRead(a: Acct) {
    a.stop?.();
    a.stop = null;
  }

  function send(symbol: string) {
    if (!symbol || checkTile({ symbol }).symbol !== symbol) {
      said.textContent = ` ${symbol} cannot go to a tile.`;
      return;
    }
    const tile = Number(tileSel.value) || 0;
    sendToTile(symbol, tile);
    said.textContent = ` ${symbol} is in tile ${tile + 1}.`;
    fillTiles();
  }

  function paint(a: Acct) {
    a.stale = staleNow(a);
    const name = h("span", { class: a.b.live ? "hd-name real" : "hd-name" }, a.b.name, a.words ? ` ${a.words}` : "");
    if (!a.heard) return void clear(a.el, h("div", { class: "hd-head" }, name), note("Reading…"));
    const lines = linesOf(a.b, a.v);
    const readAt = readTime(a.v);
    const why = a.err ?? a.v?.problem ?? null;
    const unread = notRead(a.v);
    const head = h(
      "div",
      { class: "hd-head" },
      name,
      a.stale ? h("span", { class: "hd-stale" }, readAt === null || unread ? "not read yet" : `stale, as of ${clock(readAt)}`) : h("span", { class: "small dim" }, clock(readAt)),
    );
    const words = `${a.b.name}${a.words ? ` ${a.words}` : ""} could not be read: ${why}`;
    const problem = why ? note(words, "bad") : null;
    const notYet = h("p", { class: "small dim" }, "Positions not read yet.");
    if (!a.v || !Array.isArray(a.v.positions)) return void clear(a.el, head, problem, a.v ? notYet : null);
    if (!lines.length && unread) return void clear(a.el, head, problem, notYet);
    // Nothing held at the last read: the mark in the head is enough, and why is said once.
    const once = problem !== null && !lines.length;
    if (once && !hidden(a)) say("holdings.not-read", words, { still: () => a.el.isConnected && !hidden(a) && !!(a.err ?? a.v?.problem) });
    const s = sumOf(lines);
    const rows = lines.map((l) =>
      h(
        "tr",
        {},
        h("td", {}, h("button", { type: "button", class: "hd-sym", "aria-label": `Put ${l.symbol} in a day-trade tile`, onclick: () => send(l.symbol) }, l.symbol), l.flag ? h("span", { class: "hd-stale" }, ` ${l.flag}`) : null),
        h("td", { class: l.qty < 0 ? "down" : "" }, num(shares(l.qty), l.src)),
        h("td", {}, num(price(l.avg), l.src)),
        h("td", {}, num(price(l.last), l.lastSrc)),
        h("td", {}, num(money(l.pl), `computed: (last − average) × shares, from ${l.src}`, tone(l.pl))),
        h("td", {}, num(pct(l.plPct), `computed: $ up or down ÷ (average × shares), from ${l.src}`, tone(l.plPct))),
      ),
    );
    const table = lines.length
      ? h(
          "table",
          { class: "hd-table" },
          h("thead", {}, h("tr", {}, ...["Symbol", "Shares", "Avg", "Last", "$", "%"].map((t) => h("th", {}, t)))),
          h("tbody", {}, ...rows),
          h(
            "tfoot",
            {},
            h(
              "tr",
              {},
              h("td", { colspan: 4 }, "Total", s.left ? h("span", { class: "small dim" }, ` (${s.left} without a price left out)`) : null),
              h("td", {}, num(money(s.pl), SRC_TOTAL, tone(s.pl))),
              h("td", {}, num(pct(s.plPct), `${SRC_TOTAL}: $ ÷ the summed cost`, tone(s.plPct))),
            ),
          ),
        )
      : h("p", { class: "small dim" }, "Nothing held.");
    clear(a.el, head, once ? null : problem, table);
  }

  function paintTotal() {
    const visible = accts.filter((a) => !hidden(a));
    const shown = visible.filter(counted);
    const out = visible.length - shown.length;
    const all = shown.flatMap((a) => linesOf(a.b, a.v));
    const s = sumOf(all);
    const stale = shown.filter(staleNow).length;
    const plural = (k: number, w: string) => `${k} ${w}${k === 1 ? "" : "s"}`;
    const counts = [plural(shown.length, "account"), plural(all.length - s.left, "line"), stale ? `${stale} stale` : "", out ? `${out} not read, left out` : "", s.left ? `${s.left} without a price, left out` : ""].filter(Boolean).join(", ");
    clear(
      total,
      h("span", { class: "label" }, "All shown"),
      num(money(s.pl), "computed: the sum of every counted account's $", tone(s.pl)),
      num(pct(s.plPct), "computed: every counted account's $ ÷ their summed cost", tone(s.plPct)),
      h("span", { class: "small dim hd-counts" }, counts),
    );
  }

  function paintShows() {
    clear(
      shows,
      ...accts.map((a) =>
        h(
          "label",
          { class: a.b.live ? "real" : "" },
          h("input", {
            type: "checkbox",
            checked: !hidden(a),
            onchange: (e: Event) => {
              const on = (e.target as HTMLInputElement).checked;
              kept.hidden = on ? kept.hidden.filter((k) => k !== a.key) : [...kept.hidden.filter((k) => k !== a.key), a.key];
              keepHoldings(kept);
              a.el.hidden = !on;
              if (on) {
                paint(a);
                startRead(a);
              } else stopRead(a);
              paintTotal();
            },
          }),
          ` ${a.b.name}${a.words ? ` ${a.words}` : ""}`,
        ),
      ),
    );
  }

  function acct(b: Bucket, sub: string, words: string): Acct {
    return { key: `${b.id}:${sub}`, b, sub, words, v: null, err: null, seen: null, seenAt: null, heard: false, unlisted: false, stop: null, el: h("section", { class: b.live ? "hd-acct hd-live" : "hd-acct" }), stale: false };
  }

  /** Each open ticket's accounts: the account list is read once, when the open tickets change. */
  async function discover(): Promise<Acct[]> {
    const out: Acct[] = [];
    for (const b of HELD_BUCKETS.filter((x) => open.includes(x.id))) {
      if (!b.accountParam) {
        out.push(acct(b, "", ""));
        continue;
      }
      const r = await get(viewUrl(b, ""));
      const err = errorOf(r);
      if (err) {
        const a = acct(b, "", "");
        a.heard = true;
        a.unlisted = true;
        a.err = `its accounts could not be listed (${err})`;
        out.push(a);
        continue;
      }
      const { list, chosen } = subAccounts(b, r.data);
      const subs = list.length ? list : chosen ? [{ key: chosen, words: maskedOf(r.data) }] : [];
      if (!subs.length) {
        const a = acct(b, "", "");
        a.heard = true;
        a.unlisted = true;
        a.err = r.data?.problem ? String(r.data.problem) : "it lists no account";
        out.push(a);
      }
      for (const s of subs) out.push(acct(b, s.key, s.words));
    }
    return out;
  }

  async function build() {
    for (const a of accts) stopRead(a);
    accts = await discover();
    if (ended) return;
    clear(list, ...accts.map((a) => a.el));
    paintShows();
    for (const a of accts) {
      a.el.hidden = hidden(a);
      paint(a);
      if (!a.unlisted) startRead(a);
    }
    paintTotal();
    saySwitches();
    if (!accts.length) clear(list, note(sw.unread.length ? "No ticket is shown: a switch could not be read." : "No ticket is on in Setup: Alpaca and Webull each have their own switch.", "warn"));
  }

  const popBtn = windowMode() ? null : h("button", { type: "button", onclick: () => openWindow("/holdings") }, "Pop out");
  clear(
    root,
    h(
      "div",
      { class: "hd-page" },
      h("div", { class: "dt-bar" }, h("span", { class: "label" }, "To tile"), tileSel, said, popBtn, hint(HELP, "Holdings")),
      shows,
      total,
      list,
    ),
  );
  await build();

  let sized: ReturnType<typeof setTimeout> | null = null;
  const onResize = () => {
    if (sized) clearTimeout(sized);
    sized = setTimeout(() => {
      try {
        localStorage.setItem(HOLDINGS_SIZE, JSON.stringify({ w: window.innerWidth, h: window.innerHeight }));
      } catch {
        // kept in this browser only
      }
    }, 500);
  };
  if (windowMode()) window.addEventListener("resize", onResize);

  const end = () => {
    if (ended) return;
    ended = true;
    clearInterval(watch);
    clearInterval(again);
    if (sized) clearTimeout(sized);
    window.removeEventListener("resize", onResize);
    window.removeEventListener("pagehide", end);
    for (const a of accts) stopRead(a);
    accts = [];
  };
  window.addEventListener("pagehide", end);
  const watch = setInterval(() => {
    if (!root.isConnected) return end();
    let changed = false;
    for (const a of accts)
      if (!hidden(a) && a.heard && staleNow(a) !== a.stale) {
        paint(a);
        changed = true;
      }
    if (changed) paintTotal();
  }, 2000);
  const again = setInterval(async () => {
    if (!root.isConnected) return end();
    const g = await get("/api/daytrade");
    if (ended) return;
    if (g.status === 404) {
      end();
      return offView(root, OFF_WORDS);
    }
    sw = await readSwitches(open);
    if (ended || !root.isConnected) return;
    fillTiles();
    if (sw.open.join() === open.join() && !accts.some((a) => a.unlisted)) {
      saySwitches();
      return;
    }
    open = sw.open;
    await build();
  }, 60_000);
}
