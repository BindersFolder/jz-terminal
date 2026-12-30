import { get, post, errorOf, type Reply } from "./api";
import { h, num, clear, hint, panel } from "./ui";
import { clock } from "./fmt";

const LIVE_MS = 1000;
const BOOK_MS = 5000;
const ROWS = 10;

let booksOpen = 0;

/** Every open BOOK box shares one pace: 5 s apart with one open, 10 s with two (a builder default). */
export function bookEveryMs(open: number = booksOpen): number {
  return BOOK_MS * Math.max(1, open);
}

export function tradeTime(x: any): string {
  const t = typeof x?.time === "number" ? x.time : NaN;
  return Number.isFinite(t) ? new Date(t * 1000).toISOString().slice(11, 19) : String(x?.time ?? "");
}

const away = () => typeof document !== "undefined" && document.hidden;

const px = (v: unknown): string => (typeof v === "number" && Number.isFinite(v) ? v.toFixed(v < 1 ? 4 : 2) : "—");
const qty = (v: unknown): string => (typeof v === "number" && Number.isFinite(v) ? String(Math.round(v * 10000) / 10000) : "—");

function levelsLine(t: any): HTMLElement | null {
  const ls = Array.isArray(t?.levels) ? t.levels : [];
  if (!ls.length) return null;
  return h("div", {}, num(ls.map((l: any) => `${l.market} ${l.category} ${l.level}`).join(" · "), t.src));
}

export function moomooPanel(): HTMLElement {
  const body = h("div", {});
  const out = h("div", { class: "muted" });
  const btn = h("button", { type: "button" }, "Test") as HTMLButtonElement;
  const paint = (s: any) => {
    const k = s?.key ?? {};
    const t = s?.tested ?? null;
    const rest = s?.rest ?? {};
    const sock = s?.socket ?? {};
    const gw = s?.gateway ?? {};
    const slots = gw.slots;
    clear(
      body,
      h("div", { class: k.present ? "" : "warn" }, `Key: ${k.present ? "loaded" : "missing"}`),
      k.present ? null : h("div", { class: "warn" }, `${(k.files ?? []).join(" and ")} go in ${String(k.dir ?? "")} (owner only: no group or other permission, 0600 or 0400)`),
      t ? h("div", {}, num(`Last tested ${clock(t.at)}: ${String(t.words ?? "")}`, t.src ?? "the store's moomoo_test mark")) : h("div", { class: "warn" }, "Not tested yet"),
      t ? levelsLine(t) : null,
      t && t.ok
        ? h(
            "div",
            {},
            num(`Level 2: TotalView ${t.totalview ? "yes" : "no"}, Arca ${t.arca ? "yes" : "no"} · subscriptions ${t.sub_limit} · history ${t.history_limit} per 7 days`, t.src),
          )
        : null,
      h("div", {}, num(`Requests this minute ${rest.used ?? 0} of ${rest.ceiling ?? "—"}${rest.cooling_s ? `, held ${rest.cooling_s}s by Moomoo` : ""}`, "this program's own pace")),
      h("div", {}, num(`Quote socket ${sock.connected ? "connected" : "closed"}${sock.slots ? `, ${sock.slots.used} of ${sock.slots.limit} slots` : ""}`, "this program's quote socket")),
      h(
        "div",
        {},
        num(
          `Gateway (Level 2) ${gw.connected ? "connected" : gw.said ? String(gw.said) : "not in use: it opens with a Level 2 panel"}${gw.connected && slots ? `, ${slots.used} of ${slots.used + slots.left} slots` : ""}`,
          "the link to Moomoo's gateway program (OpenD), and its own count of slots",
        ),
      ),
    );
    btn.disabled = !k.present;
  };
  const load = async () => {
    const r = await get("/api/moomoo/status");
    const err = errorOf(r);
    if (err) return clear(body, h("div", { class: "bad" }, `Moomoo could not be asked: ${err}`));
    paint(r.data);
  };
  btn.addEventListener("click", async () => {
    btn.disabled = true;
    clear(out, "Asking Moomoo…");
    const r = await post("/api/moomoo/test");
    const err = errorOf(r);
    clear(out, err ? h("span", { class: "bad" }, err) : h("span", { class: r.data?.ok ? "good" : "bad" }, String(r.data?.words ?? "")));
    await load();
    const st = await get("/api/setup/status");
    if (!errorOf(st)) window.dispatchEvent(new CustomEvent("station:setup-status", { detail: st.data }));
  });
  void load();
  return panel(
    "Moomoo",
    hint("Market data only, never orders. The key stays in its own folder outside the program (the settings' moomoo key_dir, ~/moomoo-key by default). Test is one permissions read.", "Moomoo"),
    body,
    h("div", {}, btn),
    out,
  );
}

interface Level {
  price: number;
  size: number;
  venue: string;
}

function levels(venues: any[], side: "bids" | "asks"): Level[] {
  const out: Level[] = [];
  for (const v of venues)
    for (const l of v?.[side] ?? []) if (typeof l?.price === "number" && Number.isFinite(l.price)) out.push({ price: l.price, size: typeof l.size === "number" ? l.size : 0, venue: String(v.exchange ?? "?") });
  out.sort((a, b) => (side === "bids" ? b.price - a.price : a.price - b.price));
  return out.slice(0, ROWS);
}

/** Level 2 by venue: bids left, asks right, each with a size bar on one scale for both sides. */
export function depthTable(venues: any[], src: string): HTMLElement {
  const bids = levels(venues, "bids");
  const asks = levels(venues, "asks");
  const most = Math.max(1, ...bids.map((l) => l.size), ...asks.map((l) => l.size));
  const bar = (l: Level | undefined) => (l ? h("span", { class: "mm-bar", style: `width:${Math.round((l.size / most) * 100)}%`, "aria-hidden": "true" }) : null);
  const rows = Array.from({ length: Math.max(bids.length, asks.length) }, (_, i) => {
    const b = bids[i];
    const a = asks[i];
    return h(
      "tr",
      {},
      h("td", { class: "mm-v" }, b?.venue ?? ""),
      h("td", {}, b ? qty(b.size) : ""),
      h("td", { class: "mm-bid up" }, bar(b), b ? px(b.price) : ""),
      h("td", { class: "mm-ask down" }, bar(a), a ? px(a.price) : ""),
      h("td", {}, a ? qty(a.size) : ""),
      h("td", { class: "mm-v" }, a?.venue ?? ""),
    );
  });
  return h(
    "div",
    { class: "mm-venues" },
    num(venues.map((v) => String(v.exchange ?? "?")).join(" · "), src),
    h(
      "table",
      { class: "mm-depth" },
      h("thead", {}, h("tr", {}, h("th", {}, "Venue"), h("th", {}, "Size"), h("th", { class: "r" }, "Bid"), h("th", {}, "Ask"), h("th", {}, "Size"), h("th", {}, "Venue"))),
      h("tbody", {}, ...rows),
    ),
  );
}

/** Time and sales: buys at the ask up, sells at the bid down, others plain; a session pick filters what was returned. */
export function printsTable(ticks: any[], src: string, session: string, onSession: (s: string) => void): HTMLElement {
  const sessions = [...new Set(ticks.map((x) => x?.session).filter((x): x is string => typeof x === "string" && x !== ""))];
  const pick = h("select", { "aria-label": "Session" }, h("option", { value: "" }, "All"), ...sessions.map((x) => h("option", { value: x }, x))) as HTMLSelectElement;
  pick.value = sessions.includes(session) ? session : "";
  const body = h("tbody", {});
  const fill = () =>
    clear(
      body,
      ...ticks
        .filter((x) => !pick.value || x?.session === pick.value)
        .slice(0, 20)
        .map((x) => h("tr", { class: x.side === "BUY" ? "up" : x.side === "SELL" ? "down" : "" }, h("td", {}, tradeTime(x)), h("td", {}, px(x.price)), h("td", {}, qty(x.size)))),
    );
  pick.addEventListener("change", () => {
    fill();
    onSession(pick.value);
  });
  fill();
  return h("div", { class: "mm-ticks" }, num("Time and sales", src), sessions.length > 1 ? [" ", pick] : null, h("table", { class: "mm-book" }, body));
}

export interface MoomooBox {
  el: HTMLElement;
  show(symbol: string | null): void;
  stop(): void;
}

export function moomooSessionPrice(q: any, phase: string): number | null {
  const ok = (v: unknown) => (typeof v === "number" && Number.isFinite(v) && v > 0 ? v : null);
  if (phase === "night") return ok(q?.overnight) ?? ok(q?.pre) ?? ok(q?.after) ?? ok(q?.last);
  if (phase === "pre") return ok(q?.pre) ?? ok(q?.last) ?? ok(q?.overnight) ?? ok(q?.after);
  if (phase === "post") return ok(q?.after) ?? ok(q?.last) ?? ok(q?.overnight) ?? ok(q?.pre);
  return ok(q?.last) ?? ok(q?.pre) ?? ok(q?.after) ?? ok(q?.overnight);
}

export function moomooBox(
  onTrade?: (symbol: string, price: number, at: number | undefined, reply?: Reply) => void,
  getPhase?: () => string,
): MoomooBox {
  const quote = h("span", { class: "mm-quote" });
  const toggle = h("button", { type: "button", "aria-pressed": "false" }, "BOOK") as HTMLButtonElement;
  const book = h("div", { class: "mm-books", hidden: true });
  const el = h("div", { class: "mm-box", hidden: true }, h("div", { class: "mm-line" }, quote, " ", toggle), book);
  let symbol: string | null = null;
  let liveT: ReturnType<typeof setInterval> | null = null;
  let liveSse: EventSource | null = null;
  let lastSrc = "";
  let bookT: ReturnType<typeof setTimeout> | null = null;
  let bookGen = 0;
  let counted = false;
  let liveBusy = false;
  let seq = 0;
  const paintLive = (s: string, d: any, reply?: Reply) => {
    if (typeof d?.src === "string" && d.src) lastSrc = d.src;
    const q = d?.quote ?? null;
    const full = d?.full_words ? h("span", { class: "warn" }, ` ${d.full_words}`) : null;
    const price = q ? moomooSessionPrice(q, getPhase?.() ?? "regular") : null;
    if (!q || price === null) {
      return clear(quote, h("span", { class: "muted" }, d?.said ? `Moomoo live: ${d.said}` : d?.connected ? "Moomoo live: waiting for a trade" : "Moomoo live: connecting"), full);
    }
    const atMs = typeof q.data_time_ms === "number" && Number.isFinite(q.data_time_ms) ? q.data_time_ms : undefined;
    onTrade?.(s, price, atMs, reply);
    const ch = typeof q.change === "number" ? ` ${q.change >= 0 ? "+" : ""}${px(q.change)} (${typeof q.change_pct === "number" ? q.change_pct.toFixed(2) : "—"}%)` : "";
    clear(quote, num(`MOOMOO ${px(price)}${ch}`, d?.src || lastSrc || "Moomoo live quote"), full);
  };
  const live = async () => {
    const s = symbol;
    if (!s) return;
    const mine = seq;
    const r = await get(`/api/moomoo/live?symbol=${encodeURIComponent(s)}`);
    if (mine !== seq) return;
    const err = errorOf(r);
    if (err) return clear(quote, h("span", { class: "bad" }, `Moomoo live: ${err}`));
    paintLive(s, r.data ?? {}, r);
  };
  let tickSession = "";
  let lastTicks: { ticks: any[]; src: string } | null = null;
  const printsHost = h("div", {});
  const paintPrints = () => {
    if (!lastTicks) return;
    clear(printsHost, printsTable(lastTicks.ticks, lastTicks.src, tickSession, (x) => (tickSession = x)));
  };
  const paintBook = async () => {
    const s = symbol;
    if (!s) return;
    const mine = seq;
    const [b, t] = await Promise.all([get(`/api/moomoo/book?symbol=${encodeURIComponent(s)}`), get(`/api/moomoo/ticks?symbol=${encodeURIComponent(s)}`)]);
    if (mine !== seq) return;
    const be = errorOf(b) ?? b.data?.problem;
    const te = errorOf(t) ?? t.data?.problem;
    const venues = (b.data?.venues ?? []) as any[];
    lastTicks = te ? null : { ticks: (t.data?.ticks ?? []) as any[], src: t.data?.src ?? "" };
    if (te) clear(printsHost, h("div", { class: "bad" }, `Trades: ${te}`));
    else paintPrints();
    clear(book, be ? h("div", { class: "bad" }, `Book: ${be}`) : venues.length ? depthTable(venues, b.data?.src ?? "") : h("div", { class: "muted" }, "Moomoo sent no book"), printsHost);
  };
  const liveTick = async () => {
    if (liveBusy || away()) return;
    liveBusy = true;
    try {
      await live();
    } finally {
      liveBusy = false;
    }
  };
  const stopBook = () => {
    bookGen++;
    if (bookT !== null) clearTimeout(bookT);
    bookT = null;
    if (counted) {
      counted = false;
      booksOpen--;
    }
  };
  const startBook = () => {
    stopBook();
    if (!symbol || toggle.getAttribute("aria-pressed") !== "true") return;
    counted = true;
    booksOpen++;
    const g = bookGen;
    const tick = async () => {
      if (g !== bookGen) return;
      if (!away()) await paintBook();
      if (g === bookGen) bookT = setTimeout(() => void tick(), bookEveryMs());
    };
    void tick();
  };
  toggle.addEventListener("click", () => {
    const on = toggle.getAttribute("aria-pressed") !== "true";
    toggle.setAttribute("aria-pressed", String(on));
    book.hidden = !on;
    if (on) startBook();
    else stopBook();
  });
  const startPoll = () => {
    if (liveT !== null || !symbol) return;
    void liveTick();
    liveT = setInterval(() => void liveTick(), LIVE_MS);
  };
  const stop = () => {
    seq++;
    if (liveT !== null) clearInterval(liveT);
    liveT = null;
    if (liveSse) {
      liveSse.close();
      liveSse = null;
    }
    stopBook();
  };
  return {
    el,
    stop,
    show(s) {
      if (s === symbol && (s === null || liveT !== null || liveSse !== null)) return;
      stop();
      symbol = s;
      lastSrc = "";
      tickSession = "";
      lastTicks = null;
      el.hidden = s === null;
      clear(quote);
      clear(book);
      if (!s) return;
      const ES = (globalThis as any).EventSource;
      if (typeof ES === "function") {
        const mine = seq;
        try {
          const es: EventSource = new ES(`/api/moomoo/stream?symbol=${encodeURIComponent(s)}`);
          liveSse = es;
          es.addEventListener("ready", (ev: Event) => {
            if (mine !== seq || liveSse !== es || symbol !== s) return;
            try {
              paintLive(s, JSON.parse((ev as MessageEvent).data ?? "{}"));
            } catch {
            }
          });
          es.addEventListener("tick", (ev: Event) => {
            if (mine !== seq || liveSse !== es || symbol !== s) return;
            try {
              const tick = JSON.parse((ev as MessageEvent).data ?? "{}");
              paintLive(s, { connected: true, quote: tick, src: lastSrc || "Moomoo's quote socket (pushed as it trades)" });
            } catch {
            }
          });
          es.onerror = () => {
            if (liveSse === es) {
              es.close();
              liveSse = null;
            }
            if (mine === seq && symbol === s) startPoll();
          };
          startBook();
          return;
        } catch {
          liveSse = null;
        }
      }
      startPoll();
      startBook();
    },
  };
}
