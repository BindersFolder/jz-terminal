import { getWithin, errorOf } from "../api";
import { h, clear, num, panel, note, hint } from "../ui";
import { dayWords, nyClock, nyParts, quoteWords } from "../chartdata";
import { linkControl, linkParam, params, setParams, setTitle, symbolParam } from "../windows";
import { ibkrTicketHref, ibkrRow } from "../optionticket";

const READ_WAIT_MS = 15_000;

export const CHAIN_MS = { open: 5000, closed: 60_000 };
export const STRIKES = [8, 12, 20, 30];
const STRIKES_KEY = "options.strikes";
const GREEKS_KEY = "options.greeks";
const SYMBOL_KEY = "options.symbol";

export interface Contract {
  symbol: string;
  root?: string | null;
  non_standard?: boolean | null;
  settlement?: string | null;
  expiration_type?: string | null;
  description?: string | null;
  bid?: number | null;
  ask?: number | null;
  last?: number | null;
  mark?: number | null;
  bid_size?: number | null;
  ask_size?: number | null;
  volume?: number | null;
  open_interest?: number | null;
  iv?: number | null;
  delta?: number | null;
  gamma?: number | null;
  theta?: number | null;
  vega?: number | null;
  rho?: number | null;
  in_the_money?: boolean | null;
  strike: number;
  expiration?: string | null;
  days?: number | null;
  multiplier?: number | null;
  theo?: number | null;
  time_value?: number | null;
  intrinsic?: number | null;
  quote_time?: number | null;
}

export function ticketHref(c: Contract): string {
  return `/schwab-ticket?symbol=${encodeURIComponent(c.symbol)}&option=1`;
}

export function openTicket(c: Contract, where: HTMLElement): void {
  clear(where, h("a", { class: "button real", "data-nav": "1", href: ticketHref(c) }, `SCHWAB ticket for ${c.symbol.replace(/\s+/g, " ")}`));
}

type Col = { key: keyof Contract; head: string; fmt: (v: number) => string; greek?: boolean };
const p2 = (v: number) => v.toFixed(2);
const int = (v: number) => Math.round(v).toLocaleString("en-US");
export const COLS: Col[] = [
  { key: "bid", head: "BID", fmt: p2 },
  { key: "ask", head: "ASK", fmt: p2 },
  { key: "last", head: "LAST", fmt: p2 },
  { key: "volume", head: "VOL", fmt: int },
  { key: "open_interest", head: "OI", fmt: int },
  { key: "iv", head: "IV", fmt: (v) => v.toFixed(1) },
  { key: "delta", head: "Δ", fmt: p2 },
  { key: "gamma", head: "Γ", fmt: (v) => v.toFixed(3), greek: true },
  { key: "theta", head: "Θ", fmt: p2, greek: true },
  { key: "vega", head: "V", fmt: p2, greek: true },
  { key: "rho", head: "ρ", fmt: p2, greek: true },
];

function cell(c: Contract | null | undefined, col: Col): string {
  const v = c?.[col.key];
  return typeof v === "number" && Number.isFinite(v) ? col.fmt(v) : "—";
}

function stamp(ms: unknown, day?: string): string {
  if (typeof ms !== "number" || !Number.isFinite(ms)) return "—";
  const d = nyParts(new Date(ms)).date;
  return `${d !== (day ?? nyParts(new Date()).date) ? `${dayWords(d)} ` : ""}${nyClock(ms)}`;
}

function load<T>(key: string, ok: (v: unknown) => v is T, fallback: T): T {
  try {
    const v = JSON.parse(localStorage.getItem(key) ?? "null");
    return ok(v) ? v : fallback;
  } catch {
    return fallback;
  }
}
function save(key: string, v: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(v));
  } catch {
  }
}

/** Until a number is picked, as many strikes as the window shows without scrolling. */
function fitting(root: HTMLElement): number {
  if (root.clientWidth < 761) return 12;
  const rows = (window.innerHeight - root.getBoundingClientRect().top - 130) / 22;
  return STRIKES.filter((n) => n <= rows).pop() ?? STRIKES[0];
}

export async function optionsPage(root: HTMLElement) {
  const q = params();
  let symbol = symbolParam(q.get("symbol")) ?? load(SYMBOL_KEY, (v): v is string => typeof v === "string", "SPY").toUpperCase();
  let exp: string | null = /^\d{4}-\d{2}-\d{2}$/.test(q.get("exp") ?? "") ? q.get("exp") : null;
  let strikes = load(STRIKES_KEY, (v): v is number => STRIKES.includes(v as number), fitting(root));
  let greeks = load(GREEKS_KEY, (v): v is boolean => typeof v === "boolean", false);
  let side: "calls" | "puts" = q.get("side") === "puts" ? "puts" : "calls";
  const write = (c: Record<string, string | null>) => root.isConnected && setParams(c);
  setTitle(`${symbol} · Options`);
  let data: any = null;
  let picked: string | null = null;
  let token = 0;
  let timer: ReturnType<typeof setTimeout> | null = null;
  let lastGood: number | null = null;

  const symIn = h("input", { name: "symbol", value: symbol, autocomplete: "off", autocapitalize: "characters", maxlength: "12", "aria-label": "Underlying symbol" }) as HTMLInputElement;
  const form = h("form", { class: "search oc-sym" }, symIn, h("button", { type: "submit" }, "Show")) as HTMLFormElement;
  const expSel = h("select", { "aria-label": "Expiration" }) as HTMLSelectElement;
  const strikeSel = h("select", { "aria-label": "Strikes around the money" }, ...STRIKES.map((n) => h("option", { value: String(n), selected: n === strikes }, `${n} strikes`))) as HTMLSelectElement;
  const greekBtn = h("button", { type: "button", class: "mini", "aria-pressed": String(greeks) }, "GREEKS") as HTMLButtonElement;
  const sideBtns = (["calls", "puts"] as const).map((s) => h("button", { type: "button", "aria-pressed": String(s === side), onclick: () => pickSide(s) }, s.toUpperCase()) as HTMLButtonElement);
  const sideSeg = h("div", { class: "seg oc-side", role: "group", "aria-label": "Side shown" }, ...sideBtns);
  const head = h("div", { class: "oc-head small", "aria-live": "polite" });
  const card = h("div", { class: "oc-card" });
  const msg = h("div", {});
  const table = h("div", { class: "oc-wrap" });
  const box = h("div", { class: "oc", "data-side": side }, h("div", { class: "oc-strip" }, form, expSel, strikeSel, greekBtn, sideSeg), head, msg, card, table);
  clear(
    root,
    panel(
      "Option chain",
      box,
      hint(
        "Schwab option chain (calls left, puts right; shaded = ITM). Refreshes every 5 s during NY hours. Tap a contract for details.",
        "the option chain",
      ),
    ),
  );

  function pickSide(s: "calls" | "puts") {
    side = s;
    box.setAttribute("data-side", s);
    sideBtns.forEach((b, i) => b.setAttribute("aria-pressed", String((i === 0 ? "calls" : "puts") === s)));
    write({ side: s });
  }

  function toSymbol(s: string, mine: boolean) {
    symbol = s;
    symIn.value = s;
    exp = null;
    picked = null;
    clear(card);
    save(SYMBOL_KEY, s);
    write({ symbol: s, exp: null });
    setTitle(`${s} · Options`);
    if (mine) link.share(s);
    void read();
  }
  const link = linkControl({ initial: linkParam(q.get("link"), "none"), onSymbol: (s) => root.isConnected && toSymbol(s, false), onChange: (l) => write({ link: l === "none" ? null : l }) });
  box.querySelector(".oc-strip")?.append(link.dot);

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    const s = symIn.value.trim().toUpperCase();
    if (!/^[A-Z0-9.\-]{1,12}$/.test(s)) return clear(msg, note("A symbol: letters, digits, . or -", "bad"));
    toSymbol(s, true);
  });
  expSel.addEventListener("change", () => {
    exp = expSel.value || null;
    picked = null;
    clear(card);
    write({ exp });
    void read();
  });
  strikeSel.addEventListener("change", () => {
    strikes = Number(strikeSel.value);
    save(STRIKES_KEY, strikes);
    void read();
  });
  greekBtn.addEventListener("click", () => {
    greeks = !greeks;
    save(GREEKS_KEY, greeks);
    greekBtn.setAttribute("aria-pressed", String(greeks));
    draw();
  });

  async function read() {
    const mine = ++token;
    if (!data) clear(msg, note(`Reading ${symbol}'s chain from Schwab…`));
    const r = await getWithin(`/api/schwab/chain?symbol=${encodeURIComponent(symbol)}&strikes=${strikes}${exp ? `&exp=${exp}` : ""}`, READ_WAIT_MS);
    if (mine !== token) return;
    const err = errorOf(r) ?? r.data?.problem;
    if (err) {
      data = null;
      picked = null;
      clear(table);
      clear(head);
      clear(card);
      const passed = exp !== null && Array.isArray(r.data?.expirations) && !r.data.expirations.some((e: any) => e.date === exp);
      if (passed) {
        exp = null;
        write({ exp: null });
        return read();
      }
      clear(
        msg,
        h(
          "p",
          { class: "note bad" },
          String(err),
          r.data?.signed_out ? h("span", {}, " ", h("a", { href: "/setup", "data-nav": "1" }, "Setup")) : null,
          lastGood ? h("span", { class: "dim" }, ` Last good read ${stamp(lastGood, r.data?.session?.day)}.`) : null,
        ),
      );
      if (Array.isArray(r.data?.expirations)) fillExps(r.data.expirations);
      return schedule(r.data?.phase);
    }
    data = r.data;
    lastGood = typeof data.read_at === "string" ? Date.parse(data.read_at) : Date.now();
    exp = data.expiration;
    clear(msg);
    fillExps(data.expirations ?? []);
    draw();
    schedule(data.phase);
  }

  function fillExps(list: any[]) {
    clear(expSel, ...list.map((e) => h("option", { value: e.date, selected: e.date === exp }, `${e.date}${typeof e.days === "number" ? ` · ${e.days}d` : ""}${e.kind ? ` ${e.kind}` : ""}`)));
  }

  function schedule(phase?: string) {
    if (timer !== null) clearTimeout(timer);
    timer = setTimeout(
      () => {
        timer = null;
        if (!root.isConnected) return;
        if (document.hidden) return schedule(phase);
        void read();
      },
      phase === "regular" ? CHAIN_MS.open : CHAIN_MS.closed,
    );
  }

  function draw() {
    if (!data?.chain) return;
    const c = data.chain;
    const px: number | null = typeof c.underlying_price === "number" ? c.underlying_price : null;
    clear(
      head,
      h("b", {}, symbol),
      " ",
      num(`${px === null ? "—" : px.toFixed(2)}`, data.src),
      h("span", { class: "dim" }, ` bid ${typeof c.underlying_bid === "number" ? c.underlying_bid.toFixed(2) : "—"} ask ${typeof c.underlying_ask === "number" ? c.underlying_ask.toFixed(2) : "—"} · `),
      ((w) => num(w.text, data.src, w.warn ? "warn" : ""))(quoteWords({ realtime: c.delayed === false ? true : c.delayed === true ? false : null, age_s: data.age_s, quote_time: c.underlying_time }, data.phase ?? "closed", data.session)),
      h("span", { class: "dim" }, ` · ${data.expiration} · ${c.rows.length} of ${c.strikes_sent} strikes`),
    );
    const cols = COLS.filter((x) => greeks || !x.greek);
    const prices = ["last", "bid", "ask"];
    const putCols = [...cols.filter((x) => !prices.includes(x.key)).reverse(), ...prices.map((k) => cols.find((x) => x.key === k) as Col)];
    const lines: any[] = c.rows.flatMap((row: any) => {
      const co: Contract[] = row.call_others ?? [];
      const po: Contract[] = row.put_others ?? [];
      const extra = Array.from({ length: Math.max(co.length, po.length) }, (_, i) => ({ strike: row.strike, call: co[i] ?? null, put: po[i] ?? null, alt: co[i]?.root ?? po[i]?.root ?? "other" }));
      return [{ strike: row.strike, call: row.call, put: row.put, alt: null }, ...extra];
    });
    const atm = px === null ? -1 : lines.findIndex((r: any) => !r.alt && r.strike >= px);
    const sideCells = (k: Contract | null | undefined, list: Col[], cls: string, itm: boolean, label: string) =>
      list.map((col, i) =>
        h(
          "td",
          {
            class: `r ${cls}${itm ? " itm" : ""}`,
            ...(k ? { onclick: () => pick(k), ...(i === 0 ? { tabindex: "0", role: "button", "aria-label": label, onkeydown: (e: Event) => {
                    const key = (e as KeyboardEvent).key;
                    if (key === "Enter" || key === " ") pick(k);
                  } } : {}) } : {}),
          },
          cell(k, col),
        ),
      );
    clear(
      table,
      h(
        "table",
        { class: "dense oc-table" },
        h(
          "thead",
          {},
          h("tr", {}, h("th", { class: "oc-call oc-side-head", colspan: String(cols.length) }, "CALLS"), h("th", { class: "oc-k" }, ""), h("th", { class: "oc-put oc-side-head r", colspan: String(cols.length) }, "PUTS")),
          h("tr", {}, ...cols.map((x) => h("th", { class: "r oc-call" }, x.head)), h("th", { class: "oc-k" }, "STRIKE"), ...putCols.map((x) => h("th", { class: "r oc-put" }, x.head))),
        ),
        h(
          "tbody",
          {},
          ...lines.map((row: any, i: number) => {
            const callItm = row.call?.in_the_money ?? (px !== null && row.strike < px);
            const putItm = row.put?.in_the_money ?? (px !== null && row.strike > px);
            const name = row.alt ? `${row.strike} ${row.alt}` : String(row.strike);
            return h(
              "tr",
              { class: `${i === atm ? "oc-atm" : ""}${row.alt ? " oc-alt" : ""}${picked && (row.call?.symbol === picked || row.put?.symbol === picked) ? " on" : ""}` },
              ...sideCells(row.call, cols, "oc-call", callItm, `Call ${name}: its card`),
              h("td", { class: "oc-k", ...(row.alt ? { title: `Another contract at ${row.strike}: root ${row.alt}; its card says how it differs` } : {}) }, name),
              ...sideCells(row.put, putCols, "oc-put", putItm, `Put ${name}: its card`),
            );
          }),
        ),
      ),
    );
    if (picked) {
      const k = lines.flatMap((r: any) => [r.call, r.put]).find((x: any) => x?.symbol === picked);
      if (k) drawCard(k);
      else {
        clear(card, note(`${picked.replace(/\s+/g, " ")} is no longer among the strikes shown.`, "warn"));
        picked = null;
      }
    }
  }

  function pick(k: Contract) {
    picked = k.symbol;
    draw();
  }

  function drawCard(k: Contract) {
    const f = (name: string, v: string) => h("div", { class: "oc-f" }, h("span", { class: "dim" }, name), " ", num(v, data?.src));
    const n = (v: unknown, d = 2) => (typeof v === "number" && Number.isFinite(v) ? v.toFixed(d) : "—");
    const info = h("div", {});
    clear(
      card,
      h(
        "div",
        { class: "oc-cardbox" },
        h("div", {}, h("b", {}, k.symbol.replace(/\s+/g, " ")), k.description ? h("span", { class: "dim" }, ` ${k.description}`) : null),
        h(
          "div",
          { class: "oc-fields" },
          f("Expires", `${k.expiration ?? data?.expiration ?? "—"}${typeof k.days === "number" ? ` (${k.days}d)` : ""}`),
          f("Strike", n(k.strike)),
          f("Bid", `${n(k.bid)} × ${n(k.bid_size, 0)}`),
          f("Ask", `${n(k.ask)} × ${n(k.ask_size, 0)}`),
          f("Last", n(k.last)),
          f("Mark", n(k.mark)),
          f("Volume", n(k.volume, 0)),
          f("Open interest", n(k.open_interest, 0)),
          f("IV %", n(k.iv, 1)),
          f("Δ", n(k.delta)),
          f("Γ", n(k.gamma, 3)),
          f("Θ", n(k.theta)),
          f("V", n(k.vega)),
          f("ρ", n(k.rho)),
          f("Theo", n(k.theo)),
          f("Time value", n(k.time_value)),
          f("Intrinsic", n(k.intrinsic)),
          f("Multiplier", n(k.multiplier, 0)),
          f("Root", k.root ?? "—"),
          f("Kind", k.non_standard === true ? "Non-standard (adjusted)" : k.non_standard === false ? "Standard" : "—"),
          f("Settles", k.settlement === "P" ? "PM" : k.settlement === "A" ? "AM" : (k.settlement ?? "—")),
          f("Expiry type", k.expiration_type ?? "—"),
          f("Quote", stamp(k.quote_time, data?.session?.day)),
        ),
        h(
          "div",
          { class: "oc-actions" },
          h("a", { class: "button real", "data-nav": "1", href: ticketHref(k), "aria-label": "Schwab ticket, real money" }, "Ticket · SCHWAB"),
          ((r) => (r ? h("a", { class: "button", "data-nav": "1", href: ibkrTicketHref(r), "aria-label": "Interactive Brokers ticket, your own book" }, "Ticket · IBKR (your book)") : null))(ibkrRow(symbol, k)),
          h("button", { type: "button", class: "mini", onclick: () => ((picked = null), clear(card), draw()) }, "Close"),
        ),
        info,
      ),
    );
  }

  const onVisible = () => {
    if (!document.hidden && root.isConnected && timer === null) void read();
  };
  document.addEventListener("visibilitychange", onVisible);
  const leave = setInterval(() => {
    if (root.isConnected) return;
    if (timer !== null) clearTimeout(timer);
    token++;
    clearInterval(leave);
    link.stop();
    document.removeEventListener("visibilitychange", onVisible);
  }, 1000);

  await read();
}
