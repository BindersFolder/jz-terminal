import { errorOf, getWithin, post, READ_MS } from "../api";
import { chartView, alpacaStatus, moomooStatus, schwabStatus, webullStatus, type ChartView, type PriceMark } from "../chart";
import { oldMark, oldWords, priceTime, STANDS_S } from "../chartdata";
import { clock } from "../fmt";
import { askjAbout, askjButton, canWatch, inplayNow, onList, readInplay, smallUsd, takeOffList, tookCost, type InplayView, type ListCost, type Listed } from "../inplay";
import { identity, pnlResult, tone, type Acct } from "../money";
import { linkOk, newsTime, readsOf, releaseMark } from "../news";
import { LEAVE } from "../orderreq";
import { bookTable, tapeTable, type BookLevel } from "../panels/level2";
import { phoneMode } from "../phone/mode";
import { fromTop } from "../scanner/fromtop";
import { workingState } from "../ticketclear";
import { getServerPhase } from "../tradinghours";
import { addAbout, addButton } from "../picks";
import { stockAt } from "../stockmenu";
import { clear, fold, h, hint, num, type Child } from "../ui";
import { lastText } from "../watchrow";
import { params, setParams, symbolParam } from "../windows";

/** As often as the Level 2 panel asks for its book. */
const LOOK_MS = 2500;
/** A book or a last trade older than this says its age. */
const OLD_S = 5;
/** An account read longer ago than this says when. */
const HELD_S = 60;
/** Auto-coach reads again after this at the earliest. */
const COACH_REST_MS = 25_000;
const QUICK = ["SPY", "QQQ", "NVDA"];

interface Position {
  broker: string;
  mode: "PAPER" | "LIVE";
  account: string | null;
  shares: number | null;
  average: number | null;
  read_at: string | null;
  stop: number | null;
  target: number | null;
  /** Why the stop would not sell now. */
  stop_why: string | null;
  /** Null when they were not read. */
  orders: { side: string; shares: number | null; kind: string | null; limit: number | null; stop: number | null; state: string | null }[] | null;
}

interface Word {
  at: string;
  text: string;
  about: "added" | "news" | "read";
}

interface StockView {
  symbol: string;
  name: string | null;
  listed: boolean;
  state: string;
  price: number | null;
  change_pct: number | null;
  price_at: string | null;
  book: { at: string | null; age_s: number | null; bids: BookLevel[]; asks: BookLevel[]; line: string | null } | null;
  book_why: string | null;
  tape: { at: string | null; age_s: number | null; trades: { at: string; price: number | null; size: number | null; side: string | null }[]; line: string | null } | null;
  tape_why: string | null;
  yours: Position[];
  accounts: { name: string; read_at: string | null; why: string | null }[];
  yours_why: string | null;
  news: { id: number; at: string; source: string; headline: string; screen_only: boolean; link: string | null; release?: boolean }[];
  words: Word[];
}

const known = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);
const figure = (v: number) => (v < 1000 ? lastText(v) : v.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 }));
const priceText = (v: number | null) => (known(v) ? figure(v) : "–");
const pctText = (v: number | null) => (known(v) ? `${v > 0 ? "+" : ""}${v.toFixed(Math.abs(v) < 10 ? 1 : 0)}%` : "");
const pctOf = (v: number | null) => h("span", { class: `ip-pct ${known(v) ? tone(v) : ""}` }, pctText(v));
const usd = (v: number) => `$${figure(v)}`;
const wallClock = (iso: string) => new Date(iso).toLocaleTimeString("en-US", { timeZone: "America/New_York", hour12: false });
const halted = (state: string | undefined) => /^halted/i.test(state ?? "");
const hourOf = (iso: string) => clock(iso).replace(/ [ap]m$/, "");
/** "old 2 min", or outside regular hours its time, for a price that stands too long: the rule of every price here. */
function priceAge(at: string | null | undefined): string | null {
  const age = at ? (Date.now() - Date.parse(at)) / 1000 : null;
  return oldMark(age, 0, getServerPhase(), STANDS_S) ?? priceTime(age, getServerPhase(), STANDS_S);
}
/** "You held 40 on paper at 10:06" on a card's one line: "40 on paper, 10:06". */
const shortState = (s: string) => s.replace(/^You h[eo]ld (\S+) on paper/, "$1 on paper").replace(/ at (.+)$/, ", $1");

/** Draws only when what it shows changed, so a button in it stays the same button. */
function draw(el: HTMLElement, key: unknown, make: () => Child[]): void {
  const k = JSON.stringify(key);
  if (el.dataset.key === k) return;
  el.dataset.key = k;
  clear(el, ...make());
}

export function inplayPage(root: HTMLElement): void {
  const phone = phoneMode();
  let looked = symbolParam(params().get("symbol"));
  let picked = looked ?? "";
  /** The address may name a stock of the list: then it is that one, not one looked at beside it. */
  let named = Boolean(looked);
  let stock: StockView | null = null;
  let heardAt = 0;
  let trouble: string | null = null;
  /** The accounts opened by a tap, where there are many. */
  const opened = new Set<string>();
  let turn = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let gone = false;

  // ---- The head
  const box = h("input", { type: "text", class: "ip-look", placeholder: "Look at another stock", "aria-label": "Look at another stock", maxlength: "12", autocomplete: "off", autocapitalize: "characters", spellcheck: "false" }) as HTMLInputElement;
  const lookSays = h("span", { class: "warn", role: "status" });
  const look = h("form", {
    onsubmit: (e: Event) => {
      e.preventDefault();
      const s = symbolParam(box.value);
      box.classList.toggle("need", !s);
      lookSays.textContent = s ? "" : "Not a stock symbol";
      if (!s) return;
      box.value = "";
      box.blur();
      pick(s);
    },
  }, box, lookSays);
  const quick = h("div", { class: "ip-quick" });
  const coach = h("input", { type: "checkbox" }) as HTMLInputElement;
  coach.addEventListener("change", () => void readFigures());
  const menu = fold(
    [
      quick,
      h("label", { class: "ip-coach" }, coach, " Auto-coach"),
      h("span", { class: "dim" }, "at most about 7¢ an hour (estimate)"),
      hint("Reads the stock on this page by itself when its book or tape does something odd, 25 seconds apart at least, while this page is open. It is off each time the page opens.", "auto-coach"),
    ],
    "In play",
    () => (coach.checked ? "Auto-coach on" : null),
  );
  menu.el.querySelector("button")!.addEventListener("click", () => void readFigures());
  const head = h("div", { class: "ip-head" }, h("h1", {}, "In play"), look, menu.el);

  // ---- Left: the list
  const cards = h("div", { class: "ip-cards", role: "list" });
  const costEl = h("div", { class: "ip-cost" });
  const left = h("div", { class: "ip-left" }, cards, costEl);

  // ---- Middle: the chart, the book and the tape
  const watch = askjButton("", "line");
  const add = addButton("", "line");
  const symEl = h("strong", { class: "ip-sym" });
  const haltEl = h("span", { class: "ip-halt warn" });
  const nameEl = h("span", { class: "ip-name" });
  const about = h("div", { class: "ip-about" }, haltEl, nameEl, h("span", { class: "ip-when" }));
  const lastEl = h("span", { class: "ip-last" });
  const trade = h("a", { class: "button", "data-nav": "1" }, "Trade ›") as HTMLAnchorElement;
  const chartHost = h("div", { class: "ip-chart" });
  const title = h("div", { class: "ip-title" }, symEl, add, watch, about, lastEl, trade);
  const figures = h("div", { class: "ip-figures" }, h("span", { class: "dim" }, "Reading…"));
  const figs = fold([figures], "Figures", undefined, () => "Figures");
  figs.el.querySelector("button")!.addEventListener("click", () => void readFigures());

  const book = half("Level 2", figs.el);
  const tape = half("Tape");
  const more = h("button", { type: "button", class: "ip-more", "aria-expanded": "false" }, "Full Level 2 and tape");
  const two = h("div", { class: "ip-two" }, book.el, tape.el);
  if (phone) {
    two.classList.add("is-short");
    more.addEventListener("click", () => more.setAttribute("aria-expanded", String(!two.classList.toggle("is-short"))));
  }
  const chartCard = h("section", { class: "ip-card ip-main" }, title, phone ? null : chartHost);
  const middle = h("div", { class: "ip-middle" }, chartCard, two, phone ? more : null);

  // ---- Right: what is held, and the news
  const accountList = h("div", { class: "ip-accounts" });
  const accounts = fold([accountList], "Accounts", undefined, () => accountWords(mine()));
  const yoursList = h("div", {});
  const yours = h("section", { class: "ip-card ip-yours" }, h("div", { class: "ip-card-head" }, h("h2", {}, "Yours"), accounts.el), yoursList);
  const readBtn = h("button", { type: "button", onclick: () => void readIt() }, "Read it") as HTMLButtonElement;
  const readSays = h("span", { class: "ip-says", role: "status" });
  const newsList = h("div", { class: "ip-news-list" });
  const news = h("section", { class: "ip-card ip-news" }, h("div", { class: "ip-card-head" }, h("h2", {}, "News"), readSays, readBtn), newsList);
  const right = h("div", { class: "ip-right" }, yours, news);

  const none = h("p", { class: "ip-card ip-none" }, "Nothing in play. Tap AskJ beside a stock in the scanner or on Trade.");
  const grid = h("div", { class: "ip-grid" }, left, middle, right, none);
  const page = h("div", { class: "ip-page" }, head, grid);
  clear(root, page);
  fromTop(page, grid, "--ip-top");

  /** The answer about the picked stock. */
  function mine() {
    return stock?.symbol === picked ? stock : null;
  }

  function half(name: string, ...tools: HTMLElement[]) {
    const age = h("span", { class: "ip-age" });
    const table = h("div", { class: "ip-table" });
    const line = h("p", { class: "ip-line" });
    return { el: h("section", { class: "ip-card ip-half" }, h("div", { class: "ip-card-head" }, h("h2", {}, name), age, ...tools), table, line), age, table, line };
  }

  // ---- The chart
  let chart: ChartView | null = null;
  let chartOf = "";
  async function drawChart() {
    if (phone || !picked || chartOf === picked) return;
    chartOf = picked;
    if (!chart) {
      const [schwab, webull, moomoo, alpaca] = await Promise.all([schwabStatus(), webullStatus(), moomooStatus(), alpacaStatus()]);
      if (gone || chart || !picked) return;
      chart = chartView({ schwab, webull, moomoo, alpaca, avoidIbkr: true, state: { size: "1m", range: "1D", inds: ["volume", "vwap", "sessions"], ext: true } });
      // Nothing on this page changes an order: the lines are drawn without hands.
      chart.setSuppressStaticQuasiLines?.(true);
      clear(chartHost, chart.el);
    }
    drawMarks();
    await chart.show(picked);
  }

  /** With nothing to show its live connection closes too. */
  function closeChart() {
    chart?.dispose();
    chart = null;
    chartOf = "";
  }

  function drawMarks() {
    const all = mine()?.yours ?? [];
    const marks: PriceMark[] = all.flatMap((p, i) => {
      const whose = `${p.mode}${all.length > 1 ? ` ${p.broker}` : ""}`;
      const at = (key: string, price: number | null, words: string, kind: PriceMark["kind"]): PriceMark[] => (known(price) ? [{ key: `ip-${key}-${i}`, price, words: `${words} · ${whose}`, kind }] : []);
      return [
        ...at("in", known(p.shares) && p.shares !== 0 ? p.average : null, "You bought", "sent"),
        ...at("stop", p.stop, "Stop", "stop-loss"),
        ...at("target", p.target, "Target", "take-profit"),
      ];
    });
    chart?.setMarks(marks);
  }

  // ---- Reading
  /** Another stock: nothing of the last one stays. */
  function pick(symbol: string, byList = false) {
    if (!byList) looked = inplayNow().symbols.includes(symbol) ? null : symbol;
    if (symbol === picked) return;
    picked = symbol;
    stock = null;
    trouble = null;
    says(null);
    delete figures.dataset.key;
    clear(figures, h("span", { class: "dim" }, "Reading…"));
    setParams({ symbol: symbol || null });
    paint();
    void ask();
  }

  /** The list and the stock, then again after a rest. Out of sight nothing is asked. */
  async function ask() {
    clearTimeout(timer);
    const now = ++turn;
    if (gone || document.hidden) return;
    const symbol = picked;
    if (symbol && (figs.el.classList.contains("more") || coach.checked)) void readFigures();
    const [r] = await Promise.all([symbol ? getWithin<StockView>(`/api/inplay/stock?symbol=${encodeURIComponent(symbol)}`, READ_MS) : null, readInplay()]);
    if (gone || now !== turn) return;
    if (r) {
      trouble = errorOf(r);
      if (!trouble) {
        stock = r.data;
        heardAt = Date.now();
      }
    }
    paint();
    timer = setTimeout(() => void ask(), LOOK_MS);
  }

  const shown = () => void (!document.hidden && ask());

  function says(words: string | null, warn = false) {
    readSays.textContent = readSays.title = words ?? "";
    readSays.classList.toggle("warn", warn);
  }

  async function readIt() {
    readBtn.disabled = true;
    says("Reading…");
    await reading();
    readBtn.disabled = false;
  }

  /** One reading of the picked stock. The program keeps it with the stock. */
  async function reading() {
    const symbol = picked;
    const r = await post<{ word: Word; cost: ListCost }>("/api/inplay/read", { symbol });
    if (gone) return;
    const err = errorOf(r);
    if (symbol === picked) says(err, true);
    if (err || !r.data?.word) return;
    if (stock?.symbol === symbol) stock = { ...stock, words: [r.data.word, ...stock.words] };
    tookCost(r.data.cost);
    void ask();
  }

  // ---- The raw figures, and the coach that goes by them: asked for only while one of them is on
  let coachedAt = 0;
  let coachedFor = "";
  /** The stock whose figures are on their way: one read at a time. */
  let figuring = "";
  async function readFigures() {
    if (gone || document.hidden || !(figs.el.classList.contains("more") || menu.el.classList.contains("more") || coach.checked)) return;
    const symbol = picked || QUICK[0];
    if (figuring === symbol) return;
    figuring = symbol;
    const r = await getWithin<any>(`/api/askj/telemetry?symbol=${encodeURIComponent(symbol)}`, READ_MS);
    if (figuring === symbol) figuring = "";
    if (gone || symbol !== (picked || QUICK[0])) return;
    const err = errorOf(r);
    if (err) return clear(figures, h("span", { class: "warn" }, err));
    const odd = [...(r.data?.hod_alerts ?? []), ...(r.data?.recent_replays ?? []).slice(0, 4)].map((x: any) => String(x?.symbol ?? ""));
    const names = [...new Set([...QUICK, ...odd])].filter(canWatch).slice(0, 10);
    draw(quick, names, () => names.map((s) => h("button", { type: "button", class: "mini", onclick: () => (menu.close(), pick(s)) }, s)));
    const m = r.data?.microstructure ?? {};
    draw(figures, m, () => figureRows(m));
    if (!coach.checked || !picked || !m.state || m.state === "QUIET") return;
    const what = `${symbol} ${m.state}`;
    if (Date.now() - coachedAt < COACH_REST_MS || (what === coachedFor && !m.anomalies?.length)) return;
    coachedAt = Date.now();
    coachedFor = what;
    await reading();
  }

  // ---- Drawing
  function paintCost(c: ListCost) {
    draw(costEl, c, () => [
      h("div", {}, `This list today: ${smallUsd(c.list_usd)}`),
      h("div", {}, `AskJ in all: ${known(c.askj_usd) ? `$${c.askj_usd.toFixed(2)}` : "not known"}${known(c.limit_usd) ? ` of $${c.limit_usd.toFixed(2)}` : ""}`),
      c.words_off ? h("div", {}, c.words_off) : null,
    ]);
  }

  function card(x: Listed): HTMLElement {
    const el = h(
      "div",
      { class: `ip-item${x.symbol === picked ? " on" : ""}`, role: "listitem" },
      h(
        "button",
        { type: "button", class: "ip-pick", "aria-current": x.symbol === picked ? "true" : null, onclick: () => pick(x.symbol) },
        h("b", {}, x.symbol),
        h("b", { class: "ip-px" }, priceText(x.price)),
        pctOf(x.change_pct),
        h("span", { class: "ip-when" }),
        h("span", { class: `ip-state ${halted(x.state) ? "warn" : "dim"}`, title: x.state }, shortState(x.state)),
      ),
      h("button", { type: "button", class: "ip-off", "aria-label": `Take ${x.symbol} off the list`, title: "Take off", onclick: () => void takeOff(x.symbol) }, "×"),
    );
    return stockAt(el, x.symbol, x.price);
  }

  async function takeOff(symbol: string) {
    const no = await takeOffList(symbol);
    if (no && "why" in no) clear(costEl, h("div", { class: "warn" }, no.why)), delete costEl.dataset.key;
  }

  let prices: (string | null)[] = [];
  function paintList() {
    const { view, symbols, err } = inplayNow();
    // A list that changed in another window has its symbols at once and the rest with the next read.
    const rows = symbols.map((s) => (view as InplayView | null)?.list.find((x) => x.symbol === s) ?? { symbol: s, name: null, added_at: null, price: null, change_pct: null, price_at: null, state: "" });
    // The time of a price alone draws no card anew: its age is painted by itself.
    prices = rows.map((x) => x.price_at);
    draw(cards, [rows.map((x) => ({ ...x, price_at: null })), picked], () => rows.map(card));
    if (view) paintCost(view.cost);
    else if (err) draw(costEl, err, () => [h("div", { class: "warn" }, err)]);
    return Boolean(view) && !symbols.length;
  }

  function paint() {
    const { symbols, view } = inplayNow();
    if (named && view) {
      named = false;
      if (looked && symbols.includes(looked)) looked = null;
    }
    // One taken off the list stays, as one looked at beside it, while the list has others.
    if (!looked && picked && symbols.length && !symbols.includes(picked)) looked = picked;
    if (!looked && !symbols.includes(picked) && (view || symbols.length)) {
      const next = symbols[0] ?? "";
      if (next !== picked) return pick(next, true);
    }
    const empty = paintList();
    none.hidden = !(empty && !picked);
    middle.hidden = right.hidden = !picked;
    grid.classList.toggle("is-none", !none.hidden);
    if (!picked) return closeChart();
    const s = mine();
    const last = lastOf(s);
    symEl.textContent = picked;
    if (watch.dataset.askj !== picked) askjAbout(watch, picked), addAbout(add, picked), stockAt(chartHost, picked);
    haltEl.textContent = s && halted(s.state) ? s.state : "";
    nameEl.classList.toggle("warn", trouble !== null);
    nameEl.textContent = trouble ?? s?.name ?? "";
    nameEl.title = nameEl.textContent;
    draw(lastEl, [last.price, s?.change_pct], () => [h("b", {}, priceText(last.price)), " ", pctOf(s?.change_pct ?? null)]);
    trade.href = `/?symbol=${encodeURIComponent(picked)}`;
    paintHalf(book, s, s?.book ?? null, s?.book_why ?? null, () => bookTable(s!.book!.bids, s!.book!.asks));
    paintHalf(tape, s, s?.tape ?? null, s?.tape_why ?? null, () => tapeTable(s!.tape!.trades.map((t) => ({ ...t, time: wallClock(t.at) }))));
    if (phone && s?.tape && !s.tape.line && s.tape.trades[0]) tape.line.textContent = `Last trade ${priceText(s.tape.trades[0].price)} at ${clock(s.tape.trades[0].at)}`;
    paintAges();
    paintNews(s);
    drawMarks();
    void drawChart();
  }

  function paintHalf(part: ReturnType<typeof half>, s: StockView | null, data: StockView["book"] | StockView["tape"], why: string | null, table: () => HTMLElement) {
    draw(part.table, data ? { ...data, age_s: 0 } : [s === null, why], () => [data ? table() : h("p", { class: "dim" }, s ? (why ?? "Nothing came") : trouble ? "" : "Reading…")]);
    part.line.textContent = data?.line ?? "";
  }

  /** The last price known: where no source gives one now, the newest trade of the tape. */
  function lastOf(s: StockView | null) {
    if (!s || known(s.price)) return { price: s?.price ?? null, at: s?.price_at ?? null };
    return { price: s.tape?.trades[0]?.price ?? null, at: s.tape?.trades[0]?.at ?? null };
  }

  /** An old price is dim and has its age beside it. */
  function markOld(el: Element, at: string | null) {
    const old = priceAge(at);
    el.classList.toggle("ip-past", old !== null);
    el.querySelector(".ip-when")!.textContent = old;
  }

  /** Between two answers too: one that stopped coming grows old in sight. */
  function paintAges() {
    const s = mine();
    [...cards.children].forEach((el, i) => markOld(el, prices[i] ?? null));
    markOld(title, lastOf(s).at);
    paintYours(s);
    const since = (Date.now() - heardAt) / 1000;
    const say = (el: HTMLElement, age: number | null | undefined, words: (a: number) => string) => {
      const now = known(age) ? age + since : null;
      el.textContent = now !== null && now > OLD_S ? words(now) : "";
    };
    say(book.age, s?.book?.age_s, oldWords);
    say(tape.age, s?.tape?.age_s, (a) => `last trade ${oldWords(a).replace("old ", "")} ago`);
    book.el.classList.toggle("ip-old", book.age.textContent !== "");
  }

  /** When the accounts were read, or that not all were: "4 accounts as of 10:06". */
  function accountWords(s: StockView | null): string {
    const all = s?.accounts ?? [];
    const read = all.flatMap((a) => a.read_at ?? []).sort();
    if (s?.yours_why) return "Not all was read";
    if (!read.length) return "No account read yet";
    return `${read.length < all.length ? `${read.length} of ${all.length} read,` : `${all.length} account${all.length === 1 ? "" : "s"} as of`} ${hourOf(read[0])}`;
  }

  function paintYours(s: StockView | null) {
    accounts.el.hidden = !s?.accounts.length;
    accounts.el.classList.toggle("ip-wrong", Boolean(s?.yours_why));
    draw(accountList, [s?.accounts, s?.yours_why], () => [
      ...(s?.accounts ?? []).map((a) => h("div", {}, a.name, h("span", { class: "dim" }, a.why ? `: ${a.why}` : a.read_at ? ` as of ${hourOf(a.read_at)}` : ""))),
      s?.yours_why ? h("p", { class: "warn" }, s.yours_why) : null,
    ]);
    const last = lastOf(s);
    const old = priceAge(last.at) ? hourOf(last.at!) : null;
    // The hour of a read stands beside what it says once that may have changed.
    const rows = (s?.yours ?? []).map((p) => ({ ...p, read_at: p.read_at && Date.now() - Date.parse(p.read_at) > HELD_S * 1000 ? hourOf(p.read_at) : null }));
    const read = s?.accounts.filter((a) => a.read_at).length ?? 0;
    const none = !s ? (trouble ? "Not read" : "Reading…") : !s.accounts.length ? "No broker account yet" : !read ? "Not read yet" : read < s.accounts.length ? "None in the accounts read" : "You hold none";
    draw(yoursList, [rows, last.price, old, none, [...opened]], () => (rows.length ? rows.map((p, i) => position(p, last.price, old, rows.length > 2, i)) : [h("p", { class: "dim" }, none)]));
  }

  /** `old`: the time of a price that is old. `many`: the account's rows open by a tap. */
  function position(p: Position, price: number | null, old: string | null, many: boolean, i: number): HTMLElement {
    const whose = identity({ broker: p.broker, label: p.account ?? "", mode: p.mode.toLowerCase(), live: p.mode === "LIVE" } as Acct);
    const key = `${p.mode} ${p.broker} ${p.account}`;
    const open = !many || opened.has(key);
    const tap = () => {
      if (!opened.delete(key)) opened.add(key);
      paintYours(mine());
      yoursList.querySelectorAll<HTMLElement>(".ip-whose")[i]?.focus();
    };
    const holds = known(p.shares) && p.shares !== 0;
    const pnl = holds && known(p.average) && known(price) ? (price - p.average) * p.shares! : null;
    const row = (name: string, v: number | null) => (known(v) ? h("div", { class: "ip-row" }, h("span", { class: "dim" }, name), h("b", {}, usd(v))) : null);
    return h(
      "div",
      { class: "ip-pos" },
      h("div", { class: "ip-card-head" }, many ? h("button", { type: "button", class: "ip-whose", "aria-expanded": String(open), onclick: tap }, whose, open ? " ▴" : " ▾") : whose, p.read_at ? h("span", { class: "dim" }, `as of ${p.read_at}`) : null),
      h(
        "div",
        { class: "ip-row ip-held" },
        h("b", {}, !known(p.shares) ? "Shares not known" : holds ? `${p.shares.toLocaleString("en-US")} share${p.shares === 1 ? "" : "s"}` : "None held"),
        pnl === null ? null : num(pnlResult({ dollars: pnl, pct: null } as any), `The price ${old ? `of ${old}` : "shown here"} less your average price, times the shares`, old ? "dim" : tone(pnl)),
      ),
      p.stop_why ? h("p", { class: "warn" }, p.stop_why) : null,
      ...(open
        ? [
            holds ? row("Bought at", p.average) : null,
            row("Stop", p.stop),
            row("Target", p.target),
            ...(p.orders?.map((o) => h("div", { class: "ip-order" }, h("span", { class: "dim" }, workingState(o.state || "working")), " ", orderWords(o))) ?? [h("div", { class: "ip-order dim" }, "Orders not read")]),
          ]
        : []),
    );
  }

  function headline(n: StockView["news"][number]): HTMLElement {
    const story = linkOk(n.link) ? { href: n.link, target: "_blank", rel: "noopener noreferrer" } : readsOf(n) ? { href: newsOf(), "data-nav": "1" } : null;
    return h("div", { class: "ip-headline" }, h("p", {}, story ? h("a", story, n.headline) : n.headline), h("small", {}, n.release ? releaseMark() : null, newsTime(n.at, n.source), ` · ${n.source}${n.screen_only ? " · not read by AskJ" : ""}`));
  }

  const newsOf = () => `/news?symbol=${encodeURIComponent(picked)}`;

  function paintNews(s: StockView | null) {
    const rows = [
      ...(s?.words ?? []).map((w) => ({ at: w.at, el: () => h("p", { class: "ip-word" }, w.text, h("small", {}, " AskJ, ", newsTime(w.at, null))) })),
      ...(s?.news ?? []).map((n) => ({ at: n.at, el: () => headline(n) })),
    ].sort((a, b) => Date.parse(b.at) - Date.parse(a.at));
    draw(newsList, [s === null, trouble !== null, s?.news, s?.words], () =>
      rows.length ? [...rows.map((r) => r.el()), s?.news.length ? h("a", { class: "ip-all", href: newsOf(), "data-nav": "1" }, "All its news ›") : null] : [h("p", { class: "dim" }, s ? "No news of it yet" : trouble ? "Not read" : "Reading…")],
    );
  }

  // ---- Its life
  const off = onList(() => !gone && paint());
  const tick = setInterval(paintAges, 1000);
  document.addEventListener("visibilitychange", shown);
  window.addEventListener(
    LEAVE,
    () => {
      gone = true;
      off();
      clearInterval(tick);
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", shown);
      chart?.dispose();
    },
    { once: true },
  );
  paint();
  void ask();
}

/** "Buy 20 at $10.95", "Sell 40, stop $10.50". */
export function orderWords(o: NonNullable<Position["orders"]>[number]): string {
  const side = o.side.charAt(0).toUpperCase() + o.side.slice(1).toLowerCase();
  const stop = known(o.stop) ? `, stop ${usd(o.stop)}` : "";
  const at = known(o.limit) ? ` at ${usd(o.limit)}` : stop ? "" : o.kind ? `, ${o.kind.toLowerCase()}` : "";
  return `${side} ${known(o.shares) ? o.shares.toLocaleString("en-US") : "?"}${at}${stop}`;
}

/** The book's lean, -1 all sellers to 1 all buyers. */
function lean(name: string, v: unknown): HTMLElement {
  const n = known(v) ? Math.max(-1, Math.min(1, v)) : null;
  const cls = n === null ? "dim" : n > 0.15 ? "up" : n < -0.15 ? "down" : "";
  return h(
    "div",
    { class: "askj-obi-row" },
    h("span", { class: "dim" }, name),
    h("div", { class: "askj-obi-track" }, h("div", { class: `askj-obi-fill ${cls}`, style: `width:${n === null ? 50 : Math.round(((n + 1) / 2) * 100)}%` }), h("div", { class: "askj-obi-mid" })),
    h("span", { class: `askj-obi-val ${cls}` }, n === null ? "–" : `${n >= 0 ? "+" : ""}${n.toFixed(2)}`),
  );
}

/** The raw figures of the book and the tape, worked out by the program. */
export function figureRows(m: any): Child[] {
  const tape = m.tape ?? {};
  const at = (v: unknown, digits: number, after = "") => (known(v) ? `${v.toFixed(digits)}${after}` : "–");
  const row = (name: string, value: Child, cls = "") => h("div", { class: "ip-row" }, h("span", { class: "dim" }, name), h("span", { class: cls }, value));
  return [
    row("State", String(m.state ?? "QUIET").toLowerCase().replace(/_/g, " ")),
    row("Spread", at(m.spread_bps, 1, " bps")),
    row("Micro price", at(m.micro_price, 3)),
    row("VWAP", [at(m.vwap, 2), known(m.dist_vwap_pct) ? ` (${m.dist_vwap_pct >= 0 ? "+" : ""}${m.dist_vwap_pct}%)` : ""]),
    lean("Lean 1", m.obi_1),
    lean("Lean 5", m.obi_5),
    lean("Lean 10", m.obi_10),
    row("Delta, 15 seconds", known(tape.delta_15s) ? Math.round(tape.delta_15s).toLocaleString("en-US") : "–", known(tape.delta_15s) ? tone(tape.delta_15s) : ""),
    row("Delta, all day", String(tape.cvd_trend ?? "–").replace(/_/g, " ")),
    row("Prints a second", String(tape.prints_per_s_15s ?? "–")),
    ...(m.anomalies ?? []).map((a: any) => h("p", {}, String(a?.note || a?.kind || a))),
    h("p", { class: "dim" }, [m.schwab_stream_connected ? "Schwab live" : "Schwab not live", m.book_src ? `, ${m.book_src}` : ""]),
  ];
}
