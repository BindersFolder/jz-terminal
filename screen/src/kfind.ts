import { get, errorOf } from "./api";
import { h, clear, note, hint } from "./ui";
import { cents, nyTime } from "./fmt";
import { NOT_READ, closesWords, dayOf, moveWords, predDisplay, probBucket, yesPrice } from "./knames";

export const FIND_EXPLAIN =
  "Browse categories or search by words/ticker. ☆ watches a market or a series, kept in this browser per site (Demo/Live kept separate); Watch lists them, and a watched 15-minute, hourly or daily series opens its market open now. YES is the last trade, else the mid; Day is that less Kalshi's price a day ago. A 15-minute or hourly market that closes in view stays listed, greyed, with its outcome once Kalshi gives it, and the view moves to the series' next market with the ticket emptied; nothing is sent without your own Preview and Send. Next ▸ opens the next active market in another closed series.";
export const RECENT_MAX = 8;
export const SHOWN_MAX = 100;
export const STARS_KEY = "kfind.stars";
export const RECENT_KEY = "kfind.recent";
export const WATCH_KEY = "kfind.watch";
// Builder defaults: Kalshi's category words given a chip of their own, when
// Kalshi lists them; at most this many watched recurring series are read for
// the market open now each time Watch is drawn.
export const CHIPS = ["Crypto", "Sports", "Politics", "Economics"];
export const WATCH_READS = 12;
const RECURRING = ["fifteen_min", "hourly", "daily"];
const AUTO = ["fifteen_min", "hourly"];
// Builder defaults: the next market is read this long before the close, and
// looked for again this often, this many times, when it is not listed yet.
export const LEAD_MS = 5_000;
export const ROLL_EVERY_MS = 2_000;
export const ROLL_TRIES = 60;
const OFTEN = ["fifteen_min", "hourly", "daily", "weekly", "monthly", "quarterly", "annual"];

export type Series = { ticker: string; title: string; frequency: string; every: string; tags: string[]; category: string };
type Recent = { ticker: string; name: string; series: string; frequency: string };
type View =
  | { kind: "home" }
  | { kind: "watch" }
  | { kind: "category"; name: string; every: string; tags: string[] }
  | { kind: "series"; ticker: string; title: string; from: View }
  | { kind: "search"; q: string };

export interface FinderOptions {
  box: HTMLInputElement;
  site: () => string;
  pick: (ticker: string) => void;
  shown: (markets: any[]) => void;
  showNext: (on: boolean) => void;
  noCash: string;
  store?: () => Storage | null;
  prefetch?: (ticker: string) => void;
  closed?: (market: any) => void;
  roll?: (market: any, next: string | null) => void;
  now?: () => number;
}

const text = (x: unknown) => (typeof x === "string" ? x : typeof x === "number" ? String(x) : "");
const list = (x: unknown): any[] => (Array.isArray(x) ? x : []);
const words = (q: string) => q.toLowerCase().split(/\s+/).filter(Boolean);

function localStore(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export function readKept(key: string, store: () => Storage | null = localStore): any[] {
  try {
    const v = JSON.parse(store()?.getItem(key) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => x && typeof x.ticker === "string") : [];
  } catch {
    return [];
  }
}

function writeKept(key: string, v: any[], store: () => Storage | null) {
  try {
    store()?.setItem(key, JSON.stringify(v));
  } catch {
  }
}

export function seriesOf(x: any): Series | null {
  const ticker = text(x?.ticker);
  if (!ticker) return null;
  const frequency = text(x.frequency);
  return { ticker, title: text(x.title) || ticker, frequency, every: text(x.every) || frequency.replace(/_/g, " "), tags: list(x.tags).map(text).filter(Boolean), category: text(x.category) };
}

export function soonest(events: any[]): string | null {
  const ms = list(events)
    .flatMap((e) => list(e?.markets))
    .map((m) => ({ ticker: text(m?.ticker), at: Date.parse(text(m?.close_time)) }))
    .filter((m) => m.ticker && Number.isFinite(m.at));
  if (!ms.length) return null;
  const first = Math.min(...ms.map((m) => m.at));
  const then = ms.filter((m) => m.at === first);
  return then.length === 1 ? then[0].ticker : null;
}

export type Next = { one: string } | { many: true } | null;

export function nextAfter(events: any[], afterMs: number): Next {
  const ms = list(events)
    .flatMap((e) => list(e?.markets))
    .map((m) => ({ ticker: text(m?.ticker), at: Date.parse(text(m?.close_time)) }))
    .filter((m) => m.ticker && Number.isFinite(m.at) && m.at > afterMs);
  if (!ms.length) return null;
  const first = Math.min(...ms.map((m) => m.at));
  const then = ms.filter((m) => m.at === first);
  return then.length === 1 ? { one: then[0].ticker } : { many: true };
}

export function switchesFor(series: Series[], tags: string[]): { every: string[]; tags: string[] } {
  const seen = new Map<string, string>();
  for (const s of series) if (s.every && !seen.has(s.every)) seen.set(s.every, s.frequency);
  const rank = (f: string) => (OFTEN.includes(f) ? OFTEN.indexOf(f) : OFTEN.length);
  const every = [...seen.entries()].sort((a, b) => rank(a[1]) - rank(b[1])).map(([e]) => e);
  const said = new Set(every.map((e) => e.toLowerCase()));
  return { every, tags: tags.filter((t) => !said.has(t.toLowerCase())) };
}

export function isStrikeChain(markets: any[]): boolean {
  if (markets.length < 2) return false;
  const strikeLike = markets.filter((m) => {
    if (typeof m?.floor_strike === "number" || typeof m?.cap_strike === "number") return true;
    if (/-(?:T|B)\d+(?:\.\d+)?$/i.test(text(m?.ticker))) return true;
    return /\b(?:or above|or below|above|below)\b|^\$[\d,]+/i.test(text(m?.outcome));
  });
  return strikeLike.length >= 2;
}

const isActiveStrike = (m: any): boolean =>
  (typeof m?.volume === "number" && m.volume > 0) ||
  typeof m?.yes_bid === "number" ||
  typeof m?.yes_ask === "number" ||
  typeof m?.last === "number";

const compactVol = (v: unknown): string => {
  if (typeof v !== "number" || !Number.isFinite(v)) return "—";
  if (v >= 10_000) return `${(v / 1000).toFixed(0)}K`;
  if (v >= 1_000) return `${(v / 1000).toFixed(1)}K`;
  return String(Math.round(v));
};

export function narrowed(series: Series[], every: string, tags: string[], q: string): Series[] {
  const w = words(q);
  const want = tags.map((t) => t.toLowerCase());
  return series.filter((s) => {
    if (every && s.every !== every) return false;
    const has = s.tags.map((t) => t.toLowerCase());
    if (!want.every((t) => has.includes(t))) return false;
    const hay = `${s.title} ${s.ticker} ${s.tags.join(" ")} ${s.every}`.toLowerCase();
    return w.every((x) => hay.includes(x));
  });
}

const srcHint = (src: unknown, about: string) => (text(src) ? hint(text(src), about) : null);
const ktable = (head: string[], rows: HTMLElement[]) => h("div", { class: "k-tw" }, h("table", {}, h("thead", {}, h("tr", {}, ...head.map((x) => h("th", {}, x)))), h("tbody", {}, ...rows)));

export function finder(o: FinderOptions) {
  const store = o.store ?? localStore;
  const el = h("div", { class: "kf" });
  const chipsEl = h("div", { class: "kf-row kf-chips" });
  const kept = h("div", { class: "kf-row kf-kept" });
  const crumb = h("div", { class: "kf-crumb" });
  const siteLine = h("div", {});
  const body = h("div", {});
  clear(el, chipsEl, kept, crumb, siteLine, body);

  let view: View = { kind: "home" };
  let n = 0;
  let cats: { name: string; tags: string[] }[] = [];
  let catSrc = "";
  let catWhy = "";
  const known = new Map<string, Series>();
  const byEvent = new Map<string, string>();
  let nextFor = "";
  let closeTimer: ReturnType<typeof setTimeout> | null = null;
  let taps = 0;
  const tapPick = (t: string) => {
    taps++;
    o.pick(t);
  };

  const learn = (s: Series | null) => {
    if (s) known.set(s.ticker, s);
    return s;
  };
  const mine = (r: any) => {
    const s = o.site();
    return !s || !text(r?.site) || text(r?.site) === s;
  };
  const other = () => note("Read for another site than this page shows: Refresh.", "warn");

  const starKey = () => `${STARS_KEY}.${siteNow()}`;
  const stars = () => (siteNow() ? readKept(starKey(), store).map(seriesOf).filter((s): s is Series => !!s) : []);
  const isStar = (t: string) => stars().some((s) => s.ticker === t);
  const toggleStar = (s: Series) => {
    if (!siteNow()) return;
    const now = stars();
    writeKept(starKey(), now.some((x) => x.ticker === s.ticker) ? now.filter((x) => x.ticker !== s.ticker) : [...now, s], store);
    drawKept();
  };
  const starBtn = (s: Series) => {
    const on = isStar(s.ticker);
    const b = h("button", { type: "button", class: "mini kf-star", "aria-pressed": String(on), "aria-label": `Keep ${s.title}` }, on ? "★" : "☆") as HTMLButtonElement;
    b.addEventListener("click", () => {
      toggleStar(s);
      const now = isStar(s.ticker);
      b.textContent = now ? "★" : "☆";
      b.setAttribute("aria-pressed", String(now));
    });
    return b;
  };

  type Watched = { ticker: string; name: string };
  const watchKey = () => `${WATCH_KEY}.${siteNow()}`;
  const watched = (): Watched[] => (siteNow() ? readKept(watchKey(), store).map((x) => ({ ticker: text(x.ticker), name: text(x.name) })) : []);
  const isWatched = (t: string) => watched().some((w) => w.ticker === t);
  const watchBtn = (m: any, name: string) => {
    const t = text(m.ticker);
    const b = h("button", { type: "button", class: "mini kf-star", "aria-pressed": String(isWatched(t)), "aria-label": `Watch ${name}` }, isWatched(t) ? "★" : "☆") as HTMLButtonElement;
    b.addEventListener("click", () => {
      if (!siteNow() || !t) return;
      const now = watched();
      writeKept(watchKey(), now.some((w) => w.ticker === t) ? now.filter((w) => w.ticker !== t) : [...now, { ticker: t, name }], store);
      const on = isWatched(t);
      b.textContent = on ? "★" : "☆";
      b.setAttribute("aria-pressed", String(on));
    });
    return b;
  };

  const chipOn = (label: string) => (view.kind === "watch" ? label === "Watch" : view.kind === "category" ? label === view.name : view.kind === "home" ? label === "More" : false);
  const drawChips = () => {
    const chip = (label: string, to: View) => {
      const b = h("button", { type: "button", class: "mini", "aria-pressed": String(chipOn(label)) }, label);
      b.addEventListener("click", () => go(to));
      return b;
    };
    const listed = CHIPS.filter((c) => cats.some((x) => x.name === c));
    clear(chipsEl, chip("Watch", { kind: "watch" }), ...listed.map((c) => chip(c, { kind: "category", name: c, every: "", tags: [] })), chip("More", { kind: "home" }));
  };

  let named = "";
  let moved = "";
  const siteNow = () => moved || o.site() || named;
  let activeTk = "";
  const setActive = (tk: string) => {
    activeTk = text(tk);
    for (const tr of body.querySelectorAll("tr[data-ticker]")) {
      tr.classList.toggle("k-sel", activeTk !== "" && tr.getAttribute("data-ticker") === activeTk);
    }
  };
  const drawKept = () => {
    if (o.box.value.trim() || !siteNow()) return clear(kept);
    const recent: Recent[] = readKept(`${RECENT_KEY}.${siteNow()}`, store);
    const chips = [
      ...stars().map((s) => {
        const b = h("button", { type: "button", class: "mini kf-kept-star" }, `★ ${s.title}`);
        b.addEventListener("click", () => openStar(s));
        return b;
      }),
      ...recent.slice(0, RECENT_MAX).map((r) => {
        const b = h("button", { type: "button", class: "mini kf-kept-recent" }, text(r.name) && text(r.name) !== r.ticker ? text(r.name) : `${r.ticker} · name ${NOT_READ}`);
        b.addEventListener("click", () => tapPick(r.ticker));
        return b;
      }),
    ];
    clear(kept, ...chips);
  };

  const crumbOf = (v: View): { label: string; go: View }[] => {
    const all = { label: "All", go: { kind: "home" } as View };
    if (v.kind === "home" || v.kind === "watch") return [];
    if (v.kind === "search") return [all, { label: `“${v.q}”`, go: v }];
    if (v.kind === "category") {
      const parts = [all, { label: v.name, go: { kind: "category", name: v.name, every: "", tags: [] } as View }];
      if (v.every) parts.push({ label: v.every, go: { ...v, tags: [] } });
      v.tags.forEach((t, i) => parts.push({ label: t, go: { ...v, tags: v.tags.slice(0, i + 1) } }));
      return parts;
    }
    return [...(crumbOf(v.from).length ? crumbOf(v.from) : [all]), { label: v.title, go: v }];
  };
  const drawCrumb = () => {
    const parts = crumbOf(view);
    clear(
      crumb,
      ...parts.flatMap((p, i) => {
        const last = i === parts.length - 1;
        const b = last ? h("span", { class: "w" }, p.label) : h("button", { type: "button", class: "mini" }, p.label);
        if (!last) b.addEventListener("click", () => go(p.go));
        return i ? [" › ", b] : [b];
      }),
    );
  };

  let listing = false;
  const shown = (ms: any[]) => {
    if (!ms.length && !listing) return;
    listing = ms.length > 0;
    o.shown(ms);
  };
  const go = (v: View) => {
    view = v;
    n++;
    clear(siteLine);
    drawChips();
    drawKept();
    drawCrumb();
    shown([]);
    if (v.kind === "home") return drawHome();
    if (v.kind === "watch") return drawWatch(n);
    if (v.kind === "category") return drawCategory(v, n);
    if (v.kind === "series") return drawSeries(v, n);
    return drawSearch(v, n);
  };

  const drawHome = () => {
    if (catWhy) return clear(body, note(catWhy, "warn"));
    if (!cats.length) return clear(body);
    clear(
      body,
      h(
        "div",
        { class: "kf-row" },
        ...cats.map((c) => {
          const b = h("button", { type: "button", class: "mini" }, c.name);
          b.addEventListener("click", () => go({ kind: "category", name: c.name, every: "", tags: [] }));
          return b;
        }),
        catSrc ? hint(catSrc, "the categories") : null,
      ),
    );
  };
  const loadCategories = async () => {
    const r = await get("/api/kalshi/finder/categories");
    const err = errorOf(r);
    catWhy = err ? `Kalshi's categories could not be read: ${err}` : "";
    if (!err && mine(r.data))
      cats = list(r.data.categories)
        .map((c) => ({ name: text(c?.name), tags: list(c?.tags).map(text).filter(Boolean) }))
        .filter((c) => c.name);
    catSrc = text(r.data?.src);
    if (!err) named = text(r.data?.site);
    drawChips();
    drawKept();
    if (view.kind === "home") drawHome();
  };

  const seriesRow = (s: Series, from: View) => {
    const name = h("button", { type: "button", class: "mini kf-name" }, s.title);
    name.addEventListener("click", () => go({ kind: "series", ticker: s.ticker, title: s.title, from }));
    return h("div", { class: "kf-s", "data-series": s.ticker }, starBtn(s), name, h("span", { class: "dim" }, `${s.ticker}${s.every ? ` · ${s.every}` : ""}`));
  };
  const seriesList = (all: Series[], from: View) => [
    ...all.slice(0, SHOWN_MAX).map((s) => seriesRow(s, from)),
    all.length > SHOWN_MAX ? h("p", { class: "dim" }, `${SHOWN_MAX} of ${all.length.toLocaleString("en-US")}: narrow it`) : null,
  ];
  const drawCategory = async (v: Extract<View, { kind: "category" }>, mineN: number) => {
    clear(body, note("Reading…"));
    const r = await get(`/api/kalshi/finder/series?category=${encodeURIComponent(v.name)}`);
    if (mineN !== n) return;
    const err = errorOf(r);
    if (err) return clear(body, note(`Kalshi's series could not be read: ${err}`, "bad"));
    if (!mine(r.data)) return clear(body, other());
    const all = list(r.data.series).map(seriesOf).filter((s): s is Series => !!learn(s));
    const sw = switchesFor(all, cats.find((c) => c.name === v.name)?.tags ?? []);
    const narrow = h("input", { "aria-label": "Narrow the list", placeholder: "narrow…", class: "kf-narrow" }) as HTMLInputElement;
    const rows = h("div", {});
    const count = h("span", {});
    const draw = () => {
      const left = narrowed(all, v.every, v.tags, narrow.value);
      clear(count, `${left.length.toLocaleString("en-US")} series`);
      clear(rows, ...(left.length ? seriesList(left, view) : [h("p", { class: "dim" }, "None.")]));
    };
    const toggle = (label: string, on: boolean, flip: () => View) => {
      const b = h("button", { type: "button", class: "mini", "aria-pressed": String(on) }, label);
      b.addEventListener("click", () => go(flip()));
      return b;
    };
    narrow.addEventListener("input", draw);
    clear(
      body,
      h(
        "div",
        { class: "kf-row" },
        ...sw.every.map((e) => toggle(e, v.every === e, () => ({ ...v, every: v.every === e ? "" : e }))),
        ...sw.tags.map((t) => toggle(t, v.tags.includes(t), () => ({ ...v, tags: v.tags.includes(t) ? v.tags.filter((x) => x !== t) : [...v.tags, t] }))),
      ),
      narrow,
      h("p", { class: "dim kf-src" }, count, " ", srcHint(r.data.src, "this list")),
      text(r.data.edge) ? h("p", { class: "dim kf-edge" }, text(r.data.edge)) : null,
      rows,
    );
    draw();
  };

  const nowMs = () => (o.now ?? Date.now)();
  const about = (m: any, withClose = true, suppressLongPays = false) => {
    const closes = withClose ? closesWords(m.close_time, nowMs()) : "";
    const pays = text(m.yes_pays);
    const showPays = pays && !(suppressLongPays && pays.length > 80);
    const badge = predDisplay(m, null).badge;
    return h("div", { class: "dim small kf-about" }, badge ? `${badge} · ` : "", showPays ? `${pays} · ` : "", closes ? `${closes} · ` : "", text(m.ticker));
  };
  const marketRow = (m: any, how: { name?: string; vol?: unknown; closes?: boolean; tap?: () => void; star?: HTMLElement; hideNoCash?: boolean; suppressLongPays?: boolean } = {}) => {
    const name = how.name ?? (text(m.outcome) || text(m.name) || `${text(m.ticker)} · name ${NOT_READ}`);
    const pays = text(m.yes_pays);
    const b = h("button", { type: "button", class: "mini kf-name", title: how.suppressLongPays && pays.length > 80 ? pays : undefined }, name);
    b.addEventListener("click", how.tap ?? (() => tapPick(text(m.ticker))));
    const prev = typeof m.previous_price === "number" ? m.previous_price : null;
    const d = dayOf(m, prev);
    const yp = yesPrice(m);
    const vol = "vol" in how ? how.vol : m.volume;
    const tk = text(m.ticker);
    return h(
      "tr",
      { class: activeTk && tk === activeTk ? "k-sel" : undefined, "data-ticker": tk, "data-prev": prev === null ? null : String(prev) },
      h("td", {}, how.star ?? watchBtn(m, name), b, about(m, !how.closes, how.suppressLongPays), m.no_cash && !how.hideNoCash ? note(o.noCash, "warn") : null),
      h("td", { class: "num k-yes-cell", "data-k": "yes" }, yp === null ? null : h("span", { class: `k-pb k-pb-${probBucket(yp)}`, "aria-hidden": "true" }), cents(yp)),
      h("td", { class: `num ${d === null ? "dim" : d > 0 ? "up" : d < 0 ? "down" : ""}`, "data-k": "day" }, d === null ? "—" : moveWords(d)),
      vol === undefined ? null : h("td", { class: "num dim" }, typeof vol === "number" ? Math.round(vol).toLocaleString("en-US") : "—"),
      how.closes ? h("td", { class: "dim" }, nyTime(m.close_time)) : null,
    );
  };
  const strikeRow = (m: any) => {
    const tk = text(m.ticker);
    const name = text(m.outcome) || text(m.name) || `${tk} · name ${NOT_READ}`;
    const tip = [text(m.yes_pays), tk].filter(Boolean).join(" · ");
    const b = h("button", { type: "button", class: "mini kf-name kf-strike-btn", title: tip || undefined }, name);
    b.addEventListener("click", () => tapPick(tk));
    const prev = typeof m.previous_price === "number" ? m.previous_price : null;
    const yp = yesPrice(m);
    const np = yp === null ? null : Math.round((100 - yp) * 100) / 100;
    return h(
      "tr",
      { class: activeTk && tk === activeTk ? "k-sel" : undefined, "data-ticker": tk, "data-prev": prev === null ? null : String(prev) },
      h("td", {}, watchBtn(m, name), b),
      h("td", { class: "num k-yes-cell", "data-k": "yes" }, yp === null ? null : h("span", { class: `k-pb k-pb-${probBucket(yp)}`, "aria-hidden": "true" }), cents(yp)),
      h("td", { class: "num k-no-cell", "data-k": "no" }, cents(np)),
      h("td", { class: "num dim" }, compactVol(m.volume)),
    );
  };
  const eventBlock = (e: any) => {
    const ms = list(e.markets);
    const moreNote = Number(e.more) > 0 ? h("p", { class: "dim" }, `${ms.length} of ${ms.length + Number(e.more)} shown: the most traded`) : null;
    if (isStrikeChain(ms)) {
      const closes = closesWords(ms[0]?.close_time, nowMs());
      const subLine = [text(e.sub_title), closes].filter(Boolean).join(" · ");
      const anyNoCash = ms.some((m) => m.no_cash);
      const active = ms.filter(isActiveStrike);
      const canFilter = active.length > 0 && active.length < ms.length;
      const tblHost = h("div", {});
      const drawChain = (showAll: boolean) => {
        const shownRows = showAll || !canFilter ? ms : active;
        clear(tblHost, ktable(["Strike", "YES", "NO", "Vol"], shownRows.map(strikeRow)));
      };
      let filterBar: HTMLElement | null = null;
      if (canFilter) {
        const activeBtn = h("button", { type: "button", class: "mini", "aria-pressed": "true" }, `Active (${active.length})`) as HTMLButtonElement;
        const allBtn = h("button", { type: "button", class: "mini", "aria-pressed": "false" }, `All (${ms.length})`) as HTMLButtonElement;
        activeBtn.addEventListener("click", () => {
          activeBtn.setAttribute("aria-pressed", "true");
          allBtn.setAttribute("aria-pressed", "false");
          drawChain(false);
        });
        allBtn.addEventListener("click", () => {
          activeBtn.setAttribute("aria-pressed", "false");
          allBtn.setAttribute("aria-pressed", "true");
          drawChain(true);
        });
        filterBar = h("div", { class: "kf-row kf-chain-bar" }, activeBtn, allBtn);
      }
      drawChain(false);
      return h(
        "div",
        { class: "kf-ev" },
        h("div", { class: "kf-ev-head" }, h("div", { class: "w" }, text(e.title) || text(e.event_ticker)), h("span", { class: "k-chain-pill" }, "OPTION CHAIN")),
        subLine ? h("div", { class: "dim small" }, subLine) : null,
        anyNoCash ? note(o.noCash, "warn") : null,
        filterBar,
        tblHost,
        moreNote,
      );
    }
    const allNoCash = ms.length > 1 && ms.every((m) => m.no_cash);
    const multi = ms.length > 1;
    return h(
      "div",
      { class: "kf-ev" },
      h("div", { class: "w" }, text(e.title) || text(e.event_ticker)),
      text(e.sub_title) ? h("div", { class: "dim" }, text(e.sub_title)) : null,
      allNoCash ? note(o.noCash, "warn") : null,
      ktable(["Outcome", "YES", "Day", "Vol"], ms.map((m) => marketRow(m, { hideNoCash: allNoCash, suppressLongPays: multi }))),
      moreNote,
    );
  };
  const readSeries = (ticker: string, cursor = "") => get(`/api/kalshi/finder/markets?series=${encodeURIComponent(ticker)}${cursor ? `&cursor=${encodeURIComponent(cursor)}` : ""}`);
  const takeIn = (r: any, ticker: string) => {
    const s = learn(seriesOf(r.series));
    for (const e of list(r.events)) byEvent.set(text(e?.event_ticker), ticker);
    return s;
  };
  const drawSeries = async (v: Extract<View, { kind: "series" }>, mineN: number, first?: any) => {
    if (!first) clear(body, note("Reading…"));
    const r = first ? { status: 200, data: first } : await readSeries(v.ticker);
    if (mineN !== n) return;
    const err = errorOf(r);
    if (err) return clear(body, note(`Kalshi's open markets could not be read: ${err}`, "bad"));
    if (!mine(r.data)) return clear(body, other());
    const s = takeIn(r.data, v.ticker) ?? known.get(v.ticker) ?? { ticker: v.ticker, title: v.title, frequency: "", every: "", tags: [], category: "" };
    let events = list(r.data.events);
    const evHost = h("div", {});
    const moreHost = h("div", {});
    const drawEvents = (cursor: string) => {
      const ms = events.flatMap((e) => list(e?.markets));
      shown(ms);
      clear(evHost, ...(events.length ? events.map(eventBlock) : [h("p", { class: "dim" }, "No open market in this series.")]));
      if (!cursor) return clear(moreHost);
      const more = h("button", { type: "button", class: "mini" }, "More") as HTMLButtonElement;
      more.addEventListener("click", async () => {
        more.disabled = true;
        const r2 = await readSeries(v.ticker, cursor);
        if (mineN !== n) return;
        const e2 = errorOf(r2);
        if (e2 || !mine(r2.data)) return clear(moreHost, e2 ? note(e2, "bad") : other());
        takeIn(r2.data, v.ticker);
        events = [...events, ...list(r2.data.events)];
        drawEvents(text(r2.data.cursor));
      });
      clear(moreHost, more);
    };
    clear(
      body,
      h("div", { class: "kf-s" }, starBtn(s), h("span", { class: "w kf-name" }, s.title), h("span", { class: "dim" }, `${s.ticker}${s.every ? ` · ${s.every}` : ""}`), srcHint(r.data.src, "this list")),
      evHost,
      moreHost,
    );
    drawEvents(text(r.data.cursor));
  };

  const drawSearch = async (v: Extract<View, { kind: "search" }>, mineN: number) => {
    clear(body, note("Reading…"));
    const r = await get(`/api/kalshi/search?q=${encodeURIComponent(v.q)}`);
    if (mineN !== n) return;
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    if (!mine(r.data)) return clear(body, other());
    const series = list(r.data.series).map(seriesOf).filter((s): s is Series => !!learn(s));
    const markets = list(r.data.markets);
    const total = Number(r.data.series_count) || series.length;
    const marketsTable = markets.length
      ? ktable(
          ["Market", "YES", "Day", "Vol", "Closes"],
          markets.map((m) => marketRow(m, { name: String(m.name || `${m.ticker} · name ${NOT_READ}`), vol: typeof m.volume_24h === "number" ? m.volume_24h : 0, closes: true })),
        )
      : null;
    const both = series.length > 0;
    clear(
      body,
      both ? h("p", { class: "dim kf-src" }, "Series", total > series.length ? ` · ${series.length} of ${total.toLocaleString("en-US")}` : "", " ", srcHint(r.data.series_src, "the series")) : null,
      ...series.map((s) => seriesRow(s, v)),
      text(r.data.series_note) ? note(text(r.data.series_note), "bad") : null,
      text(r.data.series_edges) ? h("p", { class: "dim kf-edge" }, text(r.data.series_edges)) : null,
      both ? h("p", { class: "dim kf-src" }, "Markets ", srcHint(r.data.src, "the markets")) : null,
      text(r.data.markets_error) ? note(text(r.data.markets_error), "bad") : null,
      marketsTable,
      !marketsTable && !both ? h("p", { class: "dim" }, "None.") : null,
      text(r.data.looked) ? h("p", { class: "dim kf-looked" }, text(r.data.looked)) : null,
    );
    shown(markets);
  };

  const drawWatch = async (mineN: number) => {
    const series = stars();
    const marks = watched();
    if (!series.length && !marks.length) return clear(body, h("p", { class: "dim" }, "Nothing watched: tap ☆ on a market or series."));
    clear(body, note("Reading…"));
    const rec = series.filter((s) => RECURRING.includes(s.frequency)).slice(0, WATCH_READS);
    const nowOf = async (s: Series) => {
      const r = await readSeries(s.ticker);
      if (errorOf(r) || !mine(r.data)) return null;
      takeIn(r.data, s.ticker);
      const t = soonest(r.data.events);
      return list(r.data.events)
        .flatMap((e) => list(e?.markets))
        .find((x) => t && text(x?.ticker) === t) ?? null;
    };
    const [opens, nr] = await Promise.all([
      Promise.all(rec.map(nowOf)),
      marks.length ? get(`/api/kalshi/names?tickers=${encodeURIComponent(marks.map((w) => w.ticker).join(","))}`) : Promise.resolve(null),
    ]);
    if (mineN !== n) return;
    const facts: Record<string, any> = nr && !errorOf(nr) && nr.data?.site === siteNow() ? (nr.data.names ?? {}) : {};
    const nowRows = rec.flatMap((s, i) => {
      const m = opens[i];
      return m ? [{ m, row: marketRow(m, { name: `${s.title} · ${text(m.outcome) || text(m.name)}`, vol: m.volume, tap: () => openStar(s), star: starBtn(s) }) }] : [];
    });
    const listedSeries = series.filter((s) => !nowRows.some((r) => text(r.m.event_ticker).startsWith(`${s.ticker}-`)));
    const markRows = marks.map((w) => {
      const f = facts[w.ticker] ?? {};
      const m = { ticker: w.ticker, close_time: f.close_time, previous_price: f.previous_price, yes_pays: f.yes_pays };
      return { m, row: marketRow(m, { name: text(f.name) || w.name || `${w.ticker} · name ${NOT_READ}`, vol: undefined }) };
    });
    const nowTable = nowRows.length ? ktable(["Open now", "YES", "Day", "Vol"], nowRows.map((r) => r.row)) : null;
    const markTable = markRows.length ? ktable(["Market", "YES", "Day"], markRows.map((r) => r.row)) : null;
    clear(body, nowTable, markTable, ...listedSeries.map((s) => seriesRow(s, view)));
    shown([...nowRows, ...markRows].map((r) => r.m));
  };

  const openStar = async (s: Series) => {
    if (!RECURRING.includes(s.frequency)) return go({ kind: "series", ticker: s.ticker, title: s.title, from: { kind: "home" } });
    await toNow(s.ticker, s.title);
  };
  const toNow = async (ticker: string, title: string) => {
    const v = { kind: "series" as const, ticker, title, from: { kind: "home" } as View };
    view = v;
    const mineN = ++n;
    const tap = ++taps;
    drawKept();
    drawCrumb();
    clear(body, note("Reading…"));
    const r = await readSeries(ticker);
    if (mineN !== n) return;
    const err = errorOf(r);
    if (err) return clear(body, note(`Kalshi's open markets could not be read: ${err}`, "bad"));
    if (!mine(r.data)) return clear(body, other());
    const t = soonest(r.data.events);
    drawSeries(v, mineN, r.data);
    if (t && tap === taps) o.pick(t);
  };

  let leadTimer: ReturnType<typeof setTimeout> | null = null;
  let found: { at: number; next: Next } | null = null;
  const stopTimers = () => {
    if (closeTimer) clearTimeout(closeTimer);
    if (leadTimer) clearTimeout(leadTimer);
    closeTimer = leadTimer = null;
    found = null;
  };
  const picking = () => {
    stopTimers();
    taps++;
  };
  const findNext = async (series: string, closes: number, tap: number): Promise<Next> => {
    const r = await readSeries(series);
    if (tap !== taps || errorOf(r) || !mine(r.data)) return null;
    takeIn(r.data, series);
    const nx = nextAfter(r.data.events, closes);
    found = { at: closes, next: nx };
    if (nx && "one" in nx) o.prefetch?.(nx.one);
    return nx;
  };
  const rollAt = async (mk: any, series: string, closes: number, tap: number, tries: number) => {
    closeTimer = null;
    if (tap !== taps) return;
    if (!tries) o.closed?.(mk);
    const nx = found?.at === closes && found.next ? found.next : await findNext(series, closes, tap);
    if (tap !== taps) return;
    if (nx && "one" in nx) return o.roll?.(mk, nx.one);
    if (nx) {
      o.roll?.(mk, null);
      return go({ kind: "series", ticker: series, title: known.get(series)?.title ?? series, from: { kind: "home" } });
    }
    if (tries + 1 < ROLL_TRIES) closeTimer = setTimeout(() => rollAt(mk, series, closes, tap, tries + 1), ROLL_EVERY_MS);
    else o.showNext(true);
  };

  const picked = (mk: any) => {
    stopTimers();
    o.showNext(false);
    const tk = text(mk?.ticker);
    if (!tk) return;
    const key = `${RECENT_KEY}.${siteNow() || text(mk.site) || "demo"}`;
    const before: Recent[] = readKept(key, store);
    const was = before.find((r) => r.ticker === tk);
    const ev = text(mk.event_ticker);
    const byPrefix = () => [...known.values(), ...stars()].filter((x) => ev.startsWith(`${x.ticker}-`)).sort((a, b) => b.ticker.length - a.ticker.length)[0];
    const s = known.get(byEvent.get(ev) ?? "") ?? (was?.series ? known.get(was.series) ?? stars().find((x) => x.ticker === was.series) : undefined) ?? byPrefix();
    const entry: Recent = { ticker: tk, name: text(mk.name) || tk, series: s?.ticker ?? was?.series ?? "", frequency: s?.frequency ?? was?.frequency ?? "" };
    writeKept(key, [entry, ...before.filter((r) => r.ticker !== tk)].slice(0, RECENT_MAX), store);
    drawKept();
    nextFor = entry.series;
    if (!nextFor || !RECURRING.includes(entry.frequency)) return;
    const closes = Date.parse(text(mk.close_time));
    const status = text(mk.status);
    const open = !status || status === "active" || status === "open";
    const left = Number.isFinite(closes) ? closes - (o.now ?? Date.now)() : Infinity;
    if (!open || left <= 0) return o.showNext(true);
    if (left >= 2 ** 31 - 1) return;
    if (AUTO.includes(entry.frequency) && o.roll) {
      const tap = taps;
      const series = entry.series;
      leadTimer = setTimeout(() => {
        leadTimer = null;
        findNext(series, closes, tap);
      }, Math.max(0, left - LEAD_MS));
      closeTimer = setTimeout(() => rollAt(mk, series, closes, tap, 0), left);
      return;
    }
    closeTimer = setTimeout(() => o.showNext(true), left);
  };
  const next = async () => {
    if (!nextFor) return;
    o.showNext(false);
    await toNow(nextFor, known.get(nextFor)?.title ?? nextFor);
  };

  o.box.addEventListener("keydown", (e) => {
    if (e.key !== "Enter" || !o.box.value.trim()) return;
    go({ kind: "search", q: o.box.value.trim() });
  });
  o.box.addEventListener("input", () => {
    if (!o.box.value.trim() && view.kind === "search") go({ kind: "home" });
    else drawKept();
  });

  const siteChanged = (now: string) => {
    n++;
    taps++;
    stopTimers();
    o.showNext(false);
    nextFor = "";
    cats = [];
    catSrc = "";
    catWhy = "";
    known.clear();
    byEvent.clear();
    named = now;
    moved = now;
    view = { kind: "home" };
    o.box.value = "";
    shown([]);
    clear(body);
    drawChips();
    drawCrumb();
    drawKept();
    clear(siteLine, note(`Cleared: the site in use is now ${now === "live" ? "Live" : "Demo"}.`, "warn"));
  };
  try {
    const s = store();
    const old = s?.getItem(STARS_KEY);
    if (s && old !== null && old !== undefined) {
      if (s.getItem(`${STARS_KEY}.demo`) === null) s.setItem(`${STARS_KEY}.demo`, old);
      s.removeItem(STARS_KEY);
    }
  } catch {
  }

  go({ kind: "home" });
  loadCategories();
  const reload = () => {
    moved = "";
    loadCategories();
  };
  return { el, picked, picking, next, siteChanged, reload, setActive };
}
