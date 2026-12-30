import { get, errorOf } from "./api";
import { dateOf, nyWall } from "./chartdata";
import { nyTime } from "./fmt";
import { rowMore } from "./stockmenu";
import { h, num, note, clear } from "./ui";
import { lastText } from "./watchrow";

/** What it is asked for, its name, and how many days back its articles go. */
const SPANS: [string, string, number][] = [
  ["1h", "1 HOUR", 0],
  ["24h", "24 HOURS", 1],
  ["7d", "7 DAYS", 7],
];

function priced(symbol: string, q: any): (HTMLElement | null)[] {
  const last = q?.last;
  if (typeof last !== "number" || !Number.isFinite(last)) return [h("span", { class: "dim" }, "—"), null];
  const pct = typeof q.change_ratio === "number" ? q.change_ratio * 100 : null;
  const cls = pct === null || pct === 0 ? "" : pct > 0 ? "up" : "down";
  return [
    num(lastText(last), q.src ?? `Alpaca, ${symbol}`),
    pct === null ? null : num(`${pct > 0 ? "+" : pct < 0 ? "−" : ""}${Math.abs(pct).toFixed(1)}%`, "Alpaca: the last price against the previous close", cls),
  ];
}

/** The tickers most written about, asked for by `show`. A click looks for the articles themselves. */
export function trendingPage(find: (symbol: string, days: number) => void): { el: HTMLElement; show(): void } {
  let span = SPANS[1];
  let asked = 0;
  const list = h("ul", { class: "ntrend" });
  const at = h("span", { class: "dim small" });
  const said = h("div", { "aria-live": "polite" });
  const buttons = SPANS.map((of) => {
    const b = h("button", { type: "button", class: "mini", "data-span": of[0], "aria-pressed": "false" }, of[1]);
    b.addEventListener("click", () => {
      span = of;
      void show();
    });
    return b;
  });
  const row = (i: any, q?: any) => {
    const s = String(i.symbol);
    const [price, change] = priced(s, q);
    return h(
      "li",
      { "data-symbol": s },
      h("button", { type: "button", class: "nopen sym", "aria-label": `${s}: its articles`, onclick: () => find(s, span[2]) }, s),
      price,
      change ?? h("span"),
      h("span", {}, Number(i.articles).toLocaleString("en-US")),
      rowMore(s),
    );
  };
  const draw = (items: any[], by?: Map<unknown, any>) =>
    clear(list, h("li", { class: "dim small" }, ...["Ticker", "Price", "Change", "Articles", ""].map((c) => h("span", {}, c))), ...items.map((i) => row(i, by?.get(i.symbol))));
  async function show() {
    const mine = ++asked;
    for (const b of buttons) b.setAttribute("aria-pressed", String(b.dataset.span === span[0]));
    const r = await get(`/api/news/trending?window=${span[0]}`);
    if (mine !== asked) return;
    const e = errorOf(r);
    clear(said, e ? note(e, "bad") : null);
    if (e) return clear(list);
    const items = (r.data.items ?? []) as any[];
    clear(at, nyTime(r.data.at));
    if (!items.length) return clear(list, h("li", { class: "dim" }, "Nothing yet."));
    draw(items);
    const p = await get(`/api/alpaca/quotes?symbols=${encodeURIComponent(items.map((i) => i.symbol).join(","))}`);
    if (mine !== asked || errorOf(p)) return;
    draw(items, new Map(((p.data.quotes ?? []) as any[]).map((q) => [q.symbol, q])));
  }
  const el = h("div", { class: "nlookup" }, h("div", { class: "nlook-bar", role: "group", "aria-label": "Over the last" }, ...buttons, at), said, list);
  return { el, show: () => void show() };
}

function pick(label: string, options: [string, string][]): HTMLSelectElement {
  return h("select", { "aria-label": label }, ...options.map(([v, words]) => h("option", { value: v }, words))) as HTMLSelectElement;
}

export interface Search {
  el: HTMLElement;
  /** Looks for one ticker's articles since so many days ago. */
  about(symbol: string, days: number): void;
}

/** The archive, back to 2000. `row` draws an article and opens it. */
export function searchPage(row: (i: any) => HTMLElement): Search {
  let asked = 0;
  let next: string | null = null;
  let query = "";
  const symbol = h("input", { type: "text", class: "nlook-sym", "aria-label": "Ticker", placeholder: "Ticker", maxlength: "10", autocapitalize: "characters", autocomplete: "off", spellcheck: "false" }) as HTMLInputElement;
  const words = h("input", { type: "search", class: "nlook-words", "aria-label": "Words", placeholder: "Words, or a \"phrase\"", maxlength: "200", autocomplete: "off" }) as HTMLInputElement;
  const kind = pick("Type", [["", "All types"], ["news", "News"], ["press_release", "Press releases"], ["legal", "Legal"]]);
  const tone = pick("Tone of the headline", [["", "Any tone"], ["positive", "Positive"], ["neutral", "Neutral"], ["negative", "Negative"]]);
  const from = h("input", { type: "date", "aria-label": "From", min: "2000-01-01" }) as HTMLInputElement;
  const to = h("input", { type: "date", "aria-label": "To", min: "2000-01-01" }) as HTMLInputElement;
  const go = h("button", { type: "submit", class: "mini" }, "SEARCH") as HTMLButtonElement;
  const said = h("div", { "aria-live": "polite" });
  const list = h("ul", { class: "news" });
  const more = h("button", { type: "button", class: "mini", "data-more": "" }, "MORE") as HTMLButtonElement;
  more.hidden = true;
  const form = h("form", { class: "nlook-bar", role: "search", "aria-label": "The news archive" }, symbol, words, kind, tone, h("span", { class: "nlook-days" }, from, "–", to), go) as HTMLFormElement;

  const read = async (cursor: string | null) => {
    const mine = ++asked;
    go.disabled = more.disabled = true;
    if (!cursor) clear(said, note("Searching…", "info"));
    const r = await get(`/api/news/archive?${query}${cursor ? `${query ? "&" : ""}cursor=${encodeURIComponent(cursor)}` : ""}`);
    if (mine !== asked) return;
    go.disabled = more.disabled = false;
    const e = errorOf(r);
    clear(said, e ? note(e, "bad") : null);
    if (e) return;
    const items = (r.data.items ?? []) as any[];
    if (!cursor) clear(list, items.length ? null : h("li", { class: "dim" }, "No articles found."));
    list.append(...items.map(row));
    next = r.data.next ?? null;
    more.hidden = !next;
  };
  const search = () => {
    const q = new URLSearchParams();
    const all: [string, string][] = [["symbol", symbol.value.trim().toUpperCase()], ["words", words.value.trim()], ["kind", kind.value], ["tone", tone.value], ["from", from.value], ["to", to.value]];
    for (const [k, v] of all) if (v) q.set(k, v);
    query = q.toString();
    clear(list);
    more.hidden = true;
    void read(null);
  };
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    search();
  });
  more.addEventListener("click", () => next && void read(next));
  const el = h("div", { class: "nlookup" }, form, said, list, more);
  return {
    el,
    about: (s, days) => {
      form.reset();
      symbol.value = s;
      from.value = dateOf(nyWall(Date.now()) - days * 86_400);
      search();
    },
  };
}
