import { get, post, errorOf, pageBuild } from "./api";
import { CHECK_STOPS, followTap, kalshiOpen, readAll, readOne, wayMarks } from "./kalshisent";
import { h, clear, note, num, hint, panelHint, type Child } from "./ui";
import { cents, centsMoney, clock, nyTime } from "./fmt";
import { tapButtons, type Proof } from "./keys";
import { FIND_EXPLAIN, SHOWN_MAX, finder as kfind } from "./kfind";
import { NOT_READ, basisPct, bookMetaBar, bookRows, closesWords, dayOf, fmtCompactUsd, fmtFundingPct, fmtSpotPrice, fundingCls, fundingCountdown, indexName, isMockPerp, moveWords, nameCell, perpCategory, perpDisplay, predDisplay, probBucket, safeLink, tapeRows, trades as tradesOf, yesPrice, type NewsQuery, type PerpCategory } from "./knames";
import { COIN_GAP_S, K_INDS, K_IND_HELP, coinCandles, coinLine, coinOf, coinMoney, coinPush, indUsable, keepInds, keptInds, padCoinWindow, strikesOf, type Strike, LIVE_SPAN, RANGES, SIZES, SIZE_WORDS, bigPrice, change, changeWords, chartBars, costLine, foldLive, formingFrom, keepSize, keptSize, liveBars, livePush, liveSeed, liveStep, liveTrim, mountKChart, nyClose, nyDay, rangesFor, type Candle, type KChart, type Range, type Size } from "./kview";

const EXPLAIN =
  "● demo (mock money) or ● LIVE (real money): key connected. ○ off / not tested. ! error.";

let badgeTimer: ReturnType<typeof setInterval> | undefined;

export function kalshiWords(k: any): { text: string; cls: string; title: string } {
  const live = k?.site === "live";
  const when = k?.tested_at ? `tested ${clock(k.tested_at)}` : "";
  switch (k?.state) {
    case "ok":
      return live ? { text: "● LIVE", cls: "live-mark", title: when } : { text: "● demo", cls: "", title: when };
    case "failed": {
      const r = `${live ? "Live" : "Demo"}: ${String(k.reason ?? "the last Test failed")}`;
      return { text: `! ${r.length > 48 ? `${r.slice(0, 47)}…` : r}`, cls: "down", title: `${r}${when ? ` (${when})` : ""}` };
    }
    case "untested":
      return { text: "○ not tested", cls: "dim", title: "" };
    default:
      return { text: "○ off", cls: "dim", title: "" };
  }
}

export function kalshiBadge(first: Promise<any>): HTMLElement {
  const state = h("a", { href: "/kalshi", "data-nav": "1", class: "dim" }, "…");
  const draw = (k: any) => {
    const w = kalshiWords(k);
    state.className = w.cls;
    state.title = w.title;
    clear(state, w.text);
  };
  first.then((s) => draw(s?.kalshi));
  window.addEventListener("station:kalshi", (e) => draw((e as CustomEvent).detail));
  if (badgeTimer) clearInterval(badgeTimer);
  badgeTimer = setInterval(async () => {
    if (!state.isConnected || document.hidden) return;
    const r = await get("/api/kalshi/site");
    if (!errorOf(r)) draw(r.data);
  }, 30000);
  return h("span", { class: "conn kalshi" }, "KALSHI ", state, " ", hint(EXPLAIN, "Kalshi"));
}

const PAGE_EXPLAIN =
  "Your Kalshi account on the site in use. Preview checks limits without sending; Send requires a fresh Preview. Sales are never stopped by limits. Close/Sell everything confirm at worst price or better.";

const STOP_SAID =
  "A watched stop: kept by this program and checked every 10 s while running. Triggers after two consecutive readings at or under the stop; cancels conflicting resting orders, then sells at market (1¢+) or no lower than your limit price, and tries again until it is sold, the market closes or you cancel it. Works only while this program runs and can reach Kalshi.";

export const STOP_ONLY = "A watched stop works only while the terminal is running.";
export const DRAW_FAILED = "Part of this page stopped drawing; the prices go on. It is drawn again at the next pick, range or Refresh.";

// Builder defaults: a pick read ahead of a close is used for this long; a
// closed market's result is looked for this often, this many times; this
// many closed markets stay listed.
const PRE_FOR_MS = 30_000;
// Builder defaults: a rolled market is read again this long after its open,
// then this often, this many times, until a coin market has its strike.
const FRESH_AFTER_MS = 2_000;
const FRESH_EVERY_MS = 5_000;
const FRESH_TRIES = 6;
const RESULT_EVERY_MS = 10_000;
const RESULT_TRIES = 90;
const CLOSED_KEPT = 3;
const STREAM_RETRY_MS = 10_000;

export interface KStreamLike {
  addEventListener(type: string, fn: (ev: { data: string }) => void): void;
  close(): void;
  onerror: ((e?: unknown) => void) | null;
}
let streamFactory: ((url: string) => KStreamLike) | null = null;
export function setKalshiStreamFactory(f: ((url: string) => KStreamLike) | null) {
  streamFactory = f;
}
const openStream = (url: string): KStreamLike | null => {
  if (streamFactory) return streamFactory(url);
  const E = (globalThis as any).EventSource;
  return typeof E === "function" ? (new E(url) as KStreamLike) : null;
};

const PERP_WORDS =
  "Multiplier: at most how many times its margin a position may be worth. Funding: a payment between longs and shorts at each funding time, a fraction of the position's value; Kalshi's rules say which side pays. Reference price: the outside price Kalshi follows. Mark price: Kalshi's price for settling and margin. Liquidation mark: the price Kalshi checks margin against; at a position's liquidation price Kalshi closes it.";
const PERPS_SAID ="Kalshi perpetuals (read-only): markets, margin balances and positions. Order entry is not built yet.";

function matchNewsItem(item: any, words: string[]): boolean {
  const hay = `${String(item?.headline ?? "")} ${(Array.isArray(item?.symbols) ? item.symbols : []).join(" ")}`.toLowerCase();
  return words.some((w) => {
    const clean = w.toLowerCase();
    if (clean.length <= 4 && /^[a-z0-9]+$/.test(clean)) return new RegExp(`\\b${clean}\\b`, "i").test(hay);
    return hay.includes(clean);
  });
}

async function loadMiniNews(host: HTMLElement, query: NewsQuery | null, isCurrent: () => boolean) {
  clear(host);
  if (!query) return;
  const qs = query.symbol
    ? `symbol=${encodeURIComponent(query.symbol)}&limit=6`
    : `filter=${encodeURIComponent(query.filter ?? "markets")}&limit=${query.match?.length ? 25 : 6}`;
  let r: any;
  try {
    r = await get(`/api/news?${qs}`);
  } catch {
    return;
  }
  if (!isCurrent() || errorOf(r)) return;
  const raw: any[] = Array.isArray(r.data?.items) ? r.data.items : [];
  const items = (query.match?.length ? raw.filter((x) => matchNewsItem(x, query.match!)) : raw).slice(0, 4);
  if (!items.length) return;
  clear(
    host,
    h(
      "div",
      { class: "k-news-mini" },
      h("div", { class: "label" }, `Recent · ${query.label}`),
      h(
        "ul",
        { class: "k-news-list" },
        ...items.map((it) => {
          const title = String(it?.headline ?? "").trim();
          const lnk = safeLink(it?.link, title || String(it?.link ?? ""));
          const meta = [String(it?.source ?? "").trim(), it?.published_at ? nyTime(String(it.published_at)) : ""].filter(Boolean).join(" · ");
          return h("li", {}, lnk ?? title, meta ? h("span", { class: "dim small" }, ` · ${meta}`) : null);
        }),
      ),
    ),
  );
}

function renderBrief(host: HTMLElement, badge: string, desc: string, stats: string[], newsEl: HTMLElement) {
  const show = Boolean(badge || desc || stats.length);
  host.hidden = !show && !newsEl.childNodes.length;
  clear(
    host,
    badge ? h("div", { class: "k-brief-badge label" }, badge) : null,
    desc ? h("p", { class: "k-brief-desc" }, desc) : null,
    stats.length ? h("div", { class: "k-brief-stats dim small" }, ...stats.flatMap((s, i) => [i ? " · " : "", s])) : null,
    newsEl,
  );
}

const shortRangeSecs = (r: Range): number | null => (r === "15m" ? 900 : r === "1h" ? 3600 : null);
const rangeForBackend = (r: Range): string => (r === "live" || r === "15m" || r === "1h" ? "4h" : r);
const sliceForRange = (candles: Candle[], r: Range, nowSecs: number): Candle[] => {
  const secs = shortRangeSecs(r);
  if (secs === null) return candles;
  const from = nowSecs - secs;
  return candles.filter((c) => c.t >= from);
};

const usd = (v: unknown, digits = 2) => (typeof v === "number" ? "$" + v.toLocaleString("en-US", { minimumFractionDigits: digits, maximumFractionDigits: Math.max(digits, 4) }) : "—");

export function kellyWords(priceCents: number, oddsPct: number, balance: number | null): string {
  if (!Number.isFinite(priceCents) || !(priceCents > 0 && priceCents < 100)) return "";
  if (!Number.isFinite(oddsPct) || !(oddsPct >= 0 && oddsPct <= 100)) return "";
  const p = priceCents / 100;
  const q = oddsPct / 100;
  if (q <= p) return "No edge";
  const short = (n: number) => n.toFixed(1).replace(/\.0$/, "");
  const edge = (q - p) * 100;
  const kelly = (q - p) / (1 - p);
  const money = (n: number) => `$${n.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
  const sized = balance !== null && Number.isFinite(balance) && balance >= 0
    ? ` · ¼-Kelly ${money(balance * kelly / 4)} of ${money(balance)}`
    : "";
  return `Edge +${short(edge)}¢ · Kelly ${short(kelly * 100)}%${sized}`;
}

const ktable = (head: HTMLElement, rows: HTMLElement[], cls = "") =>
  h("div", { class: "k-tw" }, h("table", cls ? { class: cls } : {}, h("thead", {}, head), h("tbody", {}, ...rows)));
const heads = (names: string[]) => h("tr", {}, ...names.map((x) => h("th", {}, x)));

const many = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? Math.round(v).toLocaleString("en-US") : "—");
const arrow = (d: unknown) => (d === 1 ? "▲" : d === -1 ? "▼" : "");
const dirCls = (d: unknown) => (d === 1 ? "up" : d === -1 ? "down" : "");

function seg(names: string[], on: string, pick: (n: string) => void, word = (n: string) => n.toUpperCase()): HTMLElement & { set: (n: string) => void } {
  const el = h("span", { class: names.includes("buy") && names.includes("sell") ? "seg sides" : "seg" }) as HTMLElement & { set: (n: string) => void };
  const draw = (cur: string) =>
    clear(
      el,
      ...names.map((n) => {
        const b = h("button", { type: "button", "aria-pressed": n === cur ? "true" : "false", "data-side": n === "buy" || n === "sell" ? n : null }, word(n));
        b.addEventListener("click", () => {
          draw(n);
          pick(n);
        });
        return b;
      }),
    );
  draw(on);
  el.set = draw;
  return el;
}

function rangeBar(shown: Range[], on: Range, candles: boolean, pick: (r: Range) => void, flip: (c: boolean) => void, sizes: HTMLElement): HTMLElement {
  return h(
    "div",
    { class: "k-tf" },
    seg(shown, on, (r) => pick(r as Range)),
    sizes,
    h("span", { class: "k-sp" }),
    seg(["line", "candles"], candles ? "candles" : "line", (n) => flip(n === "candles")),
  );
}

function drawSizes(host: HTMLElement, r: Range, on: boolean, redraw: () => void) {
  const cur = keptSize(r);
  if (!cur) return clear(host);
  const el = seg(SIZES[r], cur, (s) => (keepSize(r, s as Size), redraw()), (s) => SIZE_WORDS[s as Size]);
  for (const b of el.querySelectorAll("button")) b.disabled = !on;
  clear(host, el);
}

function drawStudies(host: HTMLElement, bars: Candle[] | null, redraw: () => void) {
  const on = keptInds();
  const row = h("div", { class: "kf-row k-studies" });
  for (const [k, words] of K_INDS) {
    const b = h("button", { class: "mini", "aria-pressed": String(on.includes(k)), "data-ind": k }, words.replace(/ \(.*\)$/, "")) as HTMLButtonElement;
    b.disabled = !indUsable(k, bars);
    b.onclick = () => {
      keepInds(on.includes(k) ? on.filter((x) => x !== k) : [...on, k]);
      redraw();
    };
    row.append(b);
  }
  row.append(hint(K_IND_HELP, "the chart's studies"));
  clear(host, row);
}

function barsOf(r: Range, raw: Candle[] | null, live: Candle[], seed: Candle[] | null, candles: boolean): Candle[] | null {
  if (r === "live") return liveBars(seed ?? [], live, candles);
  const s = keptSize(r);
  return !raw || !s ? raw : chartBars(raw, s, live);
}

const measured = (r: Range, c: Candle[] | null, nowSecs: number): Candle[] => (r === "live" ? liveSeed(c ?? [], nowSecs) : (c ?? []));

export function feedBars(r: Range, bars: Candle[] | null, kc: KChart | null, live: Candle[], candles: boolean): boolean {
  const p = live[live.length - 1];
  if (!bars || !kc || !p) return false;
  const s = r === "live" ? null : keptSize(r);
  const c = r === "live" ? liveStep(bars, candles, p) : s ? foldLive(bars, s, p.t, p.close) : null;
  if (c && r === "live" && liveTrim(bars)) kc.set(bars);
  else if (c) kc.push(c);
  return true;
}

function formingWords(r: Range, raw: Candle[] | null, bars: Candle[] | null): string {
  const from = r === "live" ? null : formingFrom(raw, bars);
  return from === null ? "" : `After ${clock(new Date(from * 1000).toISOString())}: forming, from this page's reads.`;
}

const notRead = (what: string, err: string) => h("span", { class: "warn" }, `${what} not read: ${err}`);

function drawChartIn(box: HTMLElement, old: KChart | null, candles: Candle[] | null, why: Child, on: boolean, fmt: (v: number) => string, follow = 0, inds: string[] = [], strikes: Strike[] = []): KChart | null {
  old?.dispose();
  clear(box);
  if (!candles || !candles.length) {
    clear(box, h("div", { class: "chart-empty" }, why));
    return null;
  }
  try {
    return mountKChart(box, candles, on, fmt, follow, inds, strikes);
  } catch {
    clear(box, h("div", { class: "chart-empty" }, "The chart could not be drawn here."));
    return null;
  }
}

function changeEl(d: number | null, words: string, say: (v: number) => string, src?: string): HTMLElement {
  if (d === null) return h("span", { class: "dim" }, `no change to show · ${words}`);
  const cls = d > 0 ? "up" : d < 0 ? "down" : "";
  return h("span", {}, num(`${d > 0 ? "▲" : d < 0 ? "▼" : "="} ${say(Math.abs(d))}`, src, cls), h("span", { class: "dim" }, ` ${words}`));
}

function input(label: string, value = "", placeholder = ""): HTMLInputElement {
  return h("input", { "aria-label": label, inputmode: "numeric", value, placeholder }) as HTMLInputElement;
}

function whole(v: string): number | null {
  const t = v.trim();
  if (!t) return null;
  const n = Number(t);
  return Number.isInteger(n) && n >= 0 ? n : NaN;
}

export async function kalshiPage(root: HTMLElement) {
  const strip = h("div", { class: "fields" });
  const refresh = h("button", { type: "button" }, "Refresh") as HTMLButtonElement;
  const money = h("a", { href: "https://kalshi.com/", target: "_blank", rel: "noopener noreferrer", class: "btn" }, "Add / withdraw ↗");
  const body = h("div", {});
  const problem = h("div", { "aria-live": "polite" }, note("Reading…"));
  const waitMsg = h("div", { "aria-live": "polite" });
  const oldMsg = h("div", { "aria-live": "polite" });
  const drawMsg = h("div", { "aria-live": "polite" });
  const drawFailed = () => clear(drawMsg, note(DRAW_FAILED, "warn"));
  const history = h("div", {});
  const historyBtn = h("button", { type: "button", class: "mini" }, "History") as HTMLButtonElement;
  historyBtn.addEventListener("click", async () => {
    clear(history, note("Reading…"));
    const r = await get("/api/kalshi/money");
    const err = errorOf(r);
    if (err) return clear(history, note(err, "bad"));
    const rows: any[] = r.data.rows ?? [];
    clear(
      history,
      rows.length
        ? ktable(
            heads(["", "Amount", "Fee", "How", "Status", "When"]),
            rows.map((x) => h("tr", {}, h("td", {}, String(x.kind)), h("td", { class: "num" }, num(centsMoney(x.amount_cents), r.data.src)), h("td", { class: "num" }, centsMoney(x.fee_cents)), h("td", {}, String(x.type ?? "")), h("td", {}, String(x.status ?? "")), h("td", { class: "dim" }, typeof x.created === "number" ? nyTime(new Date(x.created * (x.created > 1e12 ? 1 : 1000)).toISOString()) : String(x.created ?? "")))),
          )
        : h("p", { class: "dim" }, "None."),
    );
  });
  const cashHost = h("div", { hidden: true });
  const cashMsg = h("div", { "aria-live": "polite" });
  const NO_CASH = "No cash on this market's exchange: move some";
  let site = "";
  let ticker = "";
  let inView: string[] = [];
  let results: any[] = [];
  const tabsSlot = h("span", { class: "k-tabs-slot" });
  const top = h("section", { class: "panel k-strip k-topbar" });
  const draw = () =>
    clear(
      top,
      h(
        "div",
        { class: "k-topbar-row" },
        h("h2", { class: "k-topbar-title" }, "Kalshi · ", site === "live" ? h("span", { class: "live-mark" }, "LIVE") : site === "demo" ? h("span", { class: "demo-mark" }, "DEMO") : "…", hint(PAGE_EXPLAIN, "the Kalshi page")),
        tabsSlot,
        strip,
        h("span", { class: "k-topbar-acts" }, refresh, " ", money, " ", historyBtn),
      ),
      cashHost,
      history,
    );
  clear(root, top, oldMsg, problem, waitMsg, drawMsg, body);
  draw();

  const t = { action: "buy", side: "yes" };
  const tName = h("span", { class: "w" }, "pick a market");
  let tab = "predictions";
  let tPred = "";
  let tPerp = "";
  const drawTitle = () => clear(tName, tab === "perps" ? tPerp || "PERPS" : tPred || "pick a market");
  const kind = h("div", { class: "k-kind" });
  const inst = h("div", { class: "k-inst" }, "Pick a market");
  const rulesBox = h("div", { class: "k-rules", hidden: true });
  const rulesBtn = h("button", { type: "button", class: "mini", hidden: true, "aria-expanded": "false" }, "Rules") as HTMLButtonElement;
  const termsHost = h("div", { class: "k-terms" });
  let seriesTk = "";
  let termsFor = "";
  const readTerms = async () => {
    const s = seriesTk;
    if (!s || termsFor === `${site}|${s}`) return;
    termsFor = `${site}|${s}`;
    clear(termsHost, note("Reading…"));
    const r = await get(`/api/kalshi/terms?ticker=${encodeURIComponent(s)}`);
    if (s !== seriesTk) return;
    const err = errorOf(r);
    if (err || r.data.site !== site) {
      termsFor = "";
      return clear(termsHost, note(`Settlement sources not read: ${err ?? "another site"}`, "warn"));
    }
    const src: any[] = Array.isArray(r.data.settlement_sources) ? r.data.settlement_sources : [];
    const contract = [safeLink(r.data.contract_url, "Contract"), safeLink(r.data.contract_terms_url, "Contract terms")].filter(Boolean);
    clear(
      termsHost,
      src.length
        ? h("p", {}, h("span", { class: "dim" }, "Settles from "),...src.flatMap((x, i) => [i ? " · " : "", safeLink(x.url, String(x.name || x.url)) ?? String(x.name ?? "")]))
        : null,
      contract.length ? h("p", {}, ...contract.flatMap((a, i) => [i ? " · " : "", a])) : null,
    );
  };
  rulesBtn.addEventListener("click", () => {
    rulesBox.hidden = !rulesBox.hidden;
    rulesBtn.setAttribute("aria-expanded", String(!rulesBox.hidden));
    if (!rulesBox.hidden) readTerms();
  });
  const px = h("div", { class: "k-px" });
  const chg = h("div", { class: "k-chg" });
  const chartBox = h("div", { class: "k-chart" });
  const liveWhyEl = h("div", { class: "dim k-why" });
  const formEl = h("div", { class: "dim k-why k-form" });
  const tfHost = h("div", {});
  const studyHost = h("div", {});
  const quote = h("div", { class: "k-quote" });
  const bookHost = h("div", {});
  const bookLiveEl = h("p", { class: "small", "data-k": "book-live" });
  const tapeHost = h("div", { class: "k-tape-host" });
  let tape: any[] = [];
  let tapeSrc = "";
  let day: any = null;
  const posLine = h("div", {});
  const bigBuy = h("div", { class: "k-big" });
  const costEl = h("p", { class: "k-cost", "data-k": "cost" });
  const odds = h("input", {
    "aria-label": "Your odds %",
    inputmode: "decimal",
    autocomplete: "off",
  }) as HTMLInputElement;
  const oddsLabel = h("label", {}, "Your odds %", odds);
  const kellyEl = h("p", { class: "k-cost", "aria-live": "polite" });
  let ticketBalance: number | null = null;
  let picked = 0;
  let asked = 0;
  let mk: any = null;
  let lastQ: any = null;
  let held: any[] = [];
  let range: Range = "1d";
  let candlesOn = false;
  let hist: { range: Range; candles: Candle[]; basis: string | null; src: string } | null = null;
  let histWhy: Child = "";
  let liveBuf: Candle[] = [];
  let kc: KChart | null = null;
  let view: "coin" | "market" = "market";
  let coinId: string | null = null;
  let coinPts: Candle[] = [];
  let coinWhy: Child = "";
  let coinAsk = 0;
  let factsOk = true;
  let strikeOk = true;
  let freshWhy = "";
  let freshTimer: ReturnType<typeof setTimeout> | null = null;
  let bars: Candle[] | null = null;
  let liveSeedC: Candle[] | null = null;
  let liveWhy: Child = "";
  let skew = 0;
  const nowS = () => (Date.now() + skew) / 1000;
  const sizes = h("span", { class: "k-sz" });
  const noCash = h("div", {});
  const index = h("div", {});
  const count = input("Count", "1");
  const limit = input("Limit ¢");
  const slip = input("Slippage ¢", "", "rest");
  const stop = input("Stop ¢", "", "none");
  const floor = input("Sell no lower than ¢");
  const stopLabel = h("label", {}, "Stop ¢", stop);
  const stopNote = h("span", { class: "dim small k-stop-note" }, STOP_ONLY);
  const stopShown = (on: boolean) => (stopLabel.hidden = stopNote.hidden = !on);
  const floorLabel = h("label", { hidden: true }, "Sell no lower than ¢", floor);
  const floorRisk = h("span", { class: "dim", hidden: true }, " May not sell in a fast fall.");
  let stopKind = "market";
  let floorTyped = false;
  const kindSeg = () =>
    seg(["at market", "at my price"], "at market", (n) => {
      stopKind = n === "at market" ? "market" : "price";
      drawStop();
    });
  let kindEl = kindSeg();
  const stopHow = h("p", { hidden: true }, kindEl, " ", hint(STOP_SAID, "watched stops"), floorRisk);
  const newStop = () => {
    stopKind = "market";
    floorTyped = false;
    const fresh = kindSeg();
    kindEl.replaceWith(fresh);
    kindEl = fresh;
    drawStop();
  };
  const drawStop = () => {
    const on = !!stop.value.trim() && t.action === "buy";
    stopHow.hidden = !on;
    floorLabel.hidden = floorRisk.hidden = !on || stopKind !== "price";
    if (!floorTyped) {
      const st = whole(stop.value);
      floor.value = st !== null && !Number.isNaN(st) ? String(Math.max(1, st - 2)) : "";
    }
  };
  floor.addEventListener("input", () => (floorTyped = true));
  const pv = h("div", { "aria-live": "polite" });
  const previewBtn = h("button", { type: "button" }, "Preview") as HTMLButtonElement;
  const sendBtn = h("button", { type: "button", class: "send-demo" }, "Send (demo)") as HTMLButtonElement;
  stop.addEventListener("input", () => {
    if (stop.value.trim()) drawStop();
    else newStop();
  });
  const ticket = (): any | string => {
    const c = whole(count.value);
    const l = whole(limit.value);
    const s = whole(slip.value);
    const st = whole(stop.value);
    const fl = whole(floor.value);
    const stopped = st !== null && t.action === "buy";
    if (!ticker) return "Pick a market first.";
    if (!c || Number.isNaN(c)) return "Count: whole contracts, 1 or more.";
    if (!l || Number.isNaN(l)) return "Limit: whole cents, 1 to 99.";
    if (Number.isNaN(s as number) || Number.isNaN(st as number)) return "Slippage and stop: whole cents.";
    if (stopped && stopKind === "price" && (fl === null || Number.isNaN(fl))) return "Sell no lower than: whole cents.";
    return {
      ticker,
      action: t.action,
      side: t.side,
      count: c,
      limit_cents: l,
      ...(s !== null ? { slippage_cents: s } : {}),
      ...(stopped ? { stop_cents: st, stop_kind: stopKind, ...(stopKind === "price" ? { stop_floor_cents: fl } : {}) } : {}),
    };
  };
  const showPreview = (r: any) => {
    if (!r.ok) return clear(pv, note(String(r.refused ?? r.error ?? "refused"), "bad"));
    const p = r.preview;
    const left = (x: number | null | undefined) => (typeof x === "number" ? centsMoney(x) : "not read");
    const most = typeof p.unlisted_sales_cents === "number" && p.unlisted_sales_cents > 0 ? p.unlisted_sales_cents : 0;
    const daily = most ? `at least ${left(p.daily_left_cents)} of today's loss (a sale just made is counted at the most it could have lost, ${centsMoney(most)}, until Kalshi lists it)` : `${left(p.daily_left_cents)} of today's loss`;
    clear(
      pv,
      h(
        "div",
        { class: "pv" },
        r.instrument ? `${r.instrument} · ` : "",
        p.words,
        h("br", {}),
        num(`Cost ${centsMoney(p.cost_cents)} · fee about ${centsMoney(p.fee_cents)} · most you can lose about ${centsMoney(p.most_loss_cents)}${p.opening ? ` · pays ${centsMoney(p.pays_cents)} if right` : ""}`, r.src),
        h("br", {}),
        p.opening ? `Left after it: ${left(p.per_order_left_cents)} per order · ${left(p.total_left_cents)} in total · ${daily}` :"A sale of what you hold: no limit stops it.",
        p.event_cap_status ? h("br", {}) : null,
        p.event_cap_status ? h("span", { class: p.event_cap_status.includes("unchecked") ? "warn" : "" }, String(p.event_cap_status)) : null,
      ),
      r.disk_note ? note(String(r.disk_note), "warn") : null,
    );
  };
  previewBtn.addEventListener("click", async () => {
    const tk = ticket();
    if (typeof tk === "string") return clear(pv, note(tk, "bad"));
    const tapped = picked;
    clear(pv, note("Reading Kalshi…"));
    const r = await post("/api/kalshi/preview", { site, page: pageBuild(), ticket: tk });
    if (tapped !== picked) return;
    const err = errorOf(r);
    if (err) return clear(pv, note(err, "bad"));
    showPreview(r.data);
  });
  let sends = 0;
  sendBtn.addEventListener("click", async () => {
    const tk = ticket();
    if (typeof tk === "string") return clear(pv, note(tk, "bad"));
    const [at, n] = [picked, ++sends];
    const moved = () => (at !== picked ? "no longer in view" : n !== sends ? "an earlier Send" : null);
    sendBtn.disabled = true;
    clear(pv, note("Sending…"));
    const a = await followTap({
      site,
      words: `Send ${tk.action.toUpperCase()} ${tk.count} ${tk.side.toUpperCase()} ${tk.ticker} at ${cents(tk.limit_cents)}`,
      path: "/api/kalshi/send",
      body: { site, page: pageBuild(), ticket: tk },
      read: readOne,
      lead: (d) => (moved() ? `${d?.instrument || tk.ticker} (${moved()}) · ` : d?.sent && d.instrument ? `${d.instrument} · ` : ""),
      page: {
        root,
        show: (...lines) => {
          if (n === sends) sendBtn.disabled = false;
          clear(moved() ? offMsg : pv, ...lines);
        },
      },
    });
    if (a.data?.sent && !moved()) newStop();
  });
  const COST_SRC = "worked out on this page from Count, Limit ¢ and Slippage ¢; the Preview reads Kalshi";
  const drawKelly = () => {
    oddsLabel.hidden = t.action !== "buy";
    kellyEl.hidden = t.action !== "buy";
    const l = whole(limit.value);
    const s = whole(slip.value) ?? 0;
    const price = l === null || Number.isNaN(l) || Number.isNaN(s) ? NaN : Math.min(99, l + s);
    const q = odds.value.trim() ? Number(odds.value) : NaN;
    clear(kellyEl, kellyWords(price, q, ticketBalance));
  };
  odds.addEventListener("input", drawKelly);
  const drawCost = () => {
    const line = costLine(t.action, t.side, whole(count.value), whole(limit.value), whole(slip.value));
    clear(costEl, line ? num(line, COST_SRC) : "");
    drawKelly();
  };
  const actSeg = seg(["buy", "sell"], "buy", (n) => {
    t.action = n;
    stopShown(n === "buy");
    drawStop();
    drawCost();
  });
  const sideSeg = seg(["yes", "no"], "yes", (n) => {
    t.side = n;
    drawCost();
  });
  for (const f of [count, limit, slip]) f.addEventListener("input", drawCost);
  const asks = () => {
    const q = lastQ ?? mk ?? {};
    return { yes: typeof q.yes_ask === "number" ? q.yes_ask : null, no: typeof q.yes_bid === "number" ? 100 - q.yes_bid : null };
  };
  const buyAt = (side: "yes" | "no") => {
    if (typeof asks()[side] !== "number") return;
    t.action = "buy";
    t.side = side;
    actSeg.set("buy");
    sideSeg.set(side);
    stopShown(true);
    limit.value = String(Math.round(asks()[side] as number));
    drawStop();
    drawCost();
  };
  const drawBig = () => {
    if (!ticker) return clear(bigBuy);
    const a = asks();
    const b = (side: "yes" | "no") => {
      const el = h("button", { type: "button", class: `k-buy-${side}` }, `BUY ${side.toUpperCase()} ${cents(a[side])}`) as HTMLButtonElement;
      el.disabled = typeof a[side] !== "number";
      el.addEventListener("click", () => buyAt(side));
      return el;
    };
    clear(bigBuy, b("yes"), b("no"));
  };
  const bookBox = h("div", {}, bookHost, bookLiveEl);
  tapeHost.hidden = true;
  const bookTabs = seg(["book", "trades"], "book", (n) => {
    bookBox.hidden = n !== "book";
    tapeHost.hidden = n !== "trades";
  }, (n) => (n === "book" ? "Book" : "Trades"));
  const viewSwitch = h("span", { class: "k-vs" });
  const coinBar = h("span", { class: "k-coin-bar", hidden: true });
  const targetBar = h("div", { class: "k-target-bar", hidden: true });
  const predBrief = h("div", { class: "k-brief", hidden: true });
  const predNews = h("div", {});
  const splitBar = h("div", { class: "k-split-bar" });
  const marketView = h(
    "div",
    { class: "k-mv" },
    h("div", { class: "k-head" }, kind, rulesBtn),
    inst,
    rulesBox,
    px,
    chg,
    splitBar,
    quote,
    h("div", { class: "k-vrow" }, viewSwitch, coinBar),
    targetBar,
    liveWhyEl,
    chartBox,
    formEl,
    tfHost,
    studyHost,
    predBrief,
    index,
    h("p", { class: "k-bt" }, bookTabs),
    bookBox,
    tapeHost,
  );
  const quickSz = h(
    "div",
    { class: "k-quick-sz", role: "group", "aria-label": "Quick contract sizes" },
    h("span", { class: "dim small" }, "Size"),
    ...[1, 5, 10, 25, 100].map((n) =>
      h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            count.value = String(n);
            drawCost();
          },
        },
        String(n),
      ),
    ),
  );
  const predictions = h(
    "div",
    {},
    posLine,
    noCash,
    bigBuy,
    h("div", {}, actSeg, " ", sideSeg),
    quickSz,
    h("div", { class: "k-fields" }, h("label", {}, "Count", count), h("label", {}, "Limit ¢", limit), h("label", {}, "Slippage ¢", slip), stopLabel, stopNote, floorLabel),
    h("div", { class: "k-payoff-card" }, costEl, oddsLabel, kellyEl),
    stopHow,
    pv,
    h("p", {}, previewBtn, " ", sendBtn),
  );
  const perpsBody = h("div", {});
  const perpsRefresh = h("button", { type: "button", class: "mini" }, "Refresh") as HTMLButtonElement;
  const perpsMsg = h("div", { "aria-live": "polite" });
  const pv2 = {
    head: h("div", { class: "k-kind" }),
    name: h("div", { class: "k-name" }),
    px: h("div", { class: "k-px" }),
    chg: h("div", { class: "k-chg" }),
    kpi: h("div", { class: "k-kpi-strip" }),
    why: h("div", { class: "dim k-why" }),
    chart: h("div", { class: "k-chart" }),
    form: h("div", { class: "dim k-why k-form" }),
    tf: h("div", {}),
    studies: h("div", {}),
    list: h("div", { class: "k-list" }),
    book: h("div", {}),
    bookLive: h("p", { class: "small" }),
    tape: h("div", {}),
    fund: h("div", {}),
    pos: h("div", {}),
  };
  const sub2 = h("div", { class: "dim k-under" });
  const perpBrief = h("div", { class: "k-brief", hidden: true });
  const perpNews = h("div", {});
  const perpBookBox = h("div", { class: "k-rail-pane" }, pv2.book, pv2.bookLive);
  const perpTapeBox = h("div", { class: "k-rail-pane", hidden: true }, pv2.tape);
  const perpBookTabBtn = h("button", { type: "button", class: "mini", "aria-pressed": "true" }, "Order Book") as HTMLButtonElement;
  const perpTapeTabBtn = h("button", { type: "button", class: "mini", "aria-pressed": "false" }, "Recent Trades") as HTMLButtonElement;
  const setPerpRailTab = (which: "book" | "trades") => {
    perpBookBox.hidden = which !== "book";
    perpTapeBox.hidden = which !== "trades";
    perpBookTabBtn.setAttribute("aria-pressed", String(which === "book"));
    perpTapeTabBtn.setAttribute("aria-pressed", String(which === "trades"));
  };
  perpBookTabBtn.addEventListener("click", () => setPerpRailTab("book"));
  perpTapeTabBtn.addEventListener("click", () => setPerpRailTab("trades"));
  const perpRail = h("aside", { class: "k-perp-rail" }, h("div", { class: "seg k-rail-tabs" }, perpBookTabBtn, perpTapeTabBtn), perpBookBox, perpTapeBox);
  const perpEmpty = h("div", { class: "k-perp-empty dim" }, "Select a perpetual contract from the left rail to inspect chart, depth, funding & contract specs.");
  const perpUpper = h(
    "div",
    { class: "k-perp-upper", hidden: true },
    h("div", { class: "k-perp-hero" }, pv2.head, pv2.name, sub2, h("div", { class: "k-perp-px-row" }, pv2.px, pv2.chg), pv2.kpi),
    h(
      "div",
      { class: "k-perp-split" },
      h("div", { class: "k-perp-chart-col" }, pv2.why, pv2.chart, pv2.form, pv2.tf, pv2.studies, perpBrief),
      perpRail,
    ),
  );
  type DockTab = "pos" | "margin" | "fund" | "specs";
  let dockTab: DockTab = "margin";
  const dockPosPane = h("div", { class: "k-dock-pane", hidden: true }, pv2.pos, h("div", { class: "dim small k-perp-note" }, "Orders for perps are not built yet."));
  const dockMarginPane = h("div", { class: "k-dock-pane" }, perpsMsg, perpsBody);
  const dockFundPane = h("div", { class: "k-dock-pane", hidden: true }, pv2.fund);
  const dockSpecsPane = h("div", { class: "k-dock-pane", hidden: true }, pv2.list);
  const dockBtns: Record<DockTab, HTMLButtonElement> = {
    pos: h("button", { type: "button", class: "mini", "aria-pressed": "false" }, "Positions") as HTMLButtonElement,
    margin: h("button", { type: "button", class: "mini", "aria-pressed": "true" }, "Margin & Balances") as HTMLButtonElement,
    fund: h("button", { type: "button", class: "mini", "aria-pressed": "false" }, "Funding History") as HTMLButtonElement,
    specs: h("button", { type: "button", class: "mini", "aria-pressed": "false" }, "Contract Specs") as HTMLButtonElement,
  };
  const setDockTab = (next: DockTab) => {
    dockTab = next;
    dockPosPane.hidden = next !== "pos";
    dockMarginPane.hidden = next !== "margin";
    dockFundPane.hidden = next !== "fund";
    dockSpecsPane.hidden = next !== "specs";
    for (const [k, btn] of Object.entries(dockBtns) as [DockTab, HTMLButtonElement][]) {
      btn.setAttribute("aria-pressed", String(k === next));
    }
  };
  for (const [k, btn] of Object.entries(dockBtns) as [DockTab, HTMLButtonElement][]) {
    btn.addEventListener("click", () => setDockTab(k));
  }
  const perpDock = h(
    "div",
    { class: "k-dock" },
    h("div", { class: "seg k-dock-tabs" }, dockBtns.pos, dockBtns.margin, dockBtns.fund, dockBtns.specs),
    dockPosPane,
    dockMarginPane,
    dockFundPane,
    dockSpecsPane,
  );
  const perpView = h("div", { class: "k-perp" }, perpEmpty, perpUpper, perpDock);
  let perpDay: any = null;
  let perpLiveSrc = "";
  let perpPicked = 0;
  let perpAsked = 0;
  let perpTk = "";
  let perpMk: any = null;
  let perpRange: Range = "1d";
  let perpCandles = false;
  let perpHist: { range: Range; candles: Candle[]; src: string } | null = null;
  let perpWhy: Child = "";
  let perpLive: Candle[] = [];
  let perpKc: KChart | null = null;
  let perpBars: Candle[] | null = null;
  let perpSeed: Candle[] | null = null;
  let perpLiveWhy: Child = "";
  const perpSizes = h("span", { class: "k-sz" });
  let perpPos: any[] = [];
  let perpPosSrc = "";
  let perpsData: any = null;
  let perpQuery = "";
  let perpCat: "All" | PerpCategory = "All";
  let perpOpenOnly = false;
  let perpHideMock = true;
  let perpSort: "vol" | "fund" | "lev" | "name" = "vol";
  const dollars = (v: number) => usd(Math.round(v * 10000) / 10000);
  const perpShown = (): Candle[] | null => (perpRange === "live" ? liveBars(perpSeed ?? [], perpLive, false) : perpHist && perpHist.range === perpRange ? perpHist.candles : null);
  const drawPerpPx = () => {
    const m = perpMk;
    if (!m) return;
    const now = typeof m.price === "number" ? m.price : null;
    const pd = perpDisplay(m);
    clear(
      pv2.px,
      num(usd(now), m.src),
      pd.spotPrice !== null ? h("span", { class: "k-spot-equiv dim" }, ` ≈ ${fmtSpotPrice(pd.spotPrice)} / ${pd.asset}`) : null,
    );
    const c = measured(perpRange, perpShown(), Date.now() / 1000);
    const d = change(c, now);
    const pct = d !== null && c[0].close ? (d / c[0].close) * 100 : null;
    const closed = m.open ? h("span", { class: "k-pill" }, "● OPEN") : h("span", { class: "k-pill" }, m.next_open ? `Closed until ${nyDay(m.next_open)} ET` : "Closed");
    const dayInfo = perpDay && !perpDay.error && typeof perpDay.change_pct === "number" ? h("span", { class: `small ${perpDay.change_pct >= 0 ? "up" : "down"}` }, `24h ${perpDay.change_pct >= 0 ? "+" : ""}${perpDay.change_pct.toFixed(2)}%`) : null;
    clear(pv2.chg, changeEl(pct, changeWords(perpRange, c, Date.now() / 1000), (v) => `${v.toFixed(2)}%`, perpRange === "live" ? undefined : perpHist?.src), dayInfo ? " · " : null, dayInfo, " ", closed);
  };
  const drawPerpChart = () => {
    const why = perpRange === "live" ? perpLiveWhy || "Prices read every five seconds while this tab is open are drawn here." : perpWhy || "Reading Kalshi's history…";
    const raw = perpShown();
    perpBars = barsOf(perpRange, raw, perpLive, perpSeed, perpCandles);
    const lines: Strike[] = [];
    if (perpMk && typeof perpMk.reference_price === "number" && Number.isFinite(perpMk.reference_price)) {
      lines.push({ price: perpMk.reference_price, title: "ref", color: "#6b7280", width: 1, style: 2 });
    }
    const mine = perpPos.find((x) => x.ticker === perpTk && typeof x.entry === "number" && Number.isFinite(x.entry));
    if (mine) lines.push({ price: mine.entry, title: "entry", color: "#5ecbff", width: 1, style: 2 });
    perpKc = drawChartIn(pv2.chart, perpKc, perpBars, why, perpCandles, dollars, perpRange === "live" ? LIVE_SPAN : 0, keptInds(), lines);
    clear(pv2.why, perpRange === "live" && perpKc ? perpLiveWhy : "");
    clear(pv2.form, perpKc ? formingWords(perpRange, raw, perpBars) : "");
    drawSizes(perpSizes, perpRange, !!raw?.length, drawPerpChart);
    drawStudies(pv2.studies, perpBars, drawPerpChart);
  };
  const drawPerpBrief = () => {
    const m = perpMk;
    if (!m) {
      perpBrief.hidden = true;
      clear(perpBrief);
      return;
    }
    const pd = perpDisplay(m);
    const stats: string[] = [];
    if (pd.spotPrice !== null) stats.push(`Spot equiv ≈ ${fmtSpotPrice(pd.spotPrice)} / ${pd.asset}`);
    if (typeof m.funding?.rate === "number" && Number.isFinite(m.funding.rate)) {
      stats.push(m.funding.rate > 0 ? "Positive funding (longs pay shorts)" : m.funding.rate < 0 ? "Negative funding (shorts pay longs)" : "Funding neutral (0%)");
    }
    if (typeof m.leverage === "number" && m.leverage > 0) stats.push(`Up to ${m.leverage.toFixed(1)}x multiplier`);
    if (typeof m.volume_24h_usd === "number" && m.volume_24h_usd > 0) stats.push(`24h vol ${fmtCompactUsd(m.volume_24h_usd)}`);
    renderBrief(perpBrief, pd.unitLabel ? `Contract unit: ${pd.unitLabel}` : "", pd.description, stats, perpNews);
  };
  const drawPerpList = () => {
    const m = perpMk;
    if (!m) return;
    const f = m.funding;
    const hours = m.open ? (m.next_close ? `open until ${nyDay(m.next_close)} ET` : "around the clock") : m.next_open ? `closed until ${nyDay(m.next_open)} ET` : "closed";
    const big = (v: unknown) => fmtCompactUsd(v);
    const src = perpLiveSrc || m.src;
    const row = (k: string, v: string, s = src) => h("div", {}, h("span", { class: "dim" }, k), " ", num(v, s));
    const sizes = typeof m.bid_size === "number" || typeof m.ask_size === "number" ? ` · sizes ${typeof m.bid_size === "number" ? m.bid_size.toLocaleString("en-US") : "—"} × ${typeof m.ask_size === "number" ? m.ask_size.toLocaleString("en-US") : "—"}` : "";
    const d = perpDay && !perpDay.error ? perpDay : null;
    const fPct = f && typeof f.rate === "number" ? fmtFundingPct(f.rate) : NOT_READ;
    const fCd = f?.next ? fundingCountdown(f.next) : "";
    const basis = basisPct(m.settlement_mark ?? m.price, m.reference_price);
    const pd = perpDisplay(m);
    const kpiItem = (lbl: string, val: HTMLElement | string, sub?: string, cls = "") =>
      h("div", { class: "k-kpi" }, h("span", { class: "label" }, lbl), h("span", { class: `num k-kpi-v ${cls}`.trim() }, val), sub ? h("span", { class: "dim small" }, sub) : null);
    clear(
      pv2.kpi,
      kpiItem("Mark", typeof m.settlement_mark === "number" ? dollars(m.settlement_mark) : dollars(m.price)),
      pd.spotPrice !== null ? kpiItem("Spot Equiv", fmtSpotPrice(pd.spotPrice), `per ${pd.asset} (${pd.unitLabel})`) : null,
      kpiItem("Index / Ref", typeof m.reference_price === "number" ? dollars(m.reference_price) : "—", basis !== null ? `Basis ${basis >= 0 ? "+" : ""}${basis.toFixed(2)}%` : undefined),
      kpiItem("Funding", fPct, fCd || (f?.next ? nyDay(f.next) : undefined), fundingCls(f?.rate)),
      kpiItem("24h Vol", big(m.volume_24h_usd)),
      kpiItem("Open Int", big(m.open_interest_usd), typeof m.open_interest === "number" ? `${many(m.open_interest)} ct` : undefined),
      kpiItem("24h H / L", d && typeof d.high === "number" ? `${dollars(d.high)} / ${dollars(d.low)}` : "—", typeof m.liquidation_mark === "number" ? `Liq ${dollars(m.liquidation_mark)}` : undefined),
    );
    clear(
      pv2.list,
      pd.contractSize !== null ? row("Contract size", pd.unitLabel || String(pd.contractSize), m.src) : null,
      row("Multiplier", typeof m.leverage === "number" ? `up to ${m.leverage.toFixed(1)}x` : "—", m.src),
      row("Hours", hours, m.src),
      row("24h volume", big(m.volume_24h_usd)),
      row("Funding", f && typeof f.rate === "number" ? `${fPct}${fCd ? ` (${fCd})` : ""} · next ${nyDay(f.next)} ET` : NOT_READ, `${src} · raw ${f?.rate ?? "—"}`),
      row("Open interest", typeof m.open_interest === "number" ? `${m.open_interest.toLocaleString("en-US")} (${big(m.open_interest_usd)})` : "—"),
      row("Bid / ask", `${usd(m.bid)} / ${usd(m.ask)}${sizes}`),
      typeof m.reference_price === "number" ? row("Reference price", dollars(m.reference_price)) : null,
      typeof m.settlement_mark === "number" ? row("Mark price", dollars(m.settlement_mark)) : null,
      typeof m.liquidation_mark === "number" ? row("Liquidation mark", dollars(m.liquidation_mark)) : null,
      d && typeof d.high === "number" ? row("Day high / low", `${dollars(d.high)} / ${dollars(d.low)} as of ${clock(m.read_at, true)}`, d.src) : null,
      d && typeof d.volume === "number" ? row("Day volume", `${many(d.volume)} contracts as of ${clock(m.read_at, true)}`, d.src) : null,
      h("div", {}, hint(PERP_WORDS, "perp words")),
    );
  };
  let perpBookLive = false;
  let perpLastBook: any = null;
  const drawPerpBook = (b: any, live: boolean) => {
    if (!b) return clear(pv2.book);
    if (b.error) return clear(pv2.book, note(`Book not read: ${String(b.error)}`, "warn"));
    perpLastBook = b;
    const src = String(b.src ?? "");
    const body = bookRows(b.bids, b.asks, dollars, src);
    clear(
      pv2.book,
      body.length ? bookMetaBar(b.bids, b.asks, "perp") : null,
      body.length ? ktable(h("tr", {}, h("th", { colspan: "2" }, num("Bids", src)), h("th", { colspan: "2" }, num("Asks", src))), body, "k-book") : h("p", { class: "dim" }, "The book is empty."),
      h("p", { class: live ? "small" : "stale small" }, `book ${live ? "live" : "as of"} ${clock(b.read_at ?? b.at, true)}`),
    );
  };
  const drawPerpTape = (t: any) => {
    if (!t) return clear(pv2.tape);
    if (t.error) return clear(pv2.tape, note(`Trades not read: ${String(t.error)}`, "warn"));
    const rows = tradesOf(t.rows);
    clear(pv2.tape, rows.length ? ktable(heads(["Trade", "Price", "Contracts", "Taker"]), tapeRows(rows, dollars, String(t.src ?? "")), "k-tape") : h("p", { class: "dim" }, "No trades listed."));
  };
  const drawPerpFunding = (f: any) => {
    if (!f) return clear(pv2.fund);
    if (f.error) return clear(pv2.fund, note(`Funding history not read: ${String(f.error)}`, "warn"));
    const rows: any[] = Array.isArray(f.rows) ? f.rows.slice(0, 8) : [];
    const src = String(f.src ?? "");
    dockBtns.fund.textContent = rows.length ? `Funding History (${rows.length})` : "Funding History";
    clear(
      pv2.fund,
      rows.length
        ? ktable(
            heads(["Funding at", "Rate", "Mark"]),
            rows.map((x) =>
              h(
                "tr",
                {},
                h("td", { class: "dim" }, `${nyDay(x.at)} ET`),
                h("td", { class: `num ${fundingCls(x.rate)}`, title: `raw: ${String(x.rate)}` }, num(fmtFundingPct(x.rate), `${src} · raw ${String(x.rate)}`)),
                h("td", { class: "num" }, num(usd(x.mark), src)),
              ),
            ),
            "k-fund",
          )
        : h("p", { class: "dim" }, "No funding in the last week."),
    );
  };
  const perpLiveFeed = (d: any) => {
    if (!perpMk) return;
    const q = d.quotes?.[perpTk];
    if (q && q.fresh) {
      for (const k of ["bid_size", "ask_size", "reference_price", "settlement_mark", "liquidation_mark", "open_interest", "open_interest_usd", "volume_24h_usd"]) if (typeof q[k] === "number") perpMk[k] = q[k];
      if (q.funding && typeof q.funding.rate === "number") perpMk.funding = q.funding;
      perpLiveSrc = String(d.src ?? "");
      if (typeof q.price === "number") perpPrice({ ticker: perpTk, price: q.price, bid: q.bid, ask: q.ask, open: perpMk.open }, String(q.at ?? d.read_at ?? ""));
      else drawPerpList();
    }
    const own = d.book && d.book.ticker === perpTk ? d.book : null;
    if (own?.live) {
      perpBookLive = true;
      drawPerpBook(own, true);
      clear(pv2.bookLive);
    } else {
      const was = perpBookLive;
      perpBookLive = false;
      if (was && perpLastBook) drawPerpBook(perpLastBook, false);
      if (own) clear(pv2.bookLive, h("span", { class: "warn" }, num(String(own.said || "book not live"), String(own.src ?? ""))));
      else if (was) clear(pv2.bookLive, h("span", { class: "warn" }, "book not live: the live feed no longer follows this perp"));
    }
    if (d.trades && d.trades.ticker === perpTk) drawPerpTape(d.trades);
  };
  const drawPerpPos = () => {
    const mine = perpPos.filter((x) => x.ticker === perpTk);
    clear(
      pv2.pos,
      ...mine.map((x) => {
        const u = typeof x.unrealized === "number" ? x.unrealized : null;
        const pct = u !== null && typeof x.margin_used === "number" && x.margin_used > 0 ? (u / x.margin_used) * 100 : null;
        return h(
          "p",
          { class: "k-pos" },
          num(`${x.position > 0 ? "Long" : "Short"} ${Math.abs(x.position)}`, perpPosSrc),
          typeof x.leverage === "number" ? ` · ${x.leverage.toFixed(1)}x multiplier` : "",
          ` · entry ${usd(x.entry)} · `,
          u === null ? h("span", { class: "warn" }, "result not read") : h("span", { class: u >= 0 ? "up" : "down" }, `${u >= 0 ? "▲" : "▼"} ${usd(Math.abs(u))}${pct === null ? "" : ` (${Math.abs(pct).toFixed(1)}%)`}`),
          typeof x.liquidation === "number" ? ` · liquidates at ${usd(x.liquidation)}` : "",
        );
      }),
    );
  };
  const loadPerpHistory = async () => {
    if (!perpMk) return;
    const p = perpPicked;
    const a = ++perpAsked;
    drawPerpPx();
    if (perpRange === "live") {
      drawPerpChart();
      if (perpSeed) return;
    } else {
      perpHist = null;
      perpWhy = "";
      drawPerpChart();
    }
    const r = await get(`/api/kalshi/perps/history?ticker=${encodeURIComponent(perpTk)}&range=${rangeForBackend(perpRange)}`);
    if (p !== perpPicked || a !== perpAsked || (!errorOf(r) && (r.data.ticker !== perpTk || r.data.site !== perpsSite))) return;
    const err = errorOf(r);
    if (perpRange === "live") {
      if (!err) perpSeed = liveSeed(r.data.candles ?? [], Date.now() / 1000);
      perpLiveWhy = err ? notRead("History", err) : "";
      drawPerpChart();
      return drawPerpPx();
    }
    perpWhy = err ? notRead("History", err) : "Kalshi has no price for this market in this range.";
    perpHist = err ? null : { range: perpRange, candles: sliceForRange(r.data.candles ?? [], perpRange, Date.now() / 1000), src: String(r.data.src ?? "") };
    drawPerpChart();
    drawPerpPx();
  };
  const perpPick = async (tk: string) => {
    const p = ++perpPicked;
    perpTk = tk;
    perpMk = null;
    perpHist = null;
    perpLive = [];
    perpSeed = null;
    perpLiveWhy = "";
    perpKc?.dispose();
    perpKc = null;
    perpEmpty.hidden = true;
    perpUpper.hidden = false;
    for (const el of Object.values(pv2)) clear(el);
    clear(sub2);
    clear(perpNews);
    clear(perpBrief);
    perpBrief.hidden = true;
    for (const tr of perpsList.querySelectorAll("tr[data-perp]")) {
      tr.classList.toggle("k-sel", tr.getAttribute("data-perp") === tk);
    }
    perpDay = null;
    perpLiveSrc = "";
    perpBookLive = false;
    perpLastBook = null;
    clear(pv2.name, tk);
    tPerp = tk;
    drawTitle();
    const r = await get(`/api/kalshi/perps/market?ticker=${encodeURIComponent(tk)}`);
    if (p !== perpPicked) return;
    const err = errorOf(r);
    if (err) return clear(pv2.px, note(`Not read: ${err}`, "bad"));
    if (r.data.ticker !== tk || r.data.site !== perpsSite) return;
    perpMk = r.data;
    perpDay = r.data.day ?? null;
    perpLiveSrc = "";
    const pd = perpDisplay(r.data);
    tPerp = pd.name;
    drawTitle();
    clear(pv2.head, "PERP");
    clear(pv2.name, pd.name, typeof r.data.leverage === "number" ? h("span", { class: "k-lev" }, `${r.data.leverage.toFixed(1)}x`) : null);
    const subParts = [pd.unitLabel ? `${pd.unitLabel} contract` : "", r.data.underlying ? `${String(r.data.underlying)} perpetual` : "Perpetual", tk].filter(Boolean);
    clear(sub2, subParts.join(" · "));
    drawPerpBrief();
    void loadMiniNews(perpNews, pd.news, () => p === perpPicked);
    drawPerpBook(r.data.book, false);
    drawPerpTape(r.data.trades);
    drawPerpFunding(r.data.funding_history);
    clear(pv2.tf, rangeBar([...RANGES], perpRange, perpCandles, (x) => {
      perpRange = x;
      loadPerpHistory();
    }, (c) => {
      perpCandles = c;
      drawPerpChart();
    }, perpSizes));
    drawPerpList();
    drawPerpPos();
    loadPerpHistory();
    poll();
  };
  const perpPrice = (m: any, at: string) => {
    if (!perpMk || m.ticker !== perpTk) return;
    Object.assign(perpMk, { price: m.price, bid: m.bid, ask: m.ask, open: m.open });
    if (typeof m.price === "number") {
      const before = perpLive.length;
      livePush(perpLive, Date.parse(at) || Date.now(), m.price);
      try {
        if (!feedBars(perpRange, perpBars, perpKc, perpLive, perpCandles) && perpRange === "live" && perpLive.length !== before) drawPerpChart();
        else if (perpKc) clear(pv2.form, formingWords(perpRange, perpShown(), perpBars));
      } catch {
        drawFailed();
      }
    }
    drawPerpPx();
    drawPerpList();
    drawPerpBrief();
  };
  const perpsFilterBar = h("div", { class: "k-perp-filters" });
  const perpsSearchIn = h("input", {
    type: "search",
    placeholder: "Search BTC, ETH, NVDA…",
    "aria-label": "Filter perps",
    class: "k-perp-search",
  }) as HTMLInputElement;
  const perpsList = h("div", { class: "k-tw" });
  const perps = h(
    "div",
    { hidden: true },
    h(
      "div",
      { class: "k-perps-shell k-perps" },
      h("section", { class: "panel k-perp-picker" }, h("div", { class: "k-perp-picker-head" }, h("span", { class: "label" }, "Perps Markets"), h("span", {}, perpsRefresh, " ", hint(PERPS_SAID, "perps"))), perpsSearchIn, perpsFilterBar, perpsList),
      h("section", { class: "panel k-perp-stage" }, perpView),
    ),
  );
  let perpsTimer: ReturnType<typeof setTimeout> | null = null;
  let perpsSite = "";
  let perpsRead = 0;
  const table = (names: string[], rows: HTMLElement[]) => ktable(heads(names), rows);
  const marketRow = (m: any, src: string) => {
    const tk = String(m.ticker);
    const pd = perpDisplay(m);
    const name = h("button", { type: "button", class: "mini k-perp-name-btn" }, pd.name);
    name.addEventListener("click", () => perpPick(tk));
    const lev = typeof m.leverage === "number" ? h("span", { class: "k-lev k-lev-sm" }, `${m.leverage.toFixed(1)}x`) : null;
    const dot = h("span", { class: `k-status-dot ${m.open ? "" : "dim"}`, "data-k": "open", title: m.open ? "open" : "closed" }, m.open ? "●" : "○");
    const fRate = m.funding?.rate;
    const vol = typeof m.volume_24h_usd === "number" ? fmtCompactUsd(m.volume_24h_usd) : "";
    const subTxt = pd.unitLabel ? `${pd.unitLabel} · ${tk}` : tk;
    const csizeAttr = pd.contractSize !== null && pd.contractSize !== 1 && !/kpepe/i.test(pd.unitLabel) ? String(pd.contractSize) : null;
    return h(
      "tr",
      { class: perpTk && tk === perpTk ? "k-sel" : undefined, "data-perp": tk, "data-csize": csizeAttr },
      h("td", {}, h("div", { class: "w k-pm-top" }, dot, name, lev), h("div", { class: "dim small" }, num(subTxt, src))),
      h("td", { class: "num" }, h("div", { "data-k": "price" }, usd(m.price)), pd.spotPrice !== null ? h("div", { class: "dim small k-spot-sub", "data-k": "spot" }, `≈ ${fmtSpotPrice(pd.spotPrice)}`) : null, vol ? h("div", { class: "dim small" }, vol) : null),
      h("td", { class: `num ${fundingCls(fRate)}`, title: typeof fRate === "number" ? `raw: ${String(fRate)}` : undefined }, fmtFundingPct(fRate)),
    );
  };
  const renderPerpsList = () => {
    if (!perpsData) return;
    const d = perpsData;
    const all: any[] = d.markets ?? [];
    const mockCount = all.filter(isMockPerp).length;
    const nonMockExist = mockCount < all.length;
    const hideMockNow = perpHideMock && nonMockExist;
    const base = all.filter((m) => (!hideMockNow || !isMockPerp(m)) && (!perpOpenOnly || Boolean(m.open)));
    const catsPresent = (["Crypto", "Stocks", "Metals", "Macro", "Other"] as PerpCategory[]).filter((c) => base.some((m) => perpCategory(m) === c));
    const q = perpQuery.trim().toLowerCase();
    const filtered = base
      .filter((m) => perpCat === "All" || perpCategory(m) === perpCat)
      .filter((m) => !q || perpDisplay(m).searchText.includes(q))
      .slice()
      .sort((a, b) => {
        if (perpSort === "name") return perpDisplay(a).name.localeCompare(perpDisplay(b).name);
        if (perpSort === "lev") return Number(b.leverage ?? -1) - Number(a.leverage ?? -1);
        if (perpSort === "fund") return Math.abs(Number(b.funding?.rate ?? -999)) - Math.abs(Number(a.funding?.rate ?? -999));
        return Number(Boolean(b.open)) - Number(Boolean(a.open)) || Number(b.volume_24h_usd ?? -1) - Number(a.volume_24h_usd ?? -1);
      });
    const chip = (label: string, on: boolean, onclick: () => void) =>
      h("button", { type: "button", class: `mini${on ? " primary" : ""}`, "aria-pressed": String(on), onclick }, label);
    clear(
      perpsFilterBar,
      h(
        "div",
        { class: "k-pf-row" },
        chip("All", perpCat === "All", () => {
          perpCat = "All";
          renderPerpsList();
        }),
        ...catsPresent.map((c) =>
          chip(c, perpCat === c, () => {
            perpCat = c;
            renderPerpsList();
          }),
        ),
      ),
      h(
        "div",
        { class: "k-pf-row" },
        chip("Open only", perpOpenOnly, () => {
          perpOpenOnly = !perpOpenOnly;
          renderPerpsList();
        }),
        mockCount > 0 && nonMockExist
          ? chip(`Hide mock (${mockCount})`, perpHideMock, () => {
              perpHideMock = !perpHideMock;
              renderPerpsList();
            })
          : null,
        h("span", { class: "dim small k-pf-sp" }, "Sort:"),
        ...(["vol", "fund", "lev", "name"] as const).map((s) =>
          chip(s === "vol" ? "Vol" : s === "fund" ? "Fund" : s === "lev" ? "Lev" : "Name", perpSort === s, () => {
            perpSort = s;
            renderPerpsList();
          }),
        ),
      ),
    );
    const total = d.markets_total ?? all.length;
    const shown = filtered.length < total ? `${filtered.length} of ${total} markets · ` : `${filtered.length} market${filtered.length === 1 ? "" : "s"} · `;
    clear(
      perpsList,
      filtered.length ? table(["Market", "Price", "Funding"], filtered.map((m) => marketRow(m, d.markets_src))) : h("p", { class: "dim" }, "No matching perps markets."),
      h("div", { class: "dim small", "data-k": "perps-at" }, shown + "as of " + clock(d.read_at, true)),
    );
  };
  perpsSearchIn.addEventListener("input", () => {
    perpQuery = perpsSearchIn.value;
    renderPerpsList();
  });
  const drawPerps = (d: any) => {
    perpsData = d;
    const b = d.balances;
    const pos: any[] = d.positions ?? [];
    const mk: any[] = d.markets ?? [];
    if (perpsSite && String(d.site ?? "") !== perpsSite) {
      perpPicked++;
      perpTk = "";
      perpMk = null;
      perpKc?.dispose();
      perpKc = null;
      perpEmpty.hidden = false;
      perpUpper.hidden = true;
      tPerp = "";
      drawTitle();
    }
    perpsSite = String(d.site ?? "");
    perpPos = pos;
    perpPosSrc = String(d.positions_src ?? "");
    dockBtns.pos.textContent = pos.length ? `Positions (${pos.length})` : "Positions";
    if (perpMk) drawPerpPos();
    if (!perpTk && !pos.length && d.enabled === false) {
      setDockTab("margin");
    } else if (pos.length && dockTab === "margin" && !perpTk) {
      setDockTab("pos");
    }
    clear(perpsMsg);
    clear(
      perpsBody,
      h("p", { "data-k": "perps-site" }, "Perps · ", perpsSite === "live" ? h("span", { class: "live-mark" }, "LIVE") : h("span", { class: "demo-mark" }, "DEMO")),
      d.not_on ? h("p", { class: "dim" }, String(d.not_on)) : null,
      b
        ? h(
            "div",
            {},
            h("p", {}, "Settled funds ", num(usd(b.settled_funds), d.balances_src)),
            table(
              ["Subaccount", "Equity", "Available", "Initial", "Maintenance", "Positions", "Resting orders"],
              (b.subaccounts ?? []).map((x: any) => h("tr", {}, h("td", {}, String(x.subaccount) + " " + String(x.kind ?? "")), ...[x.equity, x.available, x.initial_margin, x.maintenance_margin, x.position_value, x.resting_orders_margin].map((v) => h("td", { class: "num" }, usd(v))))),
            ),
          )
        : null,
      pos.length
        ? table(
            ["Position", "Size", "Entry", "Mark", "P/L", "Liquidation"],
            pos.map((x) =>
              h(
                "tr",
                {},
                h("td", { class: "w" }, nameCell(String(x.ticker), mk.find((m) => m.ticker === x.ticker)?.title), " ", num("· " + String(x.subaccount) + " " + String(x.kind ?? ""), d.positions_src)),
                h("td", { class: "num" }, (x.position > 0 ? "long " : "short ") + Math.abs(x.position)),
                h("td", { class: "num" }, usd(x.entry)),
                h("td", { class: "num" }, usd(x.mark)),
                h("td", { class: "num " + (typeof x.unrealized === "number" ? (x.unrealized >= 0 ? "up" : "down") : "") }, typeof x.unrealized === "number" ? (x.unrealized >= 0 ? "▲ " : "▼ ") + usd(Math.abs(x.unrealized)) : "—"),
                h("td", { class: "num" }, usd(x.liquidation)),
              ),
            ),
          )
        : d.positions
          ? h("p", { class: "dim" }, "No perps positions.")
          : null,
    );
    renderPerpsList();
  };
  const perpsTick = async (read: number) => {
    perpsTimer = null;
    if (read !== perpsRead || perps.hidden || !root.isConnected) return;
    const r = await get("/api/kalshi/perps/prices");
    if (read !== perpsRead) return;
    const err = errorOf(r);
    clear(perpsMsg, err ? note("Prices not read: " + err, "bad") : null);
    if (!err && !perps.hidden && String(r.data.site ?? "") !== perpsSite) return loadPerps();
    if (!err && !perps.hidden) {
      const rows = [...perpsList.querySelectorAll("tr[data-perp]")] as HTMLElement[];
      for (const m of r.data.markets ?? []) {
        try {
          perpPrice(m, String(r.data.read_at ?? ""));
        } catch {
          drawFailed();
        }
        const row = rows.find((x) => x.dataset.perp === String(m.ticker));
        if (!row) continue;
        const pCell = row.querySelector('[data-k="price"]');
        if (pCell) pCell.textContent = usd(m.price);
        const spotCell = row.querySelector('[data-k="spot"]');
        const cs = Number(row.dataset.csize);
        if (spotCell && cs > 0 && typeof m.price === "number" && Number.isFinite(m.price)) spotCell.textContent = `≈ ${fmtSpotPrice(m.price / cs)}`;
        const open = row.querySelector('[data-k="open"]');
        if (open) {
          open.textContent = m.open ? "●" : "○";
          open.className = `k-status-dot ${m.open ? "" : "dim"}`;
          open.setAttribute("title", m.open ? "open" : "closed");
        }
      }
      const at = perpsList.querySelector('[data-k="perps-at"]');
      if (at) at.textContent = "as of " + clock(r.data.read_at, true);
    }
    if (!perps.hidden && root.isConnected) perpsTimer = setTimeout(() => perpsTick(read), 5000);
  };
  const loadPerps = async (): Promise<void> => {
    const read = ++perpsRead;
    if (perpsTimer) clearTimeout(perpsTimer);
    perpsRefresh.disabled = true;
    clear(perpsMsg);
    clear(perpsBody, note("Reading…"));
    clear(perpsList);
    const r = await get("/api/kalshi/perps");
    perpsRefresh.disabled = false;
    if (read !== perpsRead) return;
    const err = errorOf(r);
    if (err) return clear(perpsBody, note("Not read: " + err, "bad"));
    drawPerps(r.data);
    perpsTimer = setTimeout(() => perpsTick(read), 5000);
  };
  perpsRefresh.addEventListener("click", loadPerps);
  const ticketPanel = h("section", { class: "panel" }, h("h2", {}, "Ticket · ", tName), predictions);
  const predGrid = h("div", { class: "k-three" });
  const predWrap = h("div", { class: "k-pred-wrap" });
  const tabs = seg(["predictions", "perps"], "predictions", (n) => {
    tab = n;
    drawTitle();
    predWrap.hidden = n !== "predictions";
    perps.hidden = n !== "perps";
    if (n === "perps") loadPerps();
  });
  tabsSlot.append(tabs);
  const priceSay = (v: number) => cents(Math.round(v * 100) / 100);
  const shown = (): Candle[] | null => (range === "live" ? liveBars(liveSeedC ?? [], liveBuf, false) : hist && hist.range === range ? hist.candles : null);
  const drawPx = () => {
    if (!mk) return clear(px), clear(chg);
    const b = bigPrice(lastQ ?? mk);
    clear(px, b ? [num(priceSay(b.value), lastQ ? "Kalshi's websocket, ticker channel" : mk.src), h("span", { class: "dim" }, ` yes · ${b.basis}`)] : h("span", { class: "dim" }, "no trade and no two-sided quote"));
    const c = measured(range, shown(), nowS());
    clear(chg, changeEl(change(c, b?.value), changeWords(range, c, nowS()), priceSay, range === "live" ? undefined : hist?.src));
  };
  type CoinZoom = "1m" | "2m" | "5m" | "15m" | "30m" | "all";
  let coinZoom: CoinZoom = "all";
  let coinCandlesOn = false;
  let lastCoinPx: number | null = null;
  const coinZoomSecs: Record<CoinZoom, number | null> = { "1m": 60, "2m": 120, "5m": 300, "15m": 900, "30m": 1800, all: null };
  const coinStepSecs: Record<CoinZoom, number> = { "1m": 5, "2m": 10, "5m": 15, "15m": 30, "30m": 60, all: 60 };
  const coinHeardEl = h("span", { class: "dim small k-coin-heard", title: "Live CF Benchmarks ticks buffered in memory while open (up to 1 hour)" });
  const updateCoinHeard = () => {
    if (coinPts.length < 2) {
      coinHeardEl.textContent = "";
      return;
    }
    const span = coinPts[coinPts.length - 1].t - coinPts[0].t;
    coinHeardEl.textContent = span < 60 ? `${span}s heard` : `${Math.round(span / 60)}m heard`;
  };
  const visibleCoinPts = (): Candle[] => {
    const secs = coinZoomSecs[coinZoom];
    if (secs === null || !coinPts.length) return coinPts;
    const from = coinPts[coinPts.length - 1].t - secs;
    return coinPts.filter((p) => p.t >= from);
  };
  const coinSeriesData = (): Candle[] | null => {
    const pts = visibleCoinPts();
    if (!pts.length) return null;
    const step = coinStepSecs[coinZoom];
    const raw = coinCandlesOn ? coinCandles(pts, step) : coinLine(pts);
    const win = coinZoomSecs[coinZoom];
    return win === null ? raw : padCoinWindow(raw, win, coinCandlesOn ? step : Math.max(1, Math.ceil(win / 240)));
  };
  const drawTargetBar = () => {
    const strikes = strikeOk ? strikesOf(mk) : [];
    const target = strikes[0];
    if (!coinId || !target) {
      targetBar.hidden = true;
      clear(targetBar);
      return;
    }
    const cur = coinPts.length ? coinPts[coinPts.length - 1].close : lastCoinPx;
    targetBar.hidden = false;
    if (typeof cur === "number" && Number.isFinite(cur)) {
      const delta = cur - target.price;
      const above = delta >= 0;
      const signed = `${above ? "+" : "−"}${coinMoney(Math.abs(delta))}`;
      clear(
        targetBar,
        h("span", { class: "k-target-lbl" }, `Target ${coinMoney(target.price)}`),
        h("span", { class: "dim" }, "·"),
        h("span", { class: "num" }, `Now ${coinMoney(cur)}`),
        h("span", { class: `k-target-pill ${above ? "up" : "down"}` }, `${above ? "▲ ABOVE" : "▼ BELOW"} TARGET (${signed})`),
      );
    } else {
      clear(
        targetBar,
        h("span", { class: "k-target-lbl" }, `Target ${coinMoney(target.price)}`),
        h("span", { class: "dim small" }, "Waiting for live coin tick…"),
      );
    }
  };
  const drawCoinBar = () => {
    coinBar.hidden = view !== "coin" || !coinId;
    if (coinBar.hidden) return clear(coinBar);
    updateCoinHeard();
    clear(
      coinBar,
      seg(["1m", "2m", "5m", "15m", "30m", "all"], coinZoom, (z) => {
        coinZoom = z as CoinZoom;
        drawCoin();
      }, (z) => (z === "all" ? "All" : z)),
      seg(["line", "candles"], coinCandlesOn ? "candles" : "line", (m) => {
        coinCandlesOn = m === "candles";
        drawCoin();
      }),
      coinHeardEl,
    );
  };
  const drawPredBrief = () => {
    if (!mk) {
      predBrief.hidden = true;
      clear(predBrief);
      return;
    }
    const pd = predDisplay(mk, evTitle);
    const stats: string[] = [];
    const closes = factsOk ? closesWords(mk.close_time, nowS() * 1000) : "";
    if (closes) stats.push(`${closes[0].toUpperCase()}${closes.slice(1)}`);
    if (typeof mk.volume === "number" && Number.isFinite(mk.volume)) stats.push(`Vol ${many(mk.volume)}`);
    renderBrief(predBrief, pd.badge, pd.summary, stats, predNews);
  };
  const coinOff = () => {
    view = "market";
    coinId = null;
    coinPts = [];
    coinWhy = "";
    lastCoinPx = null;
    coinAsk++;
    tfHost.hidden = studyHost.hidden = false;
    coinBar.hidden = targetBar.hidden = true;
    clear(viewSwitch);
    clear(coinBar);
    clear(targetBar);
  };
  const drawCoin = () => {
    const strikes = strikeOk ? strikesOf(mk) : [];
    const data = coinSeriesData();
    kc = drawChartIn(chartBox, kc, data, coinWhy || "Reading the coin's price…", coinCandlesOn, coinMoney, 0, [], strikes);
    updateCoinHeard();
    drawTargetBar();
    clear(liveWhyEl);
    if (!coinId || !kc) return clear(formEl);
    const ks = strikes.map((k) => `${k.title} ${coinMoney(k.price)}`);
    const since = coinPts.length ? coinPts[0].t : null;
    clear(
      formEl,
      num(`${indexName(coinId)} as this program heard it${since !== null ? `, since ${clock(new Date(since * 1000).toISOString())}` : ""}`, "Kalshi's websocket, cfbenchmarks_value channel, as this program heard it (kept in memory about an hour; a gap in listening is left as a gap)"),
      !strikeOk ? h("span", { class: freshWhy ? "warn" : "dim" }, " · ", freshWhy || "strike not read yet") : ks.length ? h("span", {}, " · ", num(ks.join(" · "), String(mk?.src ?? ""))) : h("span", { class: "dim" }, " · ", "no strike in Kalshi's market read"),
    );
  };
  const loadCoin = async () => {
    if (!mk || !coinId) return;
    const p = picked;
    const a = ++coinAsk;
    const tk = ticker;
    const id = coinId;
    coinWhy = "";
    drawCoin();
    const r = await get(`/api/kalshi/index?ticker=${encodeURIComponent(tk)}`);
    if (p !== picked || a !== coinAsk || view !== "coin") return;
    const err = errorOf(r);
    if (!err && (r.data.ticker !== tk || r.data.site !== site || r.data.id !== id)) return;
    coinWhy = err ? notRead("Coin", err) : "Nothing heard yet for this coin: its price is drawn here as it comes.";
    if (!err) {
      const heard: Candle[] = [];
      for (const x of Array.isArray(r.data.points) ? r.data.points : []) if (Array.isArray(x)) coinPush(heard, Number(x[0]), Number(x[1]));
      const after = heard.length ? heard[heard.length - 1].t : -Infinity;
      for (const c of coinPts) if (c.t > after) coinPush(heard, c.t, c.close);
      coinPts = heard;
      if (heard.length) lastCoinPx = heard[heard.length - 1].close;
      updateCoinHeard();
    }
    drawCoin();
  };
  const liveCoin = (x: any) => {
    if (typeof x?.value === "number") lastCoinPx = x.value;
    if (coinId) drawTargetBar();
    if (view !== "coin" || !coinId || typeof x?.value !== "number") return;
    const prev = coinPts[coinPts.length - 1];
    const c = coinPush(coinPts, Math.floor(Date.parse(String(x.at ?? "")) / 1000), x.value);
    if (!c) return;
    updateCoinHeard();
    try {
      if (!coinCandlesOn && coinZoom === "all" && kc && prev && c.t - prev.t <= COIN_GAP_S) {
        kc.push(c);
      } else if (kc && (coinZoom !== "all" || coinCandlesOn)) {
        const data = coinSeriesData();
        if (data) kc.set(data);
      } else {
        drawCoin();
      }
    } catch {
      drawFailed();
    }
  };
  const drawSwitch = () => {
    clear(
      viewSwitch,
      coinId
        ? seg(["coin", "market"], view, (n) => {
            view = n === "coin" ? "coin" : "market";
            showView();
          }, (n) => (n === "coin" ? "Coin" : "Market"))
        : null,
    );
    drawCoinBar();
  };
  const showView = () => {
    tfHost.hidden = studyHost.hidden = view === "coin";
    drawCoinBar();
    drawTargetBar();
    if (view === "coin") void loadCoin();
    else drawChart();
  };
  const drawChart = () => {
    if (view === "coin") return drawCoin();
    const why = range === "live" ? liveWhy || "Prices from the live feed are drawn here as they come." : histWhy || "Reading Kalshi's history…";
    const raw = shown();
    bars = barsOf(range, raw, liveBuf, liveSeedC, candlesOn);
    const refLines: Strike[] = [{ price: 50, title: "50¢ even", color: "#6b7280", width: 1, style: 2 }];
    kc = drawChartIn(chartBox, kc, bars, why, candlesOn, priceSay, range === "live" ? LIVE_SPAN : 0, keptInds(), refLines);
    clear(liveWhyEl, range === "live" && kc ? liveWhy : "");
    clear(formEl, kc ? formingWords(range, raw, bars) : "");
    drawSizes(sizes, range, !!raw?.length, drawChart);
    drawStudies(studyHost, bars, drawChart);
  };
  const drawTf = () => {
    if (!mk) return clear(tfHost);
    const ok = rangesFor(mk.open_ts, nowS());
    if (!ok.includes(range)) range = ok.includes("1d") ? "1d" : ok[ok.length - 1];
    clear(
      tfHost,
      rangeBar(ok, range, candlesOn, (r) => {
        range = r;
        loadHistory();
      }, (c) => {
        candlesOn = c;
        drawChart();
      }, sizes),
    );
  };
  const loadHistory = async () => {
    if (!mk) return;
    const p = picked;
    const a = ++asked;
    drawPx();
    const want = rangeForBackend(range);
    if (range === "live") {
      drawChart();
      if (liveSeedC) return;
    } else {
      histWhy = "";
      hist = null;
      drawChart();
    }
    const r = await get(`/api/kalshi/history?ticker=${encodeURIComponent(mk.ticker)}&range=${want}${typeof mk.open_ts === "number" ? `&from=${mk.open_ts}` : ""}`);
    if (p !== picked || a !== asked || (!errorOf(r) && (r.data.ticker !== ticker || r.data.site !== site))) return;
    const err = errorOf(r);
    if (range === "live") {
      if (!err) liveSeedC = liveSeed(r.data.candles ?? [], nowS());
      liveWhy = err ? notRead("History", err) : "";
      drawChart();
      return drawPx();
    }
    histWhy = err ? notRead("History", err) : "Kalshi has no price for this market in this range.";
    hist = err ? null : { range, candles: sliceForRange(r.data.candles ?? [], range, nowS()), basis: r.data.basis ?? null, src: String(r.data.src ?? "") };
    drawChart();
    drawPx();
  };
  const seedHistory = (hd: any) => {
    if (range === "1w" || range === "1m") return loadHistory();
    ++asked;
    const err = hd?.error ? String(hd.error) : null;
    const all: Candle[] = err ? [] : Array.isArray(hd?.candles) ? hd.candles : [];
    if (range === "live") {
      if (!err) liveSeedC = liveSeed(all, nowS());
      liveWhy = err ? notRead("History", err) : "";
      drawChart();
      return drawPx();
    }
    const from = range === "15m" ? nowS() - 900 : range === "1h" ? nowS() - 3600 : range === "4h" ? nowS() - 4 * 3600 : -Infinity;
    histWhy = err ? notRead("History", err) : "Kalshi has no price for this market in this range.";
    hist = err ? null : { range, candles: all.filter((c) => c.t >= from), basis: hd.basis ?? null, src: String(hd.src ?? "") };
    drawChart();
    drawPx();
  };
  const loadBook = async () => {
    if (!ticker) return;
    const p = picked;
    const r = await get(`/api/kalshi/book?ticker=${encodeURIComponent(ticker)}`);
    if (p !== picked || (!errorOf(r) && (r.data.ticker !== ticker || r.data.site !== site))) return;
    const err = errorOf(r);
    drawBook(err ? { error: err } : r.data);
  };
  let bookLive = false;
  const drawBook = (bd: any, live = false) => {
    if (bd?.error) return clear(bookHost, note(`Book not read: ${String(bd.error)}`, "warn"));
    const b = bd?.book;
    if (!b) return clear(bookHost, h("p", { class: "dim" }, "Kalshi gave no book for this market."));
    const src = String(bd.src ?? "");
    const body = bookRows(b.yes, b.no, cents, src, {
      onPick: (s, price) => {
        const nextSide = s === "left" ? "yes" : "no";
        t.side = nextSide;
        sideSeg.set(nextSide);
        limit.value = String(Math.round(price));
        drawCost();
        limit.classList.add("k-flash");
        setTimeout(() => limit.classList.remove("k-flash"), 450);
      },
    });
    clear(
      bookHost,
      body.length ? bookMetaBar(b.yes, b.no, "pred") : null,
      body.length
        ? ktable(h("tr", {}, h("th", { colspan: "2" }, num("YES bids", src)), h("th", { colspan: "2" }, num("NO bids", src))), body, "k-book")
        : h("p", { class: "dim" }, "The book is empty."),
      h("p", { class: live ? "small" : "stale small", "data-k": "book-at" }, `book ${live ? "live" : "as of"} ${clock(bd.read_at, true)}`),
    );
  };
  const liveBook = (lb: any) => {
    if (!ticker || !mk) return;
    const own = lb && lb.ticker === ticker ? lb : null;
    if (own?.live) {
      bookLive = true;
      clear(bookLiveEl);
      return drawBook({ book: { yes: own.yes, no: own.no }, src: own.src, read_at: own.at }, true);
    }
    if (own) clear(bookLiveEl, h("span", { class: "warn" }, num(String(own.said || "book not live"), String(own.src ?? ""))));
    else if (bookLive) clear(bookLiveEl, h("span", { class: "warn" }, "book not live: the live feed no longer follows this market"));
    if (bookLive) {
      bookLive = false;
      loadBook();
    }
  };
  const drawTape = () => {
    const rows = tradesOf(tape);
    clear(
      tapeHost,
      rows.length
        ? ktable(heads(["Trade", "YES price", "Count", "Taker"]), tapeRows(rows, cents, tapeSrc), "k-tape")
        : h("p", { class: "dim" }, "No trades listed."),
    );
  };
  const loadTape = async () => {
    const p = picked;
    const tk = ticker;
    const r = await get(`/api/kalshi/trades?ticker=${encodeURIComponent(tk)}`);
    if (p !== picked) return;
    const err = errorOf(r);
    if (err) return clear(tapeHost, note(`Trades not read: ${err}`, "warn"));
    if (r.data.ticker !== tk || r.data.site !== site || tape.length) return;
    tape = Array.isArray(r.data.rows) ? r.data.rows : [];
    tapeSrc = String(r.data.src ?? "");
    drawTape();
  };
  const liveTape = (tr: any) => {
    if (!ticker || !mk || !tr || tr.ticker !== ticker || !Array.isArray(tr.rows)) return;
    tape = tr.rows;
    tapeSrc = String(tr.src ?? "");
    drawTape();
  };
  const drawPos = () => {
    const p = held.find((x) => x.ticker === ticker);
    if (!p) return clear(posLine);
    const q = lastQ ?? mk ?? {};
    const bid = p.side === "YES" ? q.yes_bid : typeof q.yes_ask === "number" ? 100 - q.yes_ask : null;
    const pl = typeof bid === "number" ? Math.round(p.count * bid - p.exposure_cents) : typeof p.pl_cents === "number" ? p.pl_cents : null;
    clear(
      posLine,
      h(
        "p",
        { class: "k-pos" },
        "You hold ",
        num(`${p.count} ${p.side}`, posSrc),
        " · paid ",
        num(cents(p.avg_cents), posSrc),
        " avg · ",
        pl === null ? h("span", { class: "warn" }, "now not read") : h("span", { class: pl >= 0 ? "up" : "down" }, `${pl >= 0 ? "▲" : "▼"} ${centsMoney(Math.abs(pl))} now`),
      ),
    );
  };
  let posSrc = "";
  const closesEl = h("span", { "data-k": "closes" });
  const drawCloses = () => {
    if (!mk) return;
    const w = factsOk ? closesWords(mk.close_time, nowS() * 1000) : "close not read yet";
    const t = w ? `${w[0].toUpperCase()}${w.slice(1)} · ` : "";
    if (closesEl.textContent !== t) closesEl.textContent = t;
  };
  const drawNames = (event: string | null) => {
    if (!mk) return;
    drawCloses();
    if (!factsOk) {
      clear(inst, h("div", { class: "k-name" }, event || String(mk.ticker), nextHost), h("div", { class: "dim" }, closesEl, String(mk.ticker)));
      return;
    }
    const own = String(mk.name || "");
    const name = event ? String(mk.outcome || own) : own;
    clear(
      inst,
      h("div", { class: "k-name" }, name || h("span", { class: "dim" }, `${mk.ticker} · name ${NOT_READ}`), nextHost),
      event && event !== name ? h("div", { class: "k-sub" }, event) : null,
      strikeOk && typeof mk.yes_pays === "string" && mk.yes_pays ? h("div", { class: "k-pays" }, num(mk.yes_pays, mk.src)) : null,
      h("div", { class: "dim" }, closesEl, String(mk.ticker)),
    );
  };
  const pickRead = (tk: string, ahead = false) => get(`/api/kalshi/pick?ticker=${encodeURIComponent(tk)}${ahead ? "&ahead=1" : ""}`);
  let pre: { tk: string; at: number; r: ReturnType<typeof pickRead> } | null = null;
  const prefetch = (tk: string) => {
    pre = { tk, at: Date.now(), r: pickRead(tk, true) };
  };
  const resetTape = () => {
    tape = [];
    tapeSrc = "";
    day = null;
    bookLive = false;
    seriesTk = "";
    clear(tapeHost);
    clear(bookLiveEl);
    clear(termsHost);
  };
  const pick = async (tk: string, rolled = false) => {
    finder.picking();
    finder.setActive(tk);
    if (tk !== ticker || rolled) {
      limit.value = "";
      odds.value = "";
      stop.value = "";
      floor.value = "";
      newStop();
      drawCost();
    }
    const p = ++picked;
    ticker = tk;
    coinOff();
    mk = null;
    lastQ = null;
    hist = null;
    histWhy = "";
    liveBuf = [];
    liveSeedC = null;
    liveWhy = "";
    kc?.dispose();
    kc = null;
    tPred = tk;
    drawTitle();
    clear(kind);
    clear(inst, h("div", { class: "k-name" }, tk));
    clear(rulesBox);
    rulesBox.hidden = rulesBtn.hidden = true;
    clear(predNews);
    clear(predBrief);
    predBrief.hidden = true;
    for (const el of [px, chg, liveWhyEl, chartBox, formEl, tfHost, studyHost, quote, bookHost, posLine, pv, noCash, bigBuy, drawMsg]) clear(el);
    resetTape();
    const early = rolled && pre && pre.tk === tk && Date.now() - pre.at < PRE_FOR_MS ? pre.r : null;
    pre = null;
    if (early) void get(`/api/kalshi/follow?ticker=${encodeURIComponent(tk)}`);
    const r = await (early ?? pickRead(tk));
    if (p !== picked) return;
    const err = errorOf(r);
    if (err) return clear(quote, note(err, "bad"));
    if (r.data.ticker !== tk || r.data.market?.ticker !== tk) return;
    if (r.data.site !== site || r.data.market.site !== site) return clear(quote, note("Read for another site than this page shows: Refresh.", "warn"));
    const m = r.data.market;
    mk = m;
    factsOk = strikeOk = !rolled;
    freshWhy = "";
    finder.picked(mk);
    const ev = r.data.event;
    const ours = ev && m.event_ticker && ev.event_ticker === m.event_ticker;
    evTitle = ours && ev.title ? String(ev.title) : null;
    seriesTk = ours && typeof ev.series_ticker === "string" ? ev.series_ticker : "";
    day = r.data.day && typeof r.data.day === "object" ? r.data.day : null;
    drawFacts();
    drawPredBrief();
    void loadMiniNews(predNews, predDisplay(m, evTitle).news, () => p === picked);
    rulesBtn.setAttribute("aria-expanded", "false");
    clear(noCash, m.no_cash ? note(NO_CASH, "warn") : null);
    const best = t.action === "buy" ? (t.side === "yes" ? m.yes_ask : m.no_ask) : t.side === "yes" ? m.yes_bid : m.no_bid;
    if (!rolled && typeof best === "number" && !limit.value) limit.value = String(Math.round(best));
    showQuote({ yes_bid: m.yes_bid, yes_ask: m.yes_ask, at: m.read_at, live: false }, m.src);
    drawBig();
    drawPos();
    drawCost();
    drawTf();
    coinId = coinOf(m);
    view = coinId ? "coin" : "market";
    drawSwitch();
    drawTargetBar();
    tfHost.hidden = studyHost.hidden = view === "coin";
    if (view === "coin") void loadCoin();
    seedHistory(r.data.history);
    drawBook(r.data.book);
    loadTape();
    poll();
    if (rolled) readFresh(p, tk, 0);
  };
  let evTitle: string | null = null;
  const drawFacts = () => {
    if (!mk) return;
    const m = mk;
    tPred = String((factsOk && m.name) || m.ticker);
    drawTitle();
    const closes = factsOk ? nyClose(m.close_time) : "";
    clear(kind, closes ? `PREDICTION · closes ${closes}` : "PREDICTION");
    drawNames(evTitle);
    const rules: string[] = Array.isArray(m.rules) ? m.rules.map(String) : [];
    const canEnd = typeof m.early_close === "string" && m.early_close ? h("p", {}, h("span", { class: "dim" }, "Can close early: "), m.early_close) : null;
    const pays = factsOk ? nyClose(m.expected_expiration_time, nowS() * 1000) : "";
    clear(rulesBox, ...rules.map((x) => h("p", {}, x)), canEnd, pays ? h("p", { class: "dim" }, num(`Pays out about ${pays} NY`, m.src)) : null, termsHost);
    rulesBtn.hidden = !rules.length && !canEnd && !pays && !seriesTk;
  };
  // What a rolled market's read-ahead said is replaced by an ordinary read once it is open; the ticket is left alone.
  const FACT_KEYS = ["name", "outcome", "no_outcome", "close_time", "expected_expiration_time", "status", "rules", "early_close", "previous_price", "volume", "open_interest", "src"];
  const STRIKE_KEYS = ["yes_pays", "floor_strike", "cap_strike", "strike_type"];
  const readFresh = (p: number, tk: string, tries: number) => {
    if (freshTimer) clearTimeout(freshTimer);
    const opens = typeof mk?.open_ts === "number" ? mk.open_ts * 1000 - (Date.now() + skew) : 0;
    const wait = tries ? FRESH_EVERY_MS : Math.min(Math.max(0, opens) + FRESH_AFTER_MS, 2 ** 31 - 1);
    freshTimer = setTimeout(async () => {
      freshTimer = null;
      if (p !== picked || !root.isConnected) return;
      const r = await get(`/api/kalshi/market?ticker=${encodeURIComponent(tk)}`);
      if (p !== picked || !mk || mk.ticker !== tk) return;
      const err = errorOf(r);
      const ours = !err && r.data.ticker === tk && r.data.site === site;
      const last = tries + 1 >= FRESH_TRIES;
      const was = coinId;
      if (ours) {
        for (const k of FACT_KEYS) mk[k] = r.data[k];
        factsOk = true;
        coinId = coinOf(mk);
        if (!coinId || typeof r.data.floor_strike === "number" || typeof r.data.cap_strike === "number" || last) {
          for (const k of STRIKE_KEYS) mk[k] = r.data[k];
          strikeOk = true;
        }
        if (!coinId && view === "coin") view = "market";
        if (was !== coinId) drawSwitch();
        drawFacts();
        drawPredBrief();
        drawTargetBar();
        finder.picked(mk);
      }
      if (!strikeOk) freshWhy = err ? `strike not read${last ? "" : " yet"}: ${err}` : ours ? `strike not in Kalshi's read${last ? "" : " yet"}` : `strike not read${last ? "" : " yet"}`;
      if (view === "coin") drawCoin();
      else if (was && !coinId) showView();
      if (!strikeOk && !last) readFresh(p, tk, tries + 1);
    }, wait);
  };
  const closedHost = h("div", { class: "k-closed" });
  let closedRows: { ticker: string; name: string; closes: string; result: string; tries: number }[] = [];
  const drawClosed = () =>
    clear(
      closedHost,
      ...closedRows.map((c) => {
        const at = nyClose(c.closes);
        return h("div", { class: "k-closed-row", "data-ticker": c.ticker }, h("span", {}, c.name), h("span", { class: "dim" }, at ? ` · closed ${at} · ` : " · closed · "), num(c.result ? `Result: ${c.result.toUpperCase()}` : "result pending", `Kalshi ${site === "live" ? "Live" : "Demo"} site, GET /markets/${c.ticker} (result)`));
      }),
    );
  const readResult = async (c: (typeof closedRows)[number]) => {
    if (!closedRows.includes(c) || !root.isConnected) return;
    const r = await get(`/api/kalshi/market?ticker=${encodeURIComponent(c.ticker)}`);
    if (!closedRows.includes(c)) return;
    if (!errorOf(r) && r.data.ticker === c.ticker && r.data.site === site && r.data.result) {
      c.result = String(r.data.result);
      return drawClosed();
    }
    if (++c.tries < RESULT_TRIES) setTimeout(() => readResult(c), RESULT_EVERY_MS);
  };
  const marketClosed = (old: any) => {
    const tk = String(old?.ticker ?? "");
    if (!tk || !mk || mk.ticker !== tk) return;
    const c = { ticker: tk, name: String(old.name || tk), closes: String(old.close_time ?? ""), result: "", tries: 0 };
    closedRows = [c, ...closedRows.filter((x) => x.ticker !== tk)].slice(0, CLOSED_KEPT);
    drawClosed();
    setTimeout(() => readResult(c), RESULT_EVERY_MS);
  };
  const roll = (old: any, next: string | null) => {
    if (!mk || mk.ticker !== old?.ticker) return;
    if (next) pick(next, true);
    else forgetPick();
  };
  const forgetPick = () => {
    picked++;
    ticker = "";
    coinOff();
    mk = null;
    lastQ = null;
    hist = null;
    histWhy = "";
    liveBuf = [];
    liveSeedC = null;
    liveWhy = "";
    kc?.dispose();
    kc = null;
    results = [];
    limit.value = "";
    odds.value = "";
    ticketBalance = null;
    stop.value = "";
    floor.value = "";
    newStop();
    tPred = "";
    drawTitle();
    finder.setActive("");
    clear(kind);
    clear(inst, "Pick a market");
    clear(rulesBox);
    rulesBox.hidden = rulesBtn.hidden = true;
    clear(predNews);
    clear(predBrief);
    predBrief.hidden = true;
    for (const el of [px, chg, splitBar, liveWhyEl, chartBox, formEl, tfHost, studyHost, quote, bookHost, posLine, pv, noCash, bigBuy, costEl, kellyEl, drawMsg]) clear(el);
    resetTape();
  };
  const dayMove = (): HTMLElement | null => {
    const b = bigPrice(lastQ ?? mk ?? {});
    const prev = mk?.previous_price;
    if (!b || typeof prev !== "number") return null;
    const d = Math.round((b.value - prev) * 100) / 100;
    const src = `worked out on this page: the ${b.basis} now (${lastQ ? "Kalshi's websocket, ticker channel" : String(mk.src ?? "")}) less previous_price_dollars, Kalshi's price a day ago (${String(mk.src ?? "")})`;
    return h("span", { "data-k": "day" }, h("span", { class: "dim" }, "Day "), num(`${d > 0 ? "▲" : d < 0 ? "▼" : "="} ${cents(Math.abs(d))}`, src, d > 0 ? "up" : d < 0 ? "down" : ""));
  };
  const showQuote = (q: any, src?: string) => {
    const s = src ?? "Kalshi's websocket, ticker channel";
    const no = (v: unknown) => (typeof v === "number" ? 100 - v : null);
    const yp = typeof q.last === "number" ? q.last : typeof q.yes_bid === "number" && typeof q.yes_ask === "number" ? (q.yes_bid + q.yes_ask) / 2 : null;
    if (typeof yp === "number") {
      const bkt = probBucket(yp);
      const yPct = Math.round(Math.max(0, Math.min(100, yp)));
      clear(
        splitBar,
        h("div", { class: "k-split-labels small" }, h("span", { class: "up" }, `${yPct}% YES`), h("span", { class: "down" }, `${100 - yPct}% NO`)),
        h("div", { class: "k-split-track", "aria-hidden": "true" }, h("span", { class: `k-split-yes k-dbar-${bkt}` })),
      );
    } else {
      clear(splitBar);
    }
    const sp = typeof q.yes_bid === "number" && typeof q.yes_ask === "number" ? Math.round((q.yes_ask - q.yes_bid) * 10) / 10 : null;
    clear(
      quote,
      h("span", {}, h("span", { class: "dim" }, "YES "), num(`${cents(q.yes_bid)} / ${cents(q.yes_ask)}`, s), " ", h("span", { class: dirCls(q.bid_dir) }, arrow(q.bid_dir)), h("span", { class: dirCls(q.ask_dir) }, arrow(q.ask_dir))),
      h("span", {}, h("span", { class: "dim" }, "NO "), num(`${cents(no(q.yes_ask))} / ${cents(no(q.yes_bid))}`, s)),
      sp !== null && sp >= 0 ? h("span", {}, h("span", { class: "dim" }, "Spread "), num(`${sp}¢`, s)) : null,
      h("span", {}, h("span", { class: "dim" }, "VOL "), typeof q.volume === "number" ? num(many(q.volume), s) : num(many(mk?.volume), mk?.src)),
      h("span", {}, h("span", { class: "dim" }, "Sizes "), num(`${many(q.yes_bid_size ?? mk?.yes_bid_size)} × ${many(q.yes_ask_size ?? mk?.yes_ask_size)}`, typeof q.yes_bid_size === "number" ? s : mk?.src)),
      h("span", {}, h("span", { class: "dim" }, "Open interest "), typeof q.open_interest === "number" ? num(many(q.open_interest), s) : num(many(mk?.open_interest), mk?.src)),
      dayMove(),
      typeof day?.high === "number" ? h("span", {}, h("span", { class: "dim" }, "High "), num(cents(day.high), day.src), h("span", { class: "dim" }, " Low "), num(cents(day.low), day.src)) : null,
      typeof day?.volume === "number" ? h("span", {}, h("span", { class: "dim" }, "Day volume "), num(many(day.volume), day.src)) : null,
      typeof day?.high === "number" || typeof day?.volume === "number" ? h("span", { class: "dim", "data-k": "day-at" }, `day as of ${clock(mk?.read_at, true)}`) : null,
      h("span", { class: q.fresh ? "" : q.live ? "warn" : "stale" }, q.fresh ? `live ${clock(q.at, true)}` : q.live ? `no fresh quote · ${clock(q.at, true)}` : `as of ${clock(q.at, true)}`),
    );
  };
  const liveQuote = (feed: any, readAt: number) => {
    const at = Date.parse(String(feed.at ?? ""));
    const shownAt = Date.parse(String(lastQ?.at ?? ""));
    if (Number.isFinite(at) && Number.isFinite(shownAt) && at < shownAt) return;
    const q = { ...feed, last: typeof feed.last === "number" ? feed.last : mk?.last };
    lastQ = q;
    showQuote(q);
    const b = bigPrice(q);
    if (b && q.fresh === true && Number.isFinite(readAt) && view === "market") {
      const before = liveBuf.length;
      livePush(liveBuf, readAt, b.value);
      try {
        if (!feedBars(range, bars, kc, liveBuf, candlesOn) && range === "live" && liveBuf.length !== before) drawChart();
        else if (kc) clear(formEl, formingWords(range, shown(), bars));
      } catch {
        drawFailed();
      }
    }
    drawPx();
    drawBig();
    drawPos();
  };

  const q = h("input", { "aria-label": "Find a market by words or ticker", placeholder: "gold, btc 15, fed december, KXBTCD…" }) as HTMLInputElement;
  const nextBtn = h("button", { type: "button", class: "mini" }, "Next ▸");
  const nextHost = h("span", { class: "kf-next" });
  const finder = kfind({
    box: q,
    site: () => site,
    pick: (tk) => pick(tk),
    shown: (ms) => {
      results = ms.slice(0, SHOWN_MAX);
      poll();
    },
    showNext: (on) => clear(nextHost, on ? nextBtn : null),
    noCash: NO_CASH,
    prefetch,
    closed: marketClosed,
    roll,
    now: () => Date.now() + skew,
  });
  nextBtn.addEventListener("click", () => finder.next());
  const marketPanel = h("section", { class: "panel" }, h("h2", {}, "Market", hint(FIND_EXPLAIN, "the market finder")), q, closedHost, finder.el);

  const names = new Map<string, string>();
  const named = (tk: string, name: unknown, src?: string | null) => {
    if (typeof name === "string" && name && name !== tk) names.set(`${site}|${tk}`, name);
    const el = nameCell(tk, names.get(`${site}|${tk}`) ?? name, src);
    el.dataset.nameFor = tk;
    return el;
  };
  let namesAsked = "";
  const askNames = async () => {
    const want = [...new Set([...root.querySelectorAll<HTMLElement>("[data-name-for]")].map((e) => e.dataset.nameFor ?? "").filter((t) => t && !names.has(`${site}|${t}`)))].slice(0, 100);
    const key = `${site}|${want.join(",")}`;
    if (!want.length || key === namesAsked) return;
    namesAsked = key;
    const r = await get(`/api/kalshi/names?tickers=${encodeURIComponent(want.join(","))}`);
    if (errorOf(r) || r.data.site !== site) return;
    for (const [tk, v] of Object.entries(r.data.names ?? {})) {
      const n = (v as any)?.name;
      if (typeof n === "string" && n) names.set(`${site}|${tk}`, n);
    }
    for (const el of root.querySelectorAll<HTMLElement>("[data-name-for]")) {
      const tk = el.dataset.nameFor ?? "";
      const n = names.get(`${site}|${tk}`);
      if (!n || !el.textContent?.includes(`name ${NOT_READ}`)) continue;
      const fresh = nameCell(tk, n, String(r.data.src ?? ""));
      fresh.dataset.nameFor = tk;
      el.replaceWith(fresh);
    }
  };
  const posHost = h("div", {});
  const ordHost = h("div", {});
  const limHost = h("div", {});
  const offMsg = h("div", { "aria-live": "polite" });
  const sellSlip = input("Slippage ¢ for Sell everything", "", "slippage ¢");
  const sellAll = h("button", { type: "button", class: "bad" }, "Sell everything") as HTMLButtonElement;
  const cancelAll = h("button", { type: "button", class: "bad" }, "Cancel all") as HTMLButtonElement;
  const confirmThen = async (what: string, path: string, extra: any, msgEl: HTMLElement) => {
    const r = await post(path, { site, ...extra, confirm: false });
    const err = errorOf(r) ?? (r.data.ok ? null : String(r.data.refused ?? "refused"));
    if (err) return clear(msgEl, note(err, "bad"));
    const plan: string[] = r.data.plan ?? [];
    if (!plan.length) return clear(msgEl, note("Nothing to do.", "info"));
    const hold = r.data.hold;
    const listed = { site: String(r.data.site ?? site), account: String(r.data.account ?? "") };
    const yes = h("button", { type: "button", class: "bad" }, "Confirm") as HTMLButtonElement;
    yes.addEventListener("click", () => {
      yes.disabled = true;
      const body = { ...extra, ...listed, ...(Array.isArray(hold) ? { hold } : {}), confirm: true };
      void followTap({ site: listed.site, words: what, path, body, read: readAll, page: { root, show: (...lines) => clear(msgEl, ...lines) } });
    });
    clear(msgEl, h("div", { class: "pv" }, ...plan.flatMap((l) => [l, h("br", {})])), yes);
  };
  cancelAll.addEventListener("click", () => confirmThen("Cancel all", "/api/kalshi/cancel-all", {}, offMsg));
  sellAll.addEventListener("click", () => {
    const s = whole(sellSlip.value);
    if (s === null || Number.isNaN(s)) return clear(offMsg, note("Type the slippage first: how far under the best bid each sale may go.", "bad"));
    confirmThen("Sell everything", "/api/kalshi/sell-everything", { slippage_cents: s }, offMsg);
  });

  const drawCash = (rows: any[] | null, src: string) => {
    if (!rows) return clear(cashHost, h("p", { class: "dim" }, "Kalshi gave no cash per exchange."));
    const pickOf = (label: string, first: number) =>
      h("select", { "aria-label": label }, ...rows.map((x) => h("option", { value: String(x.index), ...(x.index === first ? { selected: "" } : {}) }, String(x.index)))) as HTMLSelectElement;
    const richest = [...rows].sort((a, b) => b.cents - a.cents)[0]?.index ?? 0;
    const from = pickOf("From exchange", richest);
    const to = pickOf("To exchange", rows.find((x) => x.index !== richest)?.index ?? richest);
    const amount = input("Amount $", "", "$");
    const go = h("button", { type: "button" }, "Move cash") as HTMLButtonElement;
    const msg = cashMsg;
    go.addEventListener("click", async () => {
      const body = { site, from: Number(from.value), to: Number(to.value), amount: Number(amount.value) };
      if (!(body.amount > 0)) return clear(msg, note("Amount: dollars to move.", "bad"));
      const r = await post("/api/kalshi/move", body);
      const err = errorOf(r) ?? (r.data.ok ? null : String(r.data.refused ?? "refused"));
      if (err) return clear(msg, note(err, "bad"));
      const yes = h("button", { type: "button", class: "bad" }, "Confirm") as HTMLButtonElement;
      yes.addEventListener("click", () => {
        yes.disabled = true;
        const words = `Move ${centsMoney(Math.round(body.amount * 100))} from exchange ${body.from} to ${body.to}`;
        void followTap({ site: body.site, words, path: "/api/kalshi/move", body: { ...body, confirm: true }, read: readOne, page: { root, show: (...lines) => clear(msg, ...lines) } });
      });
      clear(msg, h("div", { class: "pv" }, String(r.data.confirm)), yes);
    });
    clear(
      cashHost,
      h("p", {}, ...rows.flatMap((x, i) => [i ? " · " : "", `Exchange ${x.index} `, num(String(x.cash), src)])),
      h("div", { class: "k-fields" }, h("label", {}, "From", from), h("label", {}, "To", to), h("label", {}, "Amount $", amount), h("label", {}, " ", go)),
      msg,
    );
  };

  const showSite = (now: string) => {
    if (site !== now) clear(offMsg);
    site = now;
    root.classList.toggle("k-live", site === "live");
    clear(sendBtn, site === "live" ? "Send (LIVE)" : "Send (demo)");
    sendBtn.className = site === "live" ? "send-live" : "send-demo";
    money.setAttribute("href", site === "live" ? "https://kalshi.com/" : "https://demo.kalshi.co/");
    draw();
  };

  const load = async () => {
    clear(drawMsg);
    refresh.disabled = true;
    const r = await get("/api/kalshi");
    refresh.disabled = false;
    const err = errorOf(r);
    if (err) {
      clear(problem, note(`Not read: ${err}`, "bad"));
      if (!site) {
        const s = await get("/api/kalshi/site");
        if (!errorOf(s) && (s.data.site === "live" || s.data.site === "demo")) showSite(s.data.site);
        poll();
      }
      return;
    }
    clear(problem);
    const d = r.data;
    ticketBalance = typeof d.balance_cents === "number" ? d.balance_cents / 100 : null;
    drawKelly();
    showSite(d.site === "live" ? "live" : "demo");
    if (!d.set) {
      clear(strip);
      return clear(problem, note(String(d.error ?? "No Kalshi key for the site in use: set it on Setup."), "info"));
    }
    const liveTag = site === "live" ? h("span", { class: "live-mark" }, "LIVE") : null;
    const byIndex: any[] | null = Array.isArray(d.cash_by_index) ? d.cash_by_index : null;
    const cashBtn = h("button", { type: "button", class: "mini", "aria-expanded": String(!cashHost.hidden) }, "Exchanges");
    cashBtn.addEventListener("click", () => {
      cashHost.hidden = !cashHost.hidden;
      cashBtn.setAttribute("aria-expanded", String(!cashHost.hidden));
    });
    drawCash(byIndex, d.cash_by_index_src);
    clear(
      strip,
      h("span", {}, "CASH ", liveTag, " ", num(d.balance, d.balance_src), " ", cashBtn),
      h("span", {}, " AT RISK ", num(d.at_risk, d.at_risk_src)),
      h("span", {}, " TODAY ", d.today ? num(d.today, d.today_src, (d.today_cents ?? 0) < 0 ? "down" : "up") : h("span", { class: "warn" }, "not read")),
      h("span", { class: "dim" }, ` read ${clock(d.read_at, true)}${d.cached ? " (the last read)" : ""}`),
    );
    const pos: any[] = d.positions ?? [];
    held = pos;
    posSrc = String(d.positions_src ?? "");
    drawPos();
    if (mk) loadBook();
    clear(
      posHost,
      pos.length
        ? ktable(
            heads(["Market", "Side", "Count", "Avg", "Now", "P/L", ""]),
            pos.map((p) => {
                const close = h("button", { type: "button", class: "mini" }, "Close") as HTMLButtonElement;
                const msg = h("span", {});
                const until = p.close_at ? Date.parse(p.close_at) : NaN;
                const waiting = () => {
                  const left = Math.ceil((until - Date.now()) / 1000);
                  close.disabled = left > 0;
                  close.textContent = left > 0 ? `Close in ${left}s` : "Close";
                  return left > 0;
                };
                if (!Number.isNaN(until) && waiting()) {
                  clear(msg, note(String(p.close_why ?? ""), "warn"));
                  const t = setInterval(() => {
                    if (close.isConnected && waiting()) return;
                    clearInterval(t);
                    if (close.isConnected) clear(msg);
                  }, 1000);
                }
                close.addEventListener("click", async () => {
                  const s = whole(slip.value) ?? 0;
                  const r1 = await post("/api/kalshi/close", { site, ticker: p.ticker, slippage_cents: Number.isNaN(s) ? 0 : s });
                  const e1 = errorOf(r1) ?? (r1.data.ok ? null : String(r1.data.refused ?? ""));
                  if (e1) return clear(msg, note(e1, "bad"));
                  const yes = h("button", { type: "button", class: "bad" }, `Confirm: ${r1.data.confirm}`) as HTMLButtonElement;
                  yes.addEventListener("click", () => {
                    yes.disabled = true;
                    void followTap({
                      site,
                      words: `Close: ${r1.data.confirm}`,
                      path: "/api/kalshi/close",
                      body: { site, ticker: p.ticker, worst_cents: r1.data.worst_cents, confirm: true },
                      read: readAll,
                      row: `close:${p.ticker}`,
                      page: { root, show: (...lines) => (clear(msg), clear(offMsg, ...lines)) },
                    });
                  });
                  clear(msg, yes);
                });
                const pl = typeof p.pl_cents === "number" ? p.pl_cents : null;
                return h(
                  "tr",
                  { "data-ticker": p.ticker, "data-side": p.side, "data-count": p.count, "data-cost": p.exposure_cents },
                  h("td", { class: "w" }, named(String(p.ticker), p.name, d.positions_src)),
                  h("td", {}, p.side),
                  h("td", { class: "num" }, String(p.count)),
                  h("td", { class: "num" }, cents(p.avg_cents)),
                  h("td", { class: "num", "data-k": "now" }, cents(p.now_cents)),
                  h("td", { class: `num ${pl === null ? "" : pl >= 0 ? "up" : "down"}`, "data-k": "pl" }, pl === null ? "—" : `${pl >= 0 ? "▲" : "▼"} ${centsMoney(Math.abs(pl))}`),
                  h("td", {}, close, msg, wayMarks(site, `close:${p.ticker}`)),
                );
              }),
          )
        : h("p", { class: "dim" }, "None."),
    );
    const stops = (d.stops ?? []).filter((s: any) => ["armed", "firing", "failed"].includes(s.status) || (s.status === "fired" && s.recent));
    if (stops.length || d.stops_trouble) {
      const tr = d.stops_trouble;
      posHost.appendChild(
        h(
          "div",
          {},
          h("h3", {}, "Stops ", hint(STOP_SAID, "watched stops")),
          tr ? note(`Not checked since ${clock(tr.since, true)}: ${tr.why}`, "bad") : null,
          ...stops.map((s: any) => {
            const x = h("button", { type: "button", class: "mini" }, "Cancel");
            const at = `${s.ticker} ${String(s.side).toUpperCase()} ${s.count} at ${cents(s.stop_cents)}`;
            x.addEventListener("click", () => {
              void followTap({
                site,
                words: `Cancel the stop on ${at}`,
                path: `/api/kalshi/stops/${s.id}/cancel`,
                body: { site },
                read: (d) => (typeof d.ok !== "boolean" ? null : { known: true, lines: [d.ok ? note(`Stop taken away: ${at}`, "good") : note(`That stop was no longer armed, so there was nothing to cancel: ${at}`, "warn")] }),
                row: `stop:${s.id}`,
                check: CHECK_STOPS,
                page: { root, show: (...lines) => clear(offMsg, ...lines) },
              });
            });
            return h("p", { class: s.status === "failed" || s.needs_you || s.trying ? "bad" : "" }, named(String(s.ticker), s.name), " ", num(`${String(s.side).toUpperCase()} ${s.count} at ${cents(s.stop_cents)}, ${s.how}: ${s.trying && !s.needs_you ? s.detail : `${s.needs_you ? "needs you" : s.status}${s.detail ? ` (${s.detail})` : ""}`}${s.sold ? `; ${s.sold}` : ""}${s.cancelled ? `; ${s.cancelled}` : ""}`, d.stops_src), " ", s.status === "armed" ? x : null, wayMarks(site, `stop:${s.id}`));
          }),
        ),
      );
    }
    const ord: any[] = d.orders ?? [];
    const unclear = (d.mine ?? []).filter((m: any) => m.status === "unknown" || m.status === "sending");
    clear(
      ordHost,
      ord.length
        ? ktable(
            heads(["Market", "Order", "Left", ""]),
            ord.map((o) => {
                const c = h("button", { type: "button", class: "mini" }, "Cancel") as HTMLButtonElement;
                const row = `cancel:${o.order_id}`;
                c.addEventListener("click", async () => {
                  c.disabled = true;
                  const a = await followTap({
                    site,
                    words: `Cancel ${o.ticker} ${o.words}`,
                    path: "/api/kalshi/cancel",
                    body: { site, order_id: o.order_id },
                    read: readOne,
                    row,
                    page: { root, show: (...lines) => clear(offMsg, ...lines) },
                  });
                  if (a.untouched) c.disabled = false;
                });
                return h("tr", {}, h("td", { class: "w" }, named(String(o.ticker), o.name, d.orders_src)), h("td", {}, o.words), h("td", { class: "num" }, String(o.left)), h("td", {}, c, wayMarks(site, row)));
              }),
          )
        : h("p", { class: "dim" }, "None."),
      wayMarks(site),
      unclear.length ? note(`Sent, answer not clear yet, being read back (never sent again): ${unclear.map((m: any) => `${m.ticker} ${m.client_order_id}`).join(" · ")}`, "warn") : null,
      ...(Array.isArray(d.notes) ? d.notes : []).map((n: string) => note(n, "warn")),
      ...(Array.isArray(d.ended) ? d.ended : []).map((n: string) => h("p", { class: "note warn" }, num(n, d.ended_src))),
    );
    const l = d.limits ?? {};
    const per = input("Per order $", String((l.per_order_cents ?? 1000) / 100));
    const tot = input("Total at risk $", String((l.total_cents ?? 5000) / 100));
    const day = input("Daily loss $", String((l.daily_loss_cents ?? 2000) / 100));
    const save = h("button", { type: "button" }, "Save") as HTMLButtonElement;
    const lmsg = h("div", { "aria-live": "polite" });
    save.addEventListener("click", async () => {
      const r1 = await post("/api/kalshi/limits", { site, per_order: Number(per.value), total: Number(tot.value), daily_loss: Number(day.value) });
      clear(lmsg, note(errorOf(r1) ?? "Saved.", errorOf(r1) ? "bad" : "good"));
    });
    const armedOff = (list: unknown): HTMLElement | null => {
      if (!Array.isArray(list) || !list.length) return null;
      const x = h("button", { type: "button" }, "Disarm all") as HTMLButtonElement;
      x.addEventListener("click", async () => {
        const r1 = await post("/api/kalshi/stops/disarm", {});
        const e1 = errorOf(r1);
        if (e1) return clear(offMsg, note(e1, "bad"));
        if (!r1.data.confirm) return clear(offMsg, note("No Live stop is armed now.", "good"));
        const yes = h("button", { type: "button", class: "bad" }, "Disarm") as HTMLButtonElement;
        yes.addEventListener("click", () => {
          yes.disabled = true;
          void followTap({
            site: "live",
            words: "Disarm all",
            path: "/api/kalshi/stops/disarm",
            body: { confirm: true, ids: r1.data.ids },
            read: (d) => {
              if (!Array.isArray(d.taken) || !Array.isArray(d.left)) return null;
              return { known: true, lines: [note(d.taken.length ? `Taken away: ${d.taken.join(" · ")}` : "None taken away.", "good"), d.left.length ? note(`Left armed: ${d.left.join(" · ")}`, "bad") : null] };
            },
            check: CHECK_STOPS,
            page: { root, show: (...lines) => clear(offMsg, ...lines) },
          });
        });
        clear(offMsg, h("p", {}, `${r1.data.confirm} ${(r1.data.stops ?? []).join(" · ")} `, yes));
      });
      return h("p", { class: "note bad" }, `Live trading is off, and these Live stops are still armed: they sell if hit. ${list.join(" · ")} `, x);
    };
    let liveLine: HTMLElement;
    if (site === "demo") {
      liveLine = h("p", { class: "dim" }, "Demo: trading is always on.");
    } else if (d.live_on) {
      const off = h("button", { type: "button" }, "Turn off");
      off.addEventListener("click", async () => {
        const r1 = await post("/api/kalshi/live", { on: false });
        clear(lmsg, note(errorOf(r1) ?? "Live trading is off.", errorOf(r1) ? "bad" : "good"), armedOff(r1.data?.armed));
        load();
      });
      liveLine = h("p", {}, h("span", { class: "live-mark" }, "LIVE"), " trading: on. ", off);
    } else {
      const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password" }) as HTMLInputElement;
      const on = h("button", { type: "button" }, "Turn on");
      const turnOn = async (p: Proof) => {
        const r1 = await post("/api/kalshi/live", { site, on: true, ...p });
        pw.value = "";
        clear(lmsg, note(errorOf(r1) ?? "Live trading is on.", errorOf(r1) ? "bad" : "good"));
        if (r1.status === 403 || r1.status === 429) return pw.focus();
        load();
      };
      on.addEventListener("click", () => turnOn({ password: pw.value }));
      liveLine = h("p", {}, "Live trading: off. ", pw, " ", on, tapButtons("kalshi_live_on", turnOn, lmsg));
    }
    clear(
      limHost,
      h("div", { class: "k-fields" }, h("label", {}, "Per order $", per), h("label", {}, "Total at risk $", tot), h("label", {}, "Daily loss $", day), h("label", {}, " ", save)),
      liveLine,
      armedOff(d.live_armed_off),
      lmsg,
    );
    inView = [...new Set([...pos.map((p) => p.ticker), ...results.map((m) => m.ticker), ...(ticker ? [ticker] : [])])];
    askNames();
    poll();
  };

  clear(
    predGrid,
    marketPanel,
    h("section", { class: "panel" }, marketView),
    h("div", { class: "k-col" }, ticketPanel),
  );
  const predDock = h(
    "div",
    { class: "k-pred-dock" },
    h(
      "div",
      { class: "k-pred-dock-grid" },
      h("section", { class: "panel" }, h("h2", {}, "Positions"), posHost, h("p", {}, sellSlip, " ", sellAll)),
      h("section", { class: "panel" }, h("h2", {}, "Working orders"), ordHost, h("p", {}, cancelAll)),
    ),
    offMsg,
    panelHint("Limits", "Per-account limits (sales are never blocked). Live trading requires screen password to enable; one tap to turn off. Demo trades always.", limHost),
  );
  clear(predWrap, predGrid, predDock);
  clear(body, predWrap, perps);

  let polling = false;
  let toldSite = "";
  let timer: ReturnType<typeof setTimeout> | null = null;
  const poll = () => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(tick, 0);
  };
  const tick = async () => {
    if (polling || !root.isConnected) return;
    polling = true;
    const want = [...new Set([...inView, ...results.map((m) => m.ticker), ...(ticker ? [ticker] : [])])];
    drawCloses();
    streamFor(want);
    const r = await get(`/api/kalshi/prices?tickers=${encodeURIComponent(want.join(","))}`);
    polling = false;
    if (!errorOf(r)) {
      if (r.data.build && r.data.build !== pageBuild()) clear(oldMsg, note("Reload this page: the program was updated", "warn"));
      const now = r.data.site_in_use;
      const at = Date.parse(String(r.data.read_at ?? ""));
      if (Number.isFinite(at)) skew = at - Date.now();
      if (now === site) toldSite = "";
      if ((now === "demo" || now === "live") && now !== site && now !== toldSite) return siteChanged(now);
      try {
        paint(r.data);
      } catch {
        drawFailed();
      }
    }
    if (root.isConnected) timer = setTimeout(tick, 2000);
    else stopStream();
  };
  let es: KStreamLike | null = null;
  let esFor = "";
  let esDown = 0;
  const stopStream = () => {
    es?.close();
    es = null;
  };
  const streamFor = (want: string[]) => {
    const perp = !perps.hidden && perpTk ? perpTk : "";
    const key = want.join(",") + (perp ? `|${perp}` : "");
    if (key === esFor && (es || Date.now() - esDown < STREAM_RETRY_MS)) return;
    stopStream();
    esFor = key;
    if (!key || !root.isConnected) return;
    const s = openStream(`/api/kalshi/stream?tickers=${encodeURIComponent(want.join(","))}${perp ? `&perps=${encodeURIComponent(perp)}` : ""}`);
    if (!s) return;
    es = s;
    s.addEventListener("perps", (ev) => {
      if (es !== s || !root.isConnected) return;
      let d: any;
      try {
        d = JSON.parse(ev.data);
      } catch {
        return;
      }
      if (d?.site !== perpsSite) return;
      try {
        perpLiveFeed(d);
      } catch {
        drawFailed();
      }
    });
    s.addEventListener("prices", (ev) => {
      if (es !== s) return;
      if (!root.isConnected) return stopStream();
      let d: any;
      try {
        d = JSON.parse(ev.data);
      } catch {
        return;
      }
      if (d?.site !== site) return;
      try {
        paintQuotes(d);
      } catch {
        drawFailed();
      }
    });
    s.onerror = () => {
      if (es !== s) return;
      stopStream();
      esDown = Date.now();
    };
  };
  const siteChanged = async (now: string) => {
    toldSite = now;
    stopStream();
    esFor = "";
    closedRows = [];
    drawClosed();
    forgetPick();
    finder.siteChanged(now);
    clear(pv);
    clear(offMsg);
    await load();
    finder.reload();
    if (!perps.hidden) loadPerps();
    problem.prepend(note(`The site in use is now ${now === "live" ? "Live" : "Demo"}.`, "warn"));
    const r = await get("/api/kalshi/site");
    if (!errorOf(r)) window.dispatchEvent(new CustomEvent("station:kalshi", { detail: r.data }));
    if (timer) clearTimeout(timer);
    if (root.isConnected) timer = setTimeout(tick, 2000);
  };
  const paint = (s: any) => {
    const waiting: string[] = (Array.isArray(s.waiting) ? s.waiting : []).filter((w: string) => ["Cancel all", "Sell everything", "a look at the stops"].includes(w));
    clear(waitMsg, waiting.length && s.busy ? note(`${waiting.join(", ")}: waiting for an earlier job (${s.busy.job}, ${s.busy.secs} s)`, "warn") : null);
    paintQuotes(s);
  };
  const paintQuotes = (s: any) => {
    const qs = s.quotes ?? {};
    for (const row of root.querySelectorAll("tr[data-ticker]")) {
      const tk = (row as HTMLElement).dataset.ticker ?? "";
      const qq = qs[tk];
      if (!qq) continue;
      const at = Date.parse(String(qq.at ?? ""));
      const was = Number((row as HTMLElement).dataset.at);
      if (Number.isFinite(at) && Number.isFinite(was) && at < was) continue;
      if (Number.isFinite(at)) (row as HTMLElement).dataset.at = String(at);
      for (const k of ["yes_bid", "yes_ask", "last"]) {
        const cell = row.querySelector(`[data-k="${k}"]`);
        if (cell) {
          cell.textContent = `${cents(qq[k])} ${arrow(qq[`${k === "yes_bid" ? "bid" : k === "yes_ask" ? "ask" : "last"}_dir`])}`;
          cell.className = `num ${qq.live ? "" : "stale"}`;
        }
      }
      const yesCell = row.querySelector('[data-k="yes"]');
      const yp = yesPrice(qq);
      if (yesCell && yp !== null) {
        yesCell.textContent = `${cents(Math.round(yp * 100) / 100)} ${arrow(typeof qq.last === "number" ? qq.last_dir : null)}`;
        yesCell.className = `num ${qq.live ? "" : "stale"}`;
      }
      const noCell = row.querySelector('[data-k="no"]');
      if (noCell && yp !== null) {
        noCell.textContent = cents(Math.round((100 - yp) * 100) / 100);
        noCell.className = `num k-no-cell ${qq.live ? "" : "stale"}`.trim();
      }
      const dayCell = row.querySelector('[data-k="day"]');
      const prev = (row as HTMLElement).dataset.prev;
      const dd = prev ? dayOf(qq, Number(prev)) : null;
      if (dayCell && dd !== null) {
        dayCell.textContent = moveWords(dd);
        dayCell.className = `num ${dd > 0 ? "up" : dd < 0 ? "down" : ""}`;
      }
      const side = (row as HTMLElement).dataset.side;
      const now = row.querySelector('[data-k="now"]');
      if (now && side) {
        const bid = side === "YES" ? qq.yes_bid : typeof qq.yes_ask === "number" ? 100 - qq.yes_ask : null;
        if (typeof bid === "number") {
          now.textContent = cents(bid);
          now.className = `num ${qq.live ? "" : "stale"}`;
          const n = Number((row as HTMLElement).dataset.count);
          const cost = Number((row as HTMLElement).dataset.cost);
          const pl = Math.round(n * bid - cost);
          const plCell = row.querySelector('[data-k="pl"]');
          if (plCell) {
            plCell.textContent = `${pl >= 0 ? "▲" : "▼"} ${centsMoney(Math.abs(pl))}`;
            plCell.className = `num ${pl >= 0 ? "up" : "down"}`;
          }
        }
      }
    }
    if (ticker && mk && qs[ticker]) liveQuote(qs[ticker], Date.parse(String(s.read_at ?? "")));
    if (s.site === site) liveBook(s.book);
    if (s.trades) liveTape(s.trades);
    const ix = s.index ?? {};
    if (s.site === site && coinId && ix[coinId]) liveCoin(ix[coinId]);
    const ids = Object.keys(ix);
    clear(
      index,
      ...ids.map((id) => {
        const x = ix[id];
        const ch = (v: unknown) => (typeof v === "number" ? `${v >= 0 ? "+" : ""}${v.toFixed(2)}` : "—");
        return h(
          "div",
          {},
          num(`${indexName(id)} ${Number(x.value).toLocaleString("en-US", { maximumFractionDigits: 2 })} `, s.src),
          h("span", { class: dirCls(x.dir) }, arrow(x.dir)),
          ` · 1m ${ch(x.change_1m)} · 1h ${ch(x.change_1h)} · `,
          h("span", { class: x.live ? "" : "stale" }, x.live ? `live ${clock(x.at, true)}` : `as of ${clock(x.at, true)}`),
        );
      }),
    );
  };

  refresh.addEventListener("click", load);
  kalshiOpen(root, load, () => site);
  await load();
}
