import { keyOf, say } from "./notices";
import { get, post, errorOf } from "./api";
import { dateOf, nyWall } from "./chartdata";
import { nyTime } from "./fmt";
import { rowMore } from "./stockmenu";
import { searchPage, trendingPage } from "./newsarchive";
import { getMySymbols, onLiveNews, sameStory, setMySymbols } from "./newsstream";
import { h, num, note, clear, hint } from "./ui";
import { setParams, symbolParam } from "./windows";

export const NEWS_MS = 60_000;
export const FILTERS: [string, string][] = [
  ["mine", "MY SYMBOLS"],
  ["markets", "MARKETS"],
  ["fed", "FED"],
  ["oil", "OIL"],
  ["all", "ALL"],
];

export function linkOk(s: unknown): s is string {
  return typeof s === "string" && /^https?:\/\/[^\s"'<>]+$/i.test(s);
}

export function readsOf(i: any): string {
  if (i.reads === "story" || i.reads === "link" || i.reads === "") return i.reads;
  if (String(i.source ?? "").startsWith("IBKR:")) return "story";
  return linkOk(i.link) ? "link" : "";
}

/** Its time in New York, with the year of a story from the archive. */
function toldAt(iso: unknown): string {
  const at = Date.parse(String(iso ?? ""));
  const full = nyTime(iso);
  return Date.now() - at > 300 * 86_400_000 ? full.replace(", ", `, ${dateOf(nyWall(at)).slice(0, 4)}, `) : full;
}

/** The time alone for a headline of today: the day and "NY" are in its hover words. */
export function newsTime(iso: unknown, src: unknown): HTMLElement {
  const full = toldAt(iso);
  const today = nyTime(new Date().toISOString()).split(", ")[0];
  return num(full.replace(`${today}, `, "").replace(" NY", ""), `${full}${src ? ` · ${src}` : ""}`);
}

/** The symbols of a headline, but not in a list that is all about that one. */
function symbolsOf(i: any, about?: string | null): HTMLElement | null {
  const of = (i.symbols ?? []) as string[];
  return of.length && !(of.length === 1 && of[0].toUpperCase() === about?.toUpperCase()) ? h("span", { class: "sym" }, ` · ${of.join(" ")}`) : null;
}

/** A company's own words, by the wire that carried them: marked wherever a headline shows. */
export const releaseMark = (words = "PRESS RELEASE") => h("span", { class: "nrel", title: "Press release" }, words);

export function headlineRow(i: any, open?: (id: number) => void, fresh = false, about?: string | null): HTMLElement {
  const reads = readsOf(i);
  const meta = h(
    "div",
    { class: "nmeta" },
    fresh ? h("span", { class: "nt-new" }, "NEW") : null,
    fresh ? " " : null,
    i.release ? releaseMark() : null,
    newsTime(i.published_at, i.src),
    " · ",
    h("span", { class: "dim" }, String(i.source ?? "")),
    symbolsOf(i, about),
    (i.topics ?? []).length ? h("span", { class: "dim" }, ` · ${(i.topics as string[]).join(" ")}`) : null,
    reads ? h("span", { class: "nword", "data-reads": reads }, reads) : null,
    rowMore(...((i.symbols ?? []) as string[])),
  );
  const words = String(i.headline ?? "");
  const id = Number(i.id);
  const can = open && Number.isFinite(id);
  let text: HTMLElement;
  if (reads === "link" && linkOk(i.link)) {
    text = h("a", { href: i.link, target: "_blank", rel: "noopener noreferrer", class: "nhead" }, words);
    if (can)
      text.addEventListener("click", (e) => {
        e.preventDefault();
        open(id);
      });
  } else if (reads === "story" && can) {
    text = h("button", { type: "button", class: "nhead nopen", onclick: () => open(id) }, words);
  } else {
    text = h("span", { class: "nhead" }, words);
  }
  const marks = [fresh && "news-fresh", i.release && "nt-release"].filter(Boolean).join(" ");
  return h("li", marks ? { class: marks } : {}, meta, text);
}

export const MOOMOO_KIND: Record<string, string> = { news: "news", notices: "notice", research: "research" };

export function moomooRow(i: any, open: (i: any) => void, about?: string | null): HTMLElement {
  const kind = MOOMOO_KIND[String(i.kind)] ?? "news";
  const meta = h(
    "div",
    { class: "nmeta" },
    newsTime(i.published_at, "Moomoo's news search, read when the symbol came into view (kept 2 minutes, never stored)"),
    " · ",
    h("span", { class: "dim" }, "MOOMOO"),
    h("span", { class: "dim", "data-mm-kind": kind }, ` ${kind}`),
    symbolsOf(i, about),
    linkOk(i.link) ? h("span", { class: "nword", "data-reads": "link" }, "link") : null,
    rowMore(...((i.symbols ?? []) as string[])),
  );
  const text = h("button", { type: "button", class: "nhead nopen", onclick: () => open(i) }, String(i.headline ?? ""));
  return h("li", { "data-moomoo": "" }, meta, text);
}

/** An article of the archive: opened from what the search gave, and never one of the app's own headlines. */
function archiveRow(i: any, open: (i: any) => void): HTMLElement {
  const meta = h(
    "div",
    { class: "nmeta" },
    newsTime(i.published_at, "MarketNewsAPI's archive"),
    " · ",
    h("span", { class: "dim" }, String(i.from ?? "")),
    symbolsOf(i),
    rowMore(...((i.symbols ?? []) as string[])),
  );
  return h("li", { "data-archive": "" }, meta, h("button", { type: "button", class: "nhead nopen", onclick: () => open(i) }, String(i.headline ?? "")));
}

export function moomooReader(i: any): HTMLElement[] {
  const kind = MOOMOO_KIND[String(i.kind)] ?? "news";
  return [
    h("h3", {}, String(i.headline ?? "")),
    h("p", { class: "dim" }, `Moomoo ${kind}, from Moomoo's news search · ${nyTime(i.published_at)}${(i.symbols ?? []).length ? ` · ${(i.symbols as string[]).join(" ")}` : ""}`),
    linkOk(i.link) ? h("a", { href: i.link, target: "_blank", rel: "noopener noreferrer", class: "nout" }, "Open on Moomoo") : h("p", { class: "dim" }, "Moomoo gave no page of its own for this one."),
  ];
}

/** How the wording sounds, from -1 to 1. Never green or red: it is no sign to buy or sell. */
function toneWords(t: any): string | null {
  const said = [["headline", t?.headline], ["text", t?.body]].flatMap(([of, n]) => {
    if (typeof n !== "number" || !Number.isFinite(n)) return [];
    const s = Math.abs(n).toFixed(2);
    return `${of} ${s === "0.00" ? "" : n > 0 ? "+" : "−"}${s}`;
  });
  return said.length ? ` · Tone: ${said.join(", ")}` : null;
}

export function readerBody(d: any, open: (id: number) => void): HTMLElement[] {
  const out: HTMLElement[] = [
    h("h3", { class: "nreader-head" }, String(d.headline ?? "")),
    h(
      "div",
      { class: "nmeta" },
      num(toldAt(d.published_at), d.src),
      " · ",
      h("span", { class: "dim" }, String(d.from ?? d.source ?? "")),
      (d.symbols ?? []).length ? h("span", { class: "sym" }, ` · ${(d.symbols as string[]).join(" ")}`) : null,
      d.publisher ? ` · ${String(d.publisher)}` : null,
      toneWords(d.tone),
    ),
  ];
  if (d.summary?.text)
    out.push(...String(d.summary.text).split("\n\n").map((p) => h("p", { class: "nsummary" }, p)), h("p", { class: "dim small" }, `Summary: ${String(d.summary.from ?? "")}`));
  const st = d.story;
  if (st) {
    if (st.state === "read") {
      const text = String(st.text ?? "");
      out.push(
        text ? h("div", { class: "nstory", tabindex: "0", "aria-label": "The story" }, text) : note("The story came back with no text.", "info"),
        h("p", { class: "dim small" }, `${st.again ? "Read" : "Read just now"} through your Interactive Brokers account at ${nyTime(st.read_at)}${st.again ? ", kept here for a day" : ""}.`),
      );
    } else if (st.state === "file") out.push(note(String(st.words ?? ""), "info"));
    else if (st.state === "quiet") out.push(note(String(st.words ?? ""), "warn"));
    else out.push(note(`The story cannot be read: ${String(st.words ?? "")}`, "bad"));
  }
  const next = Number(d.next_part);
  if (d.next_part != null && Number.isFinite(next))
    out.push(h("button", { type: "button", class: "mini", "data-next": "", onclick: () => open(next) }, "Next part"));
  if (linkOk(d.link))
    out.push(
      h("p", {}, h("a", { href: d.link, target: "_blank", rel: "noopener noreferrer", class: "button nout" }, String(d.link_words ?? `Open the article at ${String(d.site ?? "its site")}`))),
    );
  else if (!st && !d.summary?.text) out.push(note("Nothing more than the headline comes from this source.", "info"));
  return out;
}

const txt = (v: unknown) => String(v ?? "");

export function filingBody(f: any, read: (seq: number, box: HTMLElement) => void): HTMLElement[] {
  const out: HTMLElement[] = [];
  if (f.line && f.kind !== "event") out.push(h("p", { class: "nfiling-line" }, txt(f.line)));
  if (f.unread) out.push(note(txt(f.unread), "warn"));
  const t = f.table;
  if (f.kind === "insider" && t) {
    if (t.amended_words) out.push(note(txt(t.amended_words), "info"));
    const who = (t.owners ?? []).map((o: any) => `${txt(o.name)} (${txt(o.role)})`).join("; ") + (t.owners_cut ? ` (${txt(t.owners_cut)})` : "");
    out.push(h("p", { class: "dim small" }, `${txt(t.issuer)} (${txt(t.symbol)}) · ${who} · 10b5-1 plan: ${txt(t.plan)}`));
    const cols = ["Date", "What", "Shares", "Price", "Total", "Held after", "Direct"];
    const rows = (t.rows ?? []).map((r: any) =>
      h(
        "tr",
        { title: r.code_text ? txt(r.code_text) : "" },
        h("td", {}, txt(r.date)),
        h("td", {}, `${txt(r.what)}${r.side ? `, ${txt(r.side)}` : ""}${r.table === "shares" ? "" : ` · ${txt(r.security)}`}${(r.notes ?? []).length ? ` [${(r.notes as string[]).join(", ")}]` : ""}`),
        h("td", { class: "r" }, txt(r.shares)),
        h("td", { class: "r" }, txt(r.price)),
        h("td", { class: "r" }, txt(r.total)),
        h("td", { class: "r" }, txt(r.after)),
        h("td", {}, txt(r.direct)),
      ),
    );
    out.push(h("table", { class: "nform4" }, h("thead", {}, h("tr", {}, ...cols.map((c) => h("th", {}, c)))), h("tbody", {}, ...rows)));
    if (t.cut_words) out.push(note(txt(t.cut_words), "info"));
    const notes = (t.footnotes ?? []).map((n: any) => h("li", {}, `[${txt(n.id)}] ${txt(n.text)}`));
    if (notes.length) out.push(h("ol", { class: "nnotes small" }, ...notes));
    if (t.footnotes_cut) out.push(note(txt(t.footnotes_cut), "info"));
    if (t.remarks) out.push(h("p", { class: "dim small" }, `Remarks: ${txt(t.remarks)}`));
  }
  if (f.kind === "holder" && (f.holders ?? []).length)
    out.push(
      h(
        "table",
        { class: "nholders" },
        h("thead", {}, h("tr", {}, h("th", {}, "Holder"), h("th", {}, "Of the class"), h("th", {}, "Shares"))),
        h("tbody", {}, ...(f.holders as any[]).map((x) => h("tr", {}, h("td", {}, txt(x.name)), h("td", { class: "r" }, txt(x.percent)), h("td", { class: "r" }, txt(x.shares))))),
      ),
    );
  if (f.kind === "event" && (f.items ?? []).length) out.push(h("ul", { class: "nitems" }, ...(f.items as string[]).map((i) => h("li", {}, txt(i)))));
  const docs = (f.docs ?? []).map((d: any) => {
    const box = h("div", { class: "nexhibit" });
    const name = `${txt(d.type)} · ${txt(d.name)}`;
    const act = d.reads
      ? h("button", { type: "button", class: "mini", "data-seq": txt(d.seq), onclick: () => read(Number(d.seq), box) }, "Read")
      : linkOk(d.link)
        ? h("a", { href: d.link, target: "_blank", rel: "noopener noreferrer", class: "mini" }, "Open")
        : null;
    return h("li", {}, name, " ", act, box);
  });
  if (docs.length) out.push(h("ul", { class: "ndocs" }, ...docs));
  return out;
}

export function exhibitBody(x: any): HTMLElement[] {
  if (x.unread) return [note(txt(x.unread), "warn")];
  const out = [h("p", { class: "dim small" }, `${txt(x.label)}:`), h("div", { class: "nstory", tabindex: "0", "aria-label": "The exhibit" }, txt(x.text))];
  if (x.cut) out.push(note(txt(x.cut), "info"));
  if (x.cut && linkOk(x.link)) out.push(h("a", { href: x.link, target: "_blank", rel: "noopener noreferrer", class: "mini" }, "Open at sec.gov"));
  return out;
}

/** What is odd about the sources: each said once by its key, and behind the "?" while it lasts. */
export function sourceRemarks(sources: any[]): [key: string, words: string][] {
  const down = sources.filter((s) => s.state !== "ok" && !String(s.code).startsWith("IBKR:"));
  const out = down.map((s): [string, string] => [
    keyOf("news.source", s.code),
    s.code === "IBKR"
      ? `IBKR news is not coming through: ${s.detail}. The other sources still show.`
      : `${s.name} is down: ${s.detail || "no answer"}${s.last_ok ? ` (last read fine ${nyTime(s.last_ok)})` : ""}. The others still show.`,
  ]);
  for (const s of sources.filter((s) => s.state === "ok" && s.kind === "feed" && s.detail)) out.push([keyOf("news.source", s.code), `${s.name}: ${s.detail}.`]);
  return out;
}

export function broughtLine(sources: any[]): HTMLElement {
  return h(
    "div",
    { class: "nsrc" },
    ...sources
      .filter((s) => !String(s.code).startsWith("IBKR:") && typeof s.brought === "string")
      .map((s) => num(String(s.brought), s.brought_src)),
  );
}

export interface NewsView {
  el: HTMLElement;
  setSymbol: (s: string | null) => void;
  refresh: () => Promise<void>;
  stop: () => void;
  setPaused: (on: boolean) => void;
  state: () => { filter: string; symbol: string | null };
}

const isFilter = (v: unknown): v is string => FILTERS.some(([k]) => k === v);

export function newsView(
  opts: { limit?: number; strip?: HTMLElement; symbol?: string | null; filter?: string | null; onState?: (s: { filter: string; symbol: string | null }) => void } = {},
): NewsView {
  const kept = localStorage.getItem("news.filter");
  let filter = isFilter(opts.filter) ? opts.filter : isFilter(kept) ? kept : "mine";
  let symbol: string | null = opts.symbol ?? null;
  const told = () => opts.onState?.({ filter, symbol });
  const notes = h("div", { "aria-live": "polite" });
  const list = h("ul", { class: "news" });
  const foot = h("p", { class: "dim small" });
  const brought = h("div", {});
  const buttons = FILTERS.map(([key, label]) => {
    const b = h("button", { type: "button", class: "mini", "aria-pressed": "false", "data-filter": key }, label) as HTMLButtonElement;
    b.addEventListener("click", () => {
      page = null;
      showList(true);
      filter = key;
      symbol = null;
      localStorage.setItem("news.filter", key);
      told();
      refresh();
    });
    return b;
  });
  const symChip = h("span", { class: "sym" });
  const lookMsg = h("div", { "aria-live": "polite" });
  let bigdata = "on";
  const lookNow = async (b: HTMLButtonElement) => {
    if (!symbol) return;
    if (bigdata === "off") return clear(lookMsg, note("Bigdata is off on Setup: nothing asked.", "bad"));
    b.disabled = true;
    const r = await post("/api/news/look", { symbol });
    b.disabled = false;
    const e = errorOf(r);
    if (e) return clear(lookMsg, note(`Bigdata: ${e}`, "bad"));
    clear(lookMsg, num(`Bigdata: ${r.data.words} (${Math.round(r.data.spent_today ?? 0)} of ${r.data.allowance} credits today for looks)`, r.data.spent_src));
    await refresh();
  };
  let oldest = false;
  const order = h("button", { type: "button", class: "mini", "data-news-order": "", "aria-pressed": "false", title: "Sort by news time: newest, then oldest" }, "NEWEST ▼") as HTMLButtonElement;
  order.addEventListener("click", () => {
    oldest = !oldest;
    order.textContent = oldest ? "OLDEST ▲" : "NEWEST ▼";
    order.setAttribute("aria-pressed", String(oldest));
    renderItems(getMySymbols());
  });
  /* The two pages looked up at MarketNewsAPI, there while it is switched on. */
  let page: "trending" | "search" | null = null;
  const foundRow = (i: any) =>
    archiveRow(i, (it) => {
      asked++;
      showList(false);
      clear(readerBox, ...readerBody(it, () => {}));
    });
  const search = searchPage(foundRow);
  const trending = trendingPage((s, days) => {
    turnTo("search");
    search.about(s, days);
  });
  const turnTo = (to: "trending" | "search") => {
    page = to;
    showList(true);
    if (to === "trending") trending.show();
  };
  const pages = (["trending", "search"] as const).map((key) => {
    const b = h("button", { type: "button", class: "mini", "aria-pressed": "false", "data-page": key }, key.toUpperCase()) as HTMLButtonElement;
    b.addEventListener("click", () => turnTo(key));
    return b;
  });
  const pressed = () => {
    for (const b of buttons) b.setAttribute("aria-pressed", String(!page && !symbol && b.dataset.filter === filter));
    for (const b of pages) b.setAttribute("aria-pressed", String(b.dataset.page === page));
  };
  const bar = h("div", { class: "news-filters", role: "group", "aria-label": "News filter" }, ...buttons, order, symChip);
  if (opts.strip) opts.strip.append(bar);
  const readerBox = h("div", { class: "nreader-body", "aria-live": "polite" });
  const back = h("button", { type: "button", class: "mini", "data-back": "" }, "Back to headlines") as HTMLButtonElement;
  const reader = h("article", { class: "nreader", "aria-label": "The reader" }, back, readerBox);
  reader.hidden = true;
  const showList = (on: boolean) => {
    reader.hidden = on;
    list.hidden = brought.hidden = foot.hidden = !on || page !== null;
    order.hidden = symChip.hidden = page !== null;
    trending.el.hidden = !on || page !== "trending";
    search.el.hidden = !on || page !== "search";
    pressed();
  };
  back.addEventListener("click", () => showList(true));
  let asked = 0;
  const open = async (id: number) => {
    const mine = ++asked;
    showList(false);
    clear(readerBox, note("Reading…", "info"));
    const r = await get(`/api/news/story?id=${encodeURIComponent(String(id))}`);
    if (mine !== asked) return;
    const e = errorOf(r);
    if (e) return clear(readerBox, note(`This headline cannot be opened: ${e}`, "bad"));
    clear(readerBox, ...readerBody(r.data, open));
    reader.scrollIntoView?.({ block: "nearest" });
    if (r.data.source === "SEC") {
      const more = h("div", { class: "nfiling" }, note("Reading the filing…", "info"));
      readerBox.append(more);
      const f = await get(`/api/news/filing?id=${encodeURIComponent(String(id))}`);
      if (mine !== asked) return;
      const fe = errorOf(f);
      if (fe) return clear(more, note(`The filing cannot be read here: ${fe}`, "warn"));
      clear(more, ...filingBody(f.data, readExhibit(id)));
    }
  };
  const readExhibit = (id: number) => async (seq: number, box: HTMLElement) => {
    clear(box, note("Reading…", "info"));
    const x = await get(`/api/news/exhibit?id=${encodeURIComponent(String(id))}&seq=${encodeURIComponent(String(seq))}`);
    const e = errorOf(x);
    if (e) return clear(box, note(`This exhibit cannot be read: ${e}`, "bad"));
    clear(box, ...exhibitBody(x.data));
  };
  const el = h("div", {}, opts.strip ? null : bar, notes, lookMsg, reader, list, brought, foot, trending.el, search.el);
  showList(true);
  const maxItems = opts.limit ?? 60;
  let currentItems: any[] = [];
  let mm: any[] = [];
  /** A coin's stories, read at MarketNewsAPI: none of the stored ones is filed under a coin. */
  let coins: any[] = [];
  let coinsOf: string | null = null;
  let mmProblem: string | null = null;
  let remarks: [key: string, words: string][] = [];
  let unread = false;
  let mmOdd = false;
  const openMm = (i: any) => {
    asked++;
    showList(false);
    clear(readerBox, ...moomooReader(i));
  };
  let lastSources: any[] = [];
  let lastSourcesSrc = "";
  let lastWords = "";
  const freshIds = new Set<number>();

  function renderItems(mySyms: string[]) {
    const shown = new Set(currentItems.map((i: any) => Number(i.id)));
    for (const id of freshIds) if (!shown.has(id)) freshIds.delete(id);
    const all = [...currentItems, ...mm, ...coins];
    if (!all.length) {
      clear(
        list,
        h(
          "li",
          { class: "dim" },
          symbol
            ? `No headlines for ${symbol} in the last 30 days.`
            : filter === "mine" && !mySyms.length
              ? "Nothing held or watched yet: add symbols to a watchlist."
              : "No headlines for this filter yet.",
        ),
      );
    } else {
      const at = (i: any): number => {
        const t = Date.parse(String(i.published_at ?? ""));
        return Number.isFinite(t) ? t : Infinity;
      };
      const late = (i: any): number => {
        const t = at(i);
        return t === Infinity ? -Infinity : t;
      };
      const ordered = oldest ? [...all].sort((a, b) => at(a) - at(b) || 0) : mm.length || coins.length ? [...all].sort((a, b) => late(b) - late(a) || 0) : currentItems;
      clear(list, ...ordered.map((i: any) => (i.mm ? moomooRow(i, openMm, symbol) : i.coin ? foundRow(i) : headlineRow(i, open, freshIds.has(Number(i.id)), symbol))));
    }
    const ok = lastSources.filter((s: any) => s.state === "ok" && !String(s.code).startsWith("IBKR:")).map((s: any) => s.code);
    clear(
      foot,
      num(`${currentItems.length + coins.length} headlines${mm.length ? ` · ${mm.length} from Moomoo` : ""}`, lastSourcesSrc),
      hint(
        [lastWords, `Active: ${ok.join(", ") || "none"}.`, ...remarks.map((x) => x[1]), "Halts show for held/watched symbols."].join(" "),
        "the news",
      ),
    );
  }

  function matchesView(item: any): boolean {
    const syms: string[] = Array.isArray(item.symbols) ? item.symbols.map((s: any) => String(s).toUpperCase()) : [];
    const tops: string[] = Array.isArray(item.topics) ? item.topics.map((t: any) => String(t).toUpperCase()) : [];
    const mine = getMySymbols();
    if (symbol) return syms.includes(symbol.toUpperCase());
    if (item.source === "NASDAQ-HALTS" && !syms.some((s) => mine.includes(s))) return false;
    if (filter === "mine") return syms.some((s) => mine.includes(s));
    if (filter === "markets") return tops.includes("MARKETS");
    if (filter === "fed") return tops.includes("FED");
    if (filter === "oil") return tops.includes("OIL");
    return true;
  }

  async function refresh() {
    pressed();
    const look = h("button", { type: "button", class: "mini", "data-look": "" }, "Bigdata: look now") as HTMLButtonElement;
    look.addEventListener("click", () => lookNow(look));
    if (!symbol) clear(lookMsg);
    const stock = symbol !== null && /^[A-Z0-9.-]+$/i.test(symbol);
    clear(symChip, ...(symbol ? [h("button", { type: "button", class: "mini on", onclick: () => { symbol = null; told(); refresh(); }, "aria-label": `Showing ${symbol}: show the filter instead` }, `${symbol} ×`), stock ? look : ""] : []));
    const q = symbol ? `symbol=${encodeURIComponent(symbol)}` : `filter=${filter}`;
    const mmFor = symbol;
    const mmAsk = mmFor && stock ? get(`/api/moomoo/news?symbol=${encodeURIComponent(mmFor)}`) : null;
    const coinAsk = mmFor && /^[A-Z0-9]+\/USD$/i.test(mmFor) ? get(`/api/news/archive?symbol=${encodeURIComponent(mmFor)}`) : null;
    const r = await get(`/api/news?${q}&limit=${maxItems}`);
    const m = mmAsk ? await mmAsk : null;
    const c = coinAsk ? await coinAsk : null;
    if (mmFor !== symbol) return;
    const coinProblem = c && r.data?.archive === true ? errorOf(c) : null;
    // One read that fails takes nothing off the screen.
    if (!coinProblem || coinsOf !== mmFor) coins = c && !errorOf(c) ? ((c.data?.items ?? []) as any[]).map((x) => ({ ...x, coin: true })) : [];
    coinsOf = mmFor;
    if (!m) {
      mm = [];
      mmProblem = null;
      mmOdd = false;
    } else {
      const me = errorOf(m);
      const kinds = Object.values(m.data?.kinds ?? {}) as any[];
      mm = me || m.data?.off ? [] : ((m.data?.items ?? []) as any[]).map((x) => ({ ...x, mm: true }));
      mmOdd = !me && m.data?.odd === true;
      mmProblem = me ?? (mmOdd ? String(m.data?.words ?? "") : (kinds.find((k) => k?.problem)?.problem ?? null));
    }
    const err = errorOf(r);
    if (err) {
      if (currentItems.length) say("news.read", "News could not be read again: the last headlines stay.", { still: () => el.isConnected && unread });
      else clear(notes, note(`News cannot be read: ${err}`, "bad"));
      unread = true;
      return;
    }
    const d = r.data;
    if (Array.isArray(d.my_symbols)) setMySymbols(d.my_symbols);
    if (typeof d.bigdata === "string") bigdata = d.bigdata;
    if (bigdata === "off") look.textContent = "Bigdata: off on Setup";
    // Not put in again while they stand there: that would take the keyboard off them.
    if (d.archive !== true) for (const b of pages) b.remove();
    else if (!bar.contains(pages[0])) order.before(...pages);
    if (page && d.archive !== true) {
      page = null;
      showList(true);
    }
    lastSources = d.sources ?? [];
    lastSourcesSrc = d.sources_src ?? "";
    lastWords = d.words ?? "";
    unread = false;
    clear(notes, lastSources.length ? null : note("No source read yet.", "info"));
    remarks = sourceRemarks(lastSources);
    if (mmProblem) remarks.push(["news.moomoo", `Moomoo news: ${mmProblem}`]);
    if (coinProblem) remarks.push(["news.coin", coinProblem]);
    // A symbol Moomoo does not know is no trouble.
    for (const [key, words] of remarks) if (!(key === "news.moomoo" && mmOdd)) say(key, words, { still: () => el.isConnected && remarks.some((x) => x[0] === key) });
    clear(brought, broughtLine(lastSources));
    currentItems = [...(d.items ?? [])];
    renderItems(d.my_symbols ?? getMySymbols());
  }

  let paused = false;
  let timer: ReturnType<typeof setInterval> | null = null;
  const offLive = onLiveNews((incoming) => {
    if (!el.isConnected) {
      offLive();
      window.removeEventListener("station:news-open", onExternalOpen);
      return;
    }
    if (paused) return;
    let changed = false;
    for (const item of [...incoming].reverse()) {
      if (!matchesView(item)) continue;
      if (currentItems.some((x) => Number(x.id) === item.id || sameStory(x, item))) {
        continue;
      }
      freshIds.add(item.id);
      currentItems.unshift(item);
      changed = true;
    }
    if (currentItems.length > maxItems) currentItems.length = maxItems;
    if (changed) renderItems(getMySymbols());
  });

  const onExternalOpen = (e: Event) => {
    if (!el.isConnected) {
      window.removeEventListener("station:news-open", onExternalOpen);
      return;
    }
    const id = Number((e as CustomEvent).detail);
    if (paused || !Number.isFinite(id)) return;
    e.preventDefault();
    void open(id);
  };
  window.addEventListener("station:news-open", onExternalOpen);

  const startTimer = () => {
    if (timer !== null) return;
    timer = setInterval(() => {
      if (typeof document === "undefined") {
        if (timer !== null) clearInterval(timer);
        timer = null;
        return;
      }
      if (!el.isConnected) {
        if (timer !== null) clearInterval(timer);
        timer = null;
        offLive();
        window.removeEventListener("station:news-open", onExternalOpen);
        return;
      }
      if (!paused && !document.hidden) void refresh();
    }, NEWS_MS);
  };
  startTimer();

  return {
    el,
    setSymbol: (s: string | null) => {
      page = null;
      showList(true);
      symbol = s;
      told();
      if (!paused) void refresh();
    },
    refresh,
    stop: () => {
      if (timer !== null) clearInterval(timer);
      timer = null;
      offLive();
      if (typeof window !== "undefined") window.removeEventListener("station:news-open", onExternalOpen);
    },
    setPaused: (on: boolean) => {
      if (paused === on) return;
      paused = on;
      if (on) {
        if (timer !== null) clearInterval(timer);
        timer = null;
      } else if (el.isConnected) {
        startTimer();
        if (!document.hidden) void refresh();
      }
    },
    state: () => ({ filter, symbol }),
  };
}

export async function newsPage(root: HTMLElement) {
  const q = new URLSearchParams(location.search);
  const sym = symbolParam(q.get("symbol"));
  const strip = h("div", { class: "wp-strip" }, h("h2", {}, "NEWS"));
  const v = newsView({
    limit: 200,
    strip,
    symbol: sym,
    filter: q.get("filter"),
    onState: (s) => root.isConnected && setParams({ filter: s.filter, symbol: s.symbol }),
  });
  clear(root, h("section", { class: "wpanel" }, strip, h("div", { class: "wp-body" }, v.el)));
  await v.refresh();
}

export interface NewsMarkerItem {
  id: string;
  headline: string;
  source: string;
  publishedAt: string;
  nyTimeWords: string;
  nyDate: string;
  nyWallSec: number;
}

const newsMarkerCache = new Map<string, { at: number; items: NewsMarkerItem[]; p?: Promise<NewsMarkerItem[]> }>();
let newsLastFetchRef: unknown = null;

export async function readCachedSymbolNews(sym: string): Promise<NewsMarkerItem[]> {
  const curFetch = (globalThis as { fetch?: unknown }).fetch ?? null;
  if (newsLastFetchRef !== null && curFetch !== newsLastFetchRef) {
    newsMarkerCache.clear();
  }
  newsLastFetchRef = curFetch;
  const key = sym.trim().toUpperCase();
  if (!key) return [];
  const had = newsMarkerCache.get(key);
  if (had && Date.now() - had.at < NEWS_MS) {
    return had.p ? had.p : had.items;
  }
  let p: Promise<NewsMarkerItem[]> | null = null;
  p = (async (): Promise<NewsMarkerItem[]> => {
    try {
      const r = await get(`/api/news?symbol=${encodeURIComponent(key)}&limit=60`);
      if (errorOf(r) || !Array.isArray(r.data?.items)) return [];
      const parsed: NewsMarkerItem[] = [];
      for (const raw of r.data.items) {
        if (!raw || typeof raw !== "object") continue;
        const pub = String(raw.published_at ?? "");
        const ms = Date.parse(pub);
        if (!Number.isFinite(ms)) continue;
        const wall = nyWall(ms);
        parsed.push({
          id: String(raw.id ?? `${ms}-${parsed.length}`),
          headline: String(raw.headline ?? ""),
          source: String(raw.source ?? ""),
          publishedAt: pub,
          nyTimeWords: nyTime(pub),
          nyDate: dateOf(wall),
          nyWallSec: wall,
        });
      }
      const entry = newsMarkerCache.get(key);
      if (entry && entry.p === p) {
        entry.items = parsed;
        entry.at = Date.now();
        delete entry.p;
      }
      return parsed;
    } catch {
      return [];
    }
  })();
  newsMarkerCache.set(key, { at: Date.now(), items: [], p });
  return p;
}
