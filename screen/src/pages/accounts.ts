import { get, errorOf } from "../api";
import { h, clear, fold, hint, num, note, type Child } from "../ui";
import { money, price } from "../fmt";
import { hideAccounts } from "../acctshown";
import { haltChip, haltList } from "../halts";
import { agedTotals, ageWords, availableWords, modeWord, oldMark, pnlResult, onAccounts, shortName, signed, stripSees, tone, totalWords, viewTitle, type Acct, type Figure } from "../money";
import { leaveOut, say } from "../notices";
import { noPeriod, periodsOf, sinceWords } from "../periods";
import {
  UNGROUPED_ID,
  addSection,
  aggregateHoldings,
  assignAccountToSection,
  buildGroupedSections,
  deleteSection,
  filterAccounts,
  groupByBrokerPreset,
  loadAccountsLayout,
  moveAccountBefore,
  moveSection,
  renameSection,
  reorderAccountInSection,
  resetAccountsLayout,
  saveAccountsLayout,
  toggleSectionCollapsed,
  toggleSectionHidden,
  type AccountsLayoutPrefs,
  type AccountsModeFilter,
  type AccountsSortBy,
  type AccountsViewMode,
  type GroupedSectionView,
  type HoldingRow,
  type ModeTotal,
} from "../accountsLayout";

// Builder default: Refresh is offered again this long after a read (the program paces Schwab and
// Kalshi reads the same way).
export const REFRESH_AFTER_MS = 30_000;
// Builder default: the cards' ages are drawn again this often, from what was read.
const AGE_EVERY_MS = 15_000;
// Builder defaults: while a card says reading, the page asks again this often, for at most this
// long after its open or Refresh.
export const POLL_EVERY_MS = 2_000;
export const POLL_FOR_MS = 120_000;

/** Some card's read, started by the page's open or Refresh, has not landed yet, or its deposits, read after it, have not. */
export function stillReading(accts: Acct[]): boolean {
  return accts.some((a) => a.reading === true || (a.read && a.periods_why === "deposits not read"));
}

const HELP = [
  "• Balances & sources: Every broker account shows reported cash, buying power, positions, and P&L. Click any number for its source and read time; ≈ marks worked-out figures.",
  "• Unified Holdings: Combines positions and working orders across visible accounts, split cleanly between LIVE (red) and Paper/Demo.",
  "• Refresh pacing: Open/Refresh updates accounts older than 30 s. Webull and Moomoo respect broker rate limits and give way to live tickets.",
  "• Live Ticket Feed: Optional tab that polls Alpaca & Webull ticket views every 10 s for day-trading.",
  "• Transfers: Move cash links to Kalshi; other brokers open their site in a new tab. Transfers never change bot books.",
  "• Custom layout: Behind the ⋯. Organize gives cards and headers buttons to move, hide or delete. Saved in this browser.",
].join("\n");

function qty(x: unknown): string {
  return typeof x === "number" && Number.isFinite(x) ? String(Math.round(x * 10000) / 10000) : "—";
}

function pctText(x: number | null): string {
  if (x === null || !Number.isFinite(x)) return "—";
  return `${x < 0 ? "−" : "+"}${Math.abs(x).toFixed(2)}%`;
}

function moveLink(a: Acct, moves: any[]): HTMLElement | null {
  const m = moves.find((x) => x?.broker === a.broker);
  if (!m) return null;
  if (m.how === "page") return h("a", { href: m.url, "data-nav": "1", class: "btn", title: m.src }, "Move cash");
  const words = `Move at ${a.broker}`;
  if (typeof m.url === "string" && /^https:\/\/[^\s"'<>]+$/.test(m.url))
    return h("a", { href: m.url, target: "_blank", rel: "noopener noreferrer", class: "btn", title: m.src }, words);
  return h("span", { class: "muted", title: m.src }, words);
}

/** The positions' own age, said only where they were read apart from the money. */
export function positionsAge(a: Acct, since_s = 0): string | null {
  const p = a.positions_age_s;
  if (!a.read || !a.positions_read || typeof p !== "number" || p === a.age_s) return null;
  const s = p + Math.max(0, Math.floor(since_s));
  const t = s < 60 ? `${s} s` : s < 3600 ? `${Math.floor(s / 60)} min` : `${Math.floor(s / 3600)} h`;
  return `Positions ${t} ago`;
}

/** The broker's working orders read with the positions: symbol, side, shares, price, status. */
export function workingTable(a: Acct): HTMLElement | null {
  if (!a.read || !a.working_read) return null;
  const w = a.working ?? [];
  const title = `${a.working_src ?? ""}; read ${a.working_read_at ?? "—"}`;
  if (!w.length) return h("p", { class: "dim", title }, "No working orders.");
  const shares = (o: { qty: number | null; filled: number | null }) =>
    typeof o.filled === "number" && o.filled > 0 ? `${qty(o.qty)} (${qty(o.filled)} filled)` : qty(o.qty);
  return h(
    "table",
    { class: "dense money-working", title },
    h("tr", {}, ...["Working", "Side", "Shares", "Price", "Status"].map((t) => h("th", {}, t))),
    ...w.map((o) =>
      h(
        "tr",
        {},
        h("td", {}, String(o.symbol)),
        h("td", {}, String(o.side)),
        h("td", {}, shares(o)),
        h("td", {}, typeof o.price === "number" ? price(o.price) : String(o.kind)),
        h("td", {}, String(o.status)),
      ),
    ),
  );
}

export interface CardLayoutOpts {
  sectionId: string;
  sections: { id: string; title: string }[];
  canMoveLeft: boolean;
  canMoveRight: boolean;
  compact: boolean;
  organize: boolean;
  /** Its holdings are shown; kept outside the card, which is drawn again at each read. */
  open: boolean;
  onOpen: (open: boolean) => void;
  onMoveSection: (sectionId: string | null) => void;
  onReorder: (dir: -1 | 1) => void;
  onHide: () => void;
  onDragStart?: (acctKey: string) => void;
  onDropBefore?: (targetKey: string) => void;
}

export const isHeld = (a: Acct) => a.positions.length > 0 || (a.working ?? []).length > 0;

const figure = (a: Acct, f: Figure) =>
  h("span", { class: "acct-bal-pill" }, h("span", { class: "dim" }, `${f.label} `), num(money(f.value), `${f.src}; read ${a.read_at ?? "—"}`));

/** The account's worth large, cash and buying power under it, and the figures left over: each is shown once. */
function balances(a: Acct): { hero: HTMLElement; rest: HTMLElement | null } {
  const byKey = (k: string) => a.figures.find((f) => f.key === k);
  const main = byKey("equity") ?? byKey("portfolio_value") ?? byKey("buying_power") ?? byKey("cash") ?? a.figures[0];
  const hero = (label: string, value: HTMLElement, ...subs: HTMLElement[]) =>
    h(
      "div",
      { class: "acct-bal-hero" },
      h("div", { class: "acct-bal-top" }, h("span", { class: "dim acct-bal-lbl" }, label), value),
      subs.length ? h("div", { class: "acct-bal-sub" }, ...subs) : null,
    );
  if (main) {
    const subs = [byKey("cash"), byKey("buying_power")].filter((f): f is Figure => !!f && f !== main);
    const rest = a.figures.filter((f) => f !== main && !subs.includes(f));
    return {
      hero: hero(main.label, num(money(main.value), `${main.src}; read ${a.read_at ?? "—"}`, "acct-bal-main"), ...subs.map((f) => figure(a, f))),
      rest: rest.length ? h("div", { class: "acct-bal-sub money-figs" }, ...rest.map((f) => figure(a, f))) : null,
    };
  }
  if (typeof a.available === "number" && Number.isFinite(a.available)) {
    const cash = typeof a.cash === "number" && Number.isFinite(a.cash) ? [h("span", { class: "acct-bal-pill" }, h("span", { class: "dim" }, "Cash "), money(a.cash))] : [];
    return { hero: hero("Available", h("span", { class: "acct-bal-main" }, money(a.available)), ...cash), rest: null };
  }
  if (a.read) return { hero: hero("Balance", h("span", { class: "acct-bal-main dim" }, "$0.00")), rest: null };
  return { hero: h("div", { class: `acct-bal-hero acct-bal-empty small ${a.reading ? "dim" : "warn"}` }, a.reading ? "Reading balance…" : "Balance not read yet"), rest: null };
}

/** One line each: what it is, then the figure in its colour. */
function pnlRows(cls: string, rows: [string, HTMLElement, string?][]): HTMLElement | null {
  if (!rows.length) return null;
  return h("div", { class: `money-pnls ${cls}` }, ...rows.flatMap(([label, value, since]) => [h("span", { class: "dim" }, label), h("span", {}, value, since ? h("span", { class: "dim" }, ` ${since}`) : null)]));
}

export function accountCard(a: Acct, moves: any[], since_s = 0, opts?: CardLayoutOpts): HTMLElement {
  const head = h(
    "h3",
    {},
    `${a.label} · `,
    h("span", { class: a.live ? "bad" : "" }, modeWord(a)),
    a.kind !== "stock" ? ` · ${a.kind}` : "",
    " ",
    h("span", { class: "dim", title: a.read_at ?? "" }, ageWords(a, since_s)),
    a.reading ? h("span", { class: "dim money-reading" }, " · reading…") : "",
  );
  const { hero, rest } = balances(a);
  const pnls = pnlRows("", a.pnls.map((p) => [p.label, num(pnlResult(p), p.src, tone(p.dollars))]));
  const periods = pnlRows(
    "money-periods",
    periodsOf(a).map((p) => [p.label, num(`${signed(p.dollars)}${p.worked ? " ≈" : ""}`, p.src, tone(p.dollars)), sinceWords(p)]),
  );
  const o = a.orders;
  const rows = a.positions.map((p) =>
    h(
      "tr",
      {},
      h("td", {}, String(p.symbol)),
      h("td", {}, qty(p.qty)),
      h("td", {}, price(p.avg)),
      h("td", {}, price(p.price)),
      h("td", {}, money(p.value)),
      h("td", { class: typeof p.pl === "number" ? tone(p.pl) : "" }, money(p.pl)),
    ),
  );
  const worked = a.lines_worked ?? "worked out";
  const heads: [string, string][] = [
    ["Symbol", ""],
    ["Qty", ""],
    ["Avg cost", ""],
    ["Price", ""],
    ["Value ≈", worked],
    ["P&L ≈", worked],
  ];
  let held: (HTMLElement | null)[] = [];
  if (rows.length) {
    const table = h(
      "table",
      { class: "dense", title: a.positions_src, hidden: !opts?.open },
      h("tr", {}, ...heads.map(([t, title]) => h("th", title ? { title } : {}, t))),
      ...rows,
    );
    const btn = h("button", { type: "button", class: "btn mini", "aria-expanded": String(!!opts?.open), "aria-label": `Holdings of ${a.label}` }, opts?.open ? "Close" : "Show");
    btn.addEventListener("click", () => {
      table.hidden = !table.hidden;
      btn.textContent = table.hidden ? "Show" : "Close";
      btn.setAttribute("aria-expanded", String(!table.hidden));
      opts?.onOpen(!table.hidden);
    });
    held = [h("p", { class: "money-held" }, h("span", {}, `${rows.length} held: ${a.positions.map((p) => p.symbol).join(", ")}`), btn), table];
  } else if (a.read) {
    const empty = a.broker === "Alpaca" ? "No stock positions." : "Nothing held.";
    held = [h("p", { class: a.positions_read ? "dim" : "warn", title: a.positions_src }, a.positions_read ? empty : "Positions not read.")];
  }
  const posAge = positionsAge(a, since_s);
  const move = moveLink(a, moves);

  const cardBar = opts
    ? h(
        "div",
        { class: "acct-card-bar" },
        ...(opts.organize
          ? [
              h("span", { class: "acct-drag", title: "Drag to reorder or drop onto a header" }, "⋮⋮"),
              h(
                "select",
                {
                  "aria-label": `Move ${a.label} to header`,
                  onchange: (e: Event) => {
                    const v = (e.target as HTMLSelectElement).value;
                    opts.onMoveSection(v === UNGROUPED_ID ? null : v);
                  },
                },
                h("option", { value: UNGROUPED_ID, selected: opts.sectionId === UNGROUPED_ID }, "Other Accounts"),
                ...opts.sections.map((s) => h("option", { value: s.id, selected: opts.sectionId === s.id }, s.title)),
              ),
              h("button", { type: "button", class: "btn", disabled: !opts.canMoveLeft, title: "Move earlier", "aria-label": `Move ${a.label} earlier`, onclick: () => opts.onReorder(-1) }, "←"),
              h("button", { type: "button", class: "btn", disabled: !opts.canMoveRight, title: "Move later", "aria-label": `Move ${a.label} later`, onclick: () => opts.onReorder(1) }, "→"),
            ]
          : []),
        h("button", { type: "button", class: "btn acct-hide", "aria-label": `Hide ${a.label}`, onclick: opts.onHide }, "Hide"),
      )
    : null;

  const cls = ["panel", "money-card", a.live ? "money-live" : "", opts?.compact ? "acct-compact" : ""];
  const el = h(
    "section",
    { class: cls.filter(Boolean).join(" "), "data-acct-key": a.key, draggable: opts?.organize ? "true" : null },
    head,
    hero,
    // Amber while it holds something, or while nobody knows what it holds.
    a.problem ? (isHeld(a) || (!a.read && !a.reading) ? note(a.problem, "warn") : h("p", { class: "dim" }, a.problem)) : null,
    a.blocked ? h("p", { class: "warn money-blocked" }, a.blocked) : null,
    rest,
    pnls,
    periods,
    a.note && a.kind === "prediction" ? h("p", { class: "dim" }, a.note) : null,
    o ? h("p", {}, num(`Working ${o.working} · Filled today ${o.filled} · Canceled & failed ${o.failed}`, o.src, "prose")) : null,
    a.held_why ? h("p", { class: "dim money-held-why" }, a.held_why) : null,
    posAge ? h("p", { class: "dim", title: a.positions_read_at ?? "" }, posAge) : null,
    ...held,
    workingTable(a),
    h(
      "div",
      { class: "acct-links" },
      a.view ? h("a", { href: a.view, "data-nav": "1", title: viewTitle(a) }, "View All Orders") : null,
      move,
      cardBar,
    ),
  );
  if (opts?.organize) {
    el.addEventListener("dragstart", (e) => {
      (e as DragEvent).dataTransfer?.setData("text/plain", a.key);
      opts.onDragStart?.(a.key);
    });
    el.addEventListener("dragover", (e) => e.preventDefault());
    el.addEventListener("drop", (e) => {
      e.preventDefault();
      e.stopPropagation();
      opts.onDropBefore?.(a.key);
    });
  }
  return el;
}

let hiddenNames: string[] = [];
onAccounts((accts) => void (hiddenNames = accts.filter((a) => a.hidden).map((a) => `${shortName(a)}: `)));
leaveOut((words) => hiddenNames.some((n) => words.startsWith(n) || words.includes(` ${n}`)));

/** What the cards leave out, said once: why one was not read, and what one cannot tell. */
export function sayLacks(accts: Acct[]): void {
  const shown = accts.filter((a) => !a.hidden && !a.reading);
  const off = shown.filter((a) => a.problem && !isHeld(a));
  if (off.length) say("account.not-read", off.map((a) => `${shortName(a)}: ${a.problem}`).join(" · "));
  const both = shown.find((a) => a.note && a.kind !== "prediction");
  if (both) say(`account.${both.broker.toLowerCase()}-lacks`, both.note!);
  const lacks = shown.map((a) => [shortName(a), noPeriod(a)] as const).filter(([, why]) => why);
  if (lacks.length) say("account.periods-lacks", lacks.map(([name, why]) => `${name}: ${why}`).join(" "));
}

export interface AccountsPageOpts {
  initialView?: AccountsViewMode;
}

function readDaytradeLayout(): { layout: number; tiles: { symbol: string }[] } {
  try {
    const raw = JSON.parse(localStorage.getItem("daytrade.screen") ?? "null");
    const layout = [1, 2, 4, 6, 8].includes(raw?.layout) ? Number(raw.layout) : 4;
    const tiles = Array.isArray(raw?.tiles)
      ? raw.tiles.map((t: any) => ({ symbol: typeof t?.symbol === "string" ? t.symbol : "" }))
      : [];
    while (tiles.length < layout) tiles.push({ symbol: "" });
    return { layout, tiles };
  } catch {
    return { layout: 4, tiles: Array.from({ length: 4 }, () => ({ symbol: "" })) };
  }
}

function kpiChip(label: string, t: ModeTotal, live: boolean): HTMLElement {
  return h(
    "div",
    { class: "acct-kpi" },
    h("strong", { class: live ? "bad" : "cyan" }, label),
    h("span", { class: "dim" }, `${t.positions} pos · ${t.working} wkg`),
    h("span", {}, `Val ≈ ${money(t.value)}`),
    h("span", { class: tone(t.pl ?? 0) }, `P&L ≈ ${t.pl === null ? "—" : money(t.pl)}${t.plPct !== null ? ` (${pctText(t.plPct)})` : ""}`),
    t.unpriced ? h("span", { class: "small dim" }, `(${t.unpriced} unpriced)`) : null,
  );
}

export const modeCell = (a: Pick<Acct, "live" | "mode">) => h("td", { class: a.live ? "bad" : "cyan" }, a.live ? "LIVE" : a.mode.toUpperCase());

/** The Money window's tables stand in the same nine columns. */
export const moneyCols = () => h("colgroup", {}, ...Array.from({ length: 9 }, () => h("col", {})));

export const moneyPart = (title: string, right: Child[], ...body: Child[]) =>
  h("section", { class: "panel money-part" }, h("div", { class: "money-part-head" }, h("h2", {}, title), ...right), ...body);

export function holdingLinks(symbol: string): HTMLElement {
  const link = (path: string, words: string) => h("a", { href: `${path}?symbol=${encodeURIComponent(symbol)}`, "data-nav": "1" }, words);
  return h("span", {}, link("/", "Chart"), " · ", link("/ticket", "Ticket"));
}

/** What every account holds, real money first: `first` makes the symbol's cell, `last` one after the row's figures, `under` a line of its own. */
export function holdingsTable(
  rows: HoldingRow[],
  since_s: number,
  first: (r: HoldingRow) => HTMLElement,
  { last, under }: { last?: { title: string; cell: (r: HoldingRow) => HTMLElement }; under?: (r: HoldingRow) => HTMLElement | null },
): HTMLElement {
  return h(
    "table",
    { class: "dense acct-pos-table" },
    last ? null : moneyCols(),
    h(
      "thead",
      {},
      h("tr", {}, ...["Symbol", "Account", "Mode"].map((t) => h("th", {}, t)), ...["Qty", "Avg", "Last", "Value ≈", "P&L ≈", "%"].map((t) => h("th", { class: "r" }, t)), last ? h("th", { class: "r" }, last.title) : null),
    ),
    h(
      "tbody",
      {},
      ...[...rows]
        .sort((a, b) => Number(b.live) - Number(a.live))
        .flatMap((r) => {
          const cls = tone(r.pl ?? 0);
          const more = under?.(r);
          const row = h(
            "tr",
            { "data-symbol": r.symbol },
            h("td", {}, first(r), " ", haltChip(r.symbol)),
            h("td", { title: r.src }, r.label, oldMark(r.acct, since_s)),
            modeCell(r),
            h("td", { class: "r" }, qty(r.qty)),
            h("td", { class: "r" }, price(r.avg)),
            h("td", { class: "r" }, price(r.price)),
            h("td", { class: "r" }, num(money(r.value), r.src)),
            h("td", { class: "r" }, num(money(r.pl), r.src, cls)),
            h("td", { class: `r ${cls}` }, pctText(r.plPct)),
            last ? last.cell(r) : null,
          );
          return more ? [row, h("tr", { class: "money-under" }, h("td", { colspan: "9" }, more))] : [row];
        }),
    ),
  );
}

/**
 * The page's own read of every account at its open and at Refresh, asked for again while some are still being read.
 * With `every` ms the kept readings are asked for at that pace after it.
 */
export function accountsReader(root: HTMLElement, show: (d: any) => void, every = 0) {
  const said = h("p", { class: "dim", "aria-live": "polite" });
  const refresh = h("button", { type: "button", class: "btn", onclick: () => void read() }, "Refresh") as HTMLButtonElement;
  // Each open or Refresh starts its own polls; an older one's stop.
  let turn = 0;
  let last: Acct[] = [];

  /** Shows an answer; true while some account is still being read. */
  const take = (d: any) => {
    last = d.accounts;
    clear(said, `Read ${new Date().toLocaleTimeString()}`);
    stripSees(d);
    show(d);
    const more = stillReading(last);
    if (!more) sayLacks(last);
    return more;
  };
  const good = (r: any) => !errorOf(r) && Array.isArray(r.data?.accounts);

  const poll = (mine: number, until: number) => {
    const late = Date.now() > until;
    if (late && until) sayLacks(last);
    if (late && !every) return;
    setTimeout(async () => {
      if (mine !== turn || !root.isConnected) return;
      const r = late && document.hidden ? null : await get("/api/accounts");
      if (mine !== turn || !root.isConnected) return;
      poll(mine, r && good(r) && !take(r.data) ? 0 : late ? 0 : until);
    }, late ? every : POLL_EVERY_MS);
  };

  async function read() {
    const mine = ++turn;
    refresh.disabled = true;
    clear(said, "Reading…");
    const r = await get("/api/accounts?read=1");
    setTimeout(() => (refresh.disabled = !root.isConnected), REFRESH_AFTER_MS);
    if (mine !== turn) return;
    if (!good(r)) clear(said, h("span", { class: "warn" }, errorOf(r) ?? "The accounts did not read."));
    poll(mine, good(r) && take(r.data) ? Date.now() + POLL_FOR_MS : 0);
  }
  return { said, refresh, read };
}

export function accountsPage(root: HTMLElement, opts?: AccountsPageOpts) {
  let prefs: AccountsLayoutPrefs = loadAccountsLayout();
  if (opts?.initialView) prefs = { ...prefs, viewMode: opts.initialView };

  const btn = (press: () => void, words = "", cls = "btn") => h("button", { type: "button", class: cls, onclick: press }, words) as HTMLButtonElement;
  const lit = (b: HTMLElement, on: boolean) => b.setAttribute("aria-pressed", String(on));

  const sums = h("p", { class: "money-sums" });
  const listHost = h("div", {});
  const liveFeedHost = h("div", { class: "acct-live-feed" });

  let editingSectionId: string | null = null;
  let draggedKey: string | null = null;
  let tileIdx = 0;
  let liveFeedMounted = false;
  let lastAccts: Acct[] = [];
  let lastMoves: any[] = [];
  let lastTotals: any[] = [];
  let lastAt = Date.now();
  /** The cards whose holdings are shown. */
  const opened = new Set<string>();

  const persist = (next: AccountsLayoutPrefs) => {
    prefs = next;
    saveAccountsLayout(prefs);
  };
  const change = (next: Partial<AccountsLayoutPrefs>) => {
    persist({ ...prefs, ...next });
    cards();
  };

  const views = ([["all", "All"], ["holdings", "Holdings"], ["accounts", "Accounts"], ["live-feed", "Live Ticket Feed"]] as [AccountsViewMode, string][]).map(
    ([mode, words]) =>
      [
        mode,
        btn(() => {
          if (mode === "live-feed") mountLiveFeed();
          change({ viewMode: mode });
        }, words, ""),
      ] as const,
  );

  // The filters, and behind the "⋯" how the cards are laid out.
  const brokerRow = h("div", { class: "acct-bar-row", role: "group", "aria-label": "Filter by broker" });
  let brokersShown = "";
  const modes = ([["all", "All"], ["live", "LIVE"], ["paper", "Paper"]] as [AccountsModeFilter, string][]).map(([m, words]) => [m, btn(() => change({ modeFilter: m }), words, "acct-chip")] as const);
  const zeroBtn = btn(() => change({ hideZero: !prefs.hideZero }), "Hide $0", "acct-chip");
  const compactBtn = btn(() => change({ compact: !prefs.compact }), "Compact", "acct-chip");
  const sortSel = h(
    "select",
    { "aria-label": "Sort accounts", onchange: () => change({ sortBy: sortSel.value as AccountsSortBy }) },
    ...[["custom", "Sort: Custom"], ["broker", "Sort: Broker"], ["value-desc", "Sort: Value ↓"], ["live-first", "Sort: LIVE first"]].map(([v, t]) => h("option", { value: v }, t)),
  ) as HTMLSelectElement;
  const organizeBtn = btn(() => change({ organize: !prefs.organize }), "Organize", "acct-chip");
  const nameIn = h("input", { type: "text", placeholder: "Header name…", "aria-label": "New header name", maxlength: "60" }) as HTMLInputElement;
  const adding = (on: boolean) => {
    addForm.hidden = !on;
    addBtn.hidden = on;
    nameIn.value = "";
    if (on) nameIn.focus();
  };
  const addForm = h(
    "form",
    {
      class: "acct-add-form",
      hidden: true,
      onsubmit: (e: Event) => {
        e.preventDefault();
        const title = nameIn.value.trim();
        adding(false);
        if (title) change(addSection(prefs, title));
      },
    },
    nameIn,
    h("button", { type: "submit", class: "btn" }, "Create"),
    btn(() => adding(false), "Cancel"),
  );
  const addBtn = btn(() => adding(true), "+ Add Header");
  const groupBtn = btn(() => change(groupByBrokerPreset(prefs, lastAccts)), "Group by Broker");
  const resetBtn = btn(() => {
    prefs = resetAccountsLayout();
    editingSectionId = null;
    adding(false);
    cards();
  }, "Reset Layout");
  const layout = fold([compactBtn, sortSel, organizeBtn, addBtn, addForm, groupBtn, resetBtn], "Layout", () => (prefs.organize ? "Organizing" : ""));
  const toolbar = h(
    "div",
    { class: "acct-toolbar" },
    brokerRow,
    h("div", { class: "acct-bar-row", role: "group", "aria-label": "Filter by mode" }, h("span", { class: "label" }, "Mode"), ...modes.map(([, b]) => b), zeroBtn, layout.el),
  );

  const tileSel = h("select", { "aria-label": "Target day-trade tile", onchange: () => (tileIdx = Number(tileSel.value) || 0) }) as HTMLSelectElement;
  const tileMsg = h("span", { class: "small dim", "aria-live": "polite" });
  const kpis = h("div", { class: "acct-kpis" });
  const heldBody = h("div", { class: "acct-held" });
  const halts = haltList(root);
  const holdingsHost = h(
    "div",
    { class: "acct-holdings" },
    h("section", { class: "panel" }, h("div", { class: "acct-bar-row" }, h("h2", {}, "Holdings"), kpis, h("span", { class: "small dim" }, "To tile"), tileSel, tileMsg, halts.el), heldBody),
  );

  const mountLiveFeed = () => {
    if (liveFeedMounted) return;
    liveFeedMounted = true;
    clear(liveFeedHost, note("Loading live day-trade ticket feed…"));
    void import("../daytrade/holdings").then((m) => {
      if (!liveFeedHost.isConnected) return;
      void m.holdingsPage(liveFeedHost);
    });
  };

  const sendToDaytrade = async (symbol: string) => {
    try {
      const [{ checkTile }, { sendToTile }] = await Promise.all([
        import("../daytrade/tile"),
        import("../daytrade/page"),
      ]);
      if (!symbol || checkTile({ symbol }).symbol !== symbol) {
        clear(tileMsg, `${symbol} cannot go to a tile.`);
      } else {
        sendToTile(symbol, tileIdx);
        clear(tileMsg, `${symbol} sent to Tile ${tileIdx + 1}.`);
      }
    } catch {
      clear(tileMsg, `Could not send ${symbol} to a tile.`);
    }
    paintTiles();
  };

  const paintTiles = () => {
    const dt = readDaytradeLayout();
    if (tileIdx >= dt.layout) tileIdx = 0;
    const words = Array.from({ length: dt.layout }, (_, i) => `Tile ${i + 1}${dt.tiles[i]?.symbol ? ` (${dt.tiles[i].symbol})` : ""}`);
    if (words.join() !== [...tileSel.options].map((o) => o.text).join()) clear(tileSel, ...words.map((t, i) => h("option", { value: String(i) }, t)));
    tileSel.value = String(tileIdx);
  };

  const paintHoldings = (since: number) => {
    const agg = aggregateHoldings(filterAccounts(lastAccts, prefs));
    paintTiles();
    clear(kpis, kpiChip("LIVE", agg.live, true), kpiChip("PAPER", agg.paper, false));
    clear(
      heldBody,
      agg.positions.length
        ? holdingsTable(
            agg.positions,
            since,
            (r) => h("button", { type: "button", class: "acct-sym-btn", title: `Send ${r.symbol} to Tile ${tileIdx + 1}`, onclick: () => void sendToDaytrade(r.symbol) }, r.symbol),
            { last: { title: "Actions", cell: (r) => h("td", { class: "r" }, holdingLinks(r.symbol)) } },
          )
        : h("p", { class: "dim small" }, lastAccts.length ? "No positions across the currently filtered accounts." : "No positions read yet."),
      agg.working.length
        ? h(
            "div",
            {},
            h("h3", {}, `Working Orders (${agg.working.length})`),
            h(
              "table",
              { class: "dense acct-pos-table" },
              h("thead", {}, h("tr", {}, ...["Symbol", "Account", "Mode", "Side"].map((t) => h("th", {}, t)), h("th", { class: "r" }, "Shares"), h("th", { class: "r" }, "Price"), h("th", {}, "Status"))),
              h(
                "tbody",
                {},
                ...agg.working.map((w) =>
                  h(
                    "tr",
                    {},
                    h("td", {}, String(w.order.symbol), " ", haltChip(String(w.order.symbol))),
                    h("td", {}, w.label),
                    modeCell(w),
                    h("td", {}, String(w.order.side)),
                    h("td", { class: "r" }, typeof w.order.filled === "number" && w.order.filled > 0 ? `${qty(w.order.qty)} (${qty(w.order.filled)} filled)` : qty(w.order.qty)),
                    h("td", { class: "r" }, typeof w.order.price === "number" ? price(w.order.price) : String(w.order.kind)),
                    h("td", {}, String(w.order.status)),
                  ),
                ),
              ),
            ),
          )
        : null,
    );
  };

  const paintToolbar = () => {
    const listed = lastAccts.filter((a) => !a.hidden);
    const counts = new Map<string, number>();
    for (const a of listed) counts.set(a.broker, (counts.get(a.broker) ?? 0) + 1);
    const chips: [string, string][] = [["ALL", `All (${listed.length})`], ...[...counts].sort(([a], [b]) => a.localeCompare(b)).map(([b, n]): [string, string] => [b, `${b} (${n})`])];
    if (chips.join() !== brokersShown) {
      brokersShown = chips.join();
      clear(
        brokerRow,
        h("span", { class: "label" }, "Broker"),
        ...chips.map(([b, words]) => {
          const el = btn(() => change({ brokerFilter: prefs.brokerFilter === b ? "ALL" : b }), words, "acct-chip");
          el.dataset.broker = b;
          return el;
        }),
      );
    }
    for (const b of brokerRow.querySelectorAll<HTMLElement>("[data-broker]")) lit(b, b.dataset.broker === prefs.brokerFilter);
    for (const [m, b] of modes) lit(b, m === prefs.modeFilter);
    lit(zeroBtn, prefs.hideZero);
    lit(compactBtn, prefs.compact);
    lit(organizeBtn, prefs.organize);
    sortSel.value = prefs.sortBy;

    layout.say();
  };

  const renderSection = (sec: GroupedSectionView, secIdx: number, customCount: number, since: number, allCustom: { id: string; title: string }[]) => {
    const rename = () => {
      editingSectionId = sec.id;
      cards();
      (listHost.querySelector(".acct-sec-edit") as HTMLInputElement | null)?.focus();
    };
    const titleNode =
      editingSectionId === sec.id
        ? h(
            "form",
            {
              class: "acct-add-form",
              onsubmit: (e: Event) => {
                e.preventDefault();
                const inp = (e.currentTarget as HTMLFormElement).querySelector("input") as HTMLInputElement;
                editingSectionId = null;
                change(inp.value.trim() ? renameSection(prefs, sec.id, inp.value) : {});
              },
            },
            h("input", { type: "text", class: "acct-sec-edit", value: sec.title, "aria-label": "Rename header", maxlength: "60" }),
            h("button", { type: "submit", class: "btn" }, "Save"),
            btn(() => ((editingSectionId = null), cards()), "Cancel"),
          )
        : h("span", { class: "acct-sec-title", title: "Double-click to rename header", ondblclick: rename }, sec.title);

    const act = (words: string, label: string, press: () => void, off = false) => {
      const b = btn(press, words);
      b.setAttribute("aria-label", label);
      b.disabled = off;
      return b;
    };
    const headBar = h(
      "div",
      { class: "acct-sec-head" },
      h(
        "button",
        {
          type: "button",
          class: "btn",
          "aria-expanded": String(!sec.collapsed),
          "aria-label": `${sec.collapsed ? "Expand" : "Collapse"} ${sec.title}`,
          onclick: () => change(toggleSectionCollapsed(prefs, sec.id)),
        },
        sec.collapsed ? "▸" : "▾",
      ),
      titleNode,
      sec.hidden ? null : h("span", { class: "small dim" }, `${sec.accounts.length} acct${sec.accounts.length === 1 ? "" : "s"}`),
      h(
        "div",
        { class: "acct-sec-acts" },
        act("Rename", `Rename ${sec.title}`, rename),
        // The rest of a header's buttons come with Organize, and a hidden one is only there.
        sec.isCustom && prefs.organize ? act("↑", `Move ${sec.title} up`, () => change(moveSection(prefs, sec.id, -1)), secIdx === 0) : null,
        sec.isCustom && prefs.organize ? act("↓", `Move ${sec.title} down`, () => change(moveSection(prefs, sec.id, 1)), secIdx >= customCount - 1) : null,
        sec.isCustom && prefs.organize ? act(sec.hidden ? "Unhide" : "Hide", `${sec.hidden ? "Unhide" : "Hide"} header ${sec.title}`, () => change(toggleSectionHidden(prefs, sec.id))) : null,
        sec.isCustom && prefs.organize ? act("×", `Delete header ${sec.title}`, () => change(deleteSection(prefs, sec.id))) : null,
      ),
    );

    // Real money on one side, paper on the other, each in the order kept for this header.
    const sides = [true, false].map((live) => sec.accounts.filter((a) => a.live === live));
    const keys = sides.flat().map((a) => a.key);
    const secId = sec.isCustom ? sec.id : null;
    const card = (a: Acct, i: number, side: Acct[]) =>
      accountCard(a, lastMoves, since, {
        sectionId: sec.id,
        sections: allCustom,
        canMoveLeft: i > 0,
        canMoveRight: i < side.length - 1,
        compact: prefs.compact,
        organize: prefs.organize,
        open: opened.has(a.key),
        onOpen: (on) => void (on ? opened.add(a.key) : opened.delete(a.key)),
        onMoveSection: (to) => change(assignAccountToSection(prefs, a.key, to)),
        onReorder: (dir) => change(reorderAccountInSection(prefs, secId, a.key, dir, keys)),
        onHide: () => void hide([a.key]).then((no) => no && clear(reader.said, h("span", { class: "warn" }, no))),
        onDragStart: (k) => (draggedKey = k),
        onDropBefore: (targetKey) => {
          const from = draggedKey;
          draggedKey = null;
          if (from && from !== targetKey) change(moveAccountBefore(prefs, from, targetKey, secId));
        },
      });
    const body = sec.collapsed || sec.hidden
      ? null
      : sec.accounts.length
        ? h(
            "div",
            { class: "acct-sides" },
            ...sides
              .filter((side) => side.length)
              .map((side) =>
                h(
                  "div",
                  { class: "acct-side" },
                  h(
                    "p",
                    { class: "acct-side-head dim" },
                    h("strong", { class: side[0].live ? "bad" : "cyan" }, side[0].live ? "LIVE · REAL MONEY" : "PAPER · DEMO"),
                    `${side.length} account${side.length === 1 ? "" : "s"} · ${availableWords(side, since)}`,
                  ),
                  h("div", { class: "money-cards" }, ...side.map(card)),
                ),
              ),
          )
        : h("p", { class: "small dim" }, "No accounts in this header. Drag a card here or assign one in Organize mode.");

    const secEl = h("section", { class: `acct-sec${sec.hidden ? " is-hidden" : ""}`, "data-sec-id": sec.id }, headBar, body);
    headBar.addEventListener("dragover", (e) => {
      e.preventDefault();
      secEl.classList.add("drop-over");
    });
    headBar.addEventListener("dragleave", () => secEl.classList.remove("drop-over"));
    headBar.addEventListener("drop", (e) => {
      e.preventDefault();
      secEl.classList.remove("drop-over");
      const from = draggedKey || (e as DragEvent).dataTransfer?.getData("text/plain");
      draggedKey = null;
      if (from) change(assignAccountToSection(prefs, from, secId));
    });
    return secEl;
  };

  const cards = () => {
    const showAccounts = prefs.viewMode === "all" || prefs.viewMode === "accounts";
    for (const [mode, b] of views) lit(b, mode === prefs.viewMode);
    liveFeedHost.hidden = prefs.viewMode !== "live-feed";
    toolbar.hidden = prefs.viewMode === "live-feed";
    holdingsHost.hidden = prefs.viewMode !== "all" && prefs.viewMode !== "holdings";
    listHost.hidden = !showAccounts;

    const since = (Date.now() - lastAt) / 1000;
    const totals = agedTotals(lastTotals, lastAccts, since).sort((a, b) => Number(b?.side === "live") - Number(a?.side === "live"));
    clear(
      sums,
      "Available: ",
      ...totals.map((t, i) => {
        const [side, ...rest] = totalWords(t).split(" ");
        return h("span", { title: t?.src ?? "" }, i ? " · " : "", h("strong", { class: t?.side === "live" ? "bad" : "cyan" }, side), ` ${rest.join(" ")}`);
      }),
    );
    const grouped = buildGroupedSections(lastAccts, prefs);
    paintToolbar();
    if (!holdingsHost.hidden) paintHoldings(since);
    if (!showAccounts) return;
    const allCustom = prefs.sections.map((s) => ({ id: s.id, title: s.title }));
    const at = listHost.contains(document.activeElement) ? document.activeElement!.getAttribute("aria-label") : null;
    clear(listHost, ...grouped.sections.map((sec, idx) => renderSection(sec, idx, prefs.sections.length, since, allCustom)));
    // Drawn again under the keyboard: the same button keeps the focus.
    if (at) [...listHost.querySelectorAll<HTMLElement>("[aria-label]")].find((x) => x.getAttribute("aria-label") === at)?.focus({ preventScroll: true });
  };
  /** Drawn again by the clock or a read: not while a header's name is being typed. */
  const again = () => void (editingSectionId === null && cards());

  /** Hides accounts everywhere, as Setup's switch does, which is where one comes back. */
  const hide = async (keys: string[]): Promise<string | null> => {
    const no = await hideAccounts(keys);
    if (no) return no;
    lastAccts = lastAccts.map((a) => (keys.includes(a.key) ? { ...a, hidden: true } : a));
    persist({ ...prefs, hiddenAccounts: prefs.hiddenAccounts.filter((k) => !keys.includes(k)) });
    again();
    const r = await get("/api/accounts");
    if (errorOf(r) || !Array.isArray(r.data?.accounts)) return null;
    stripSees(r.data);
    take(r.data);
    return null;
  };
  let moved = false;
  const take = (d: any) => {
    lastTotals = Array.isArray(d.totals) ? d.totals : [];
    lastMoves = Array.isArray(d.moves) ? d.moves : [];
    lastAccts = d.accounts as Acct[];
    lastAt = Date.now();
    again();
    if (moved || !prefs.hiddenAccounts.length) return;
    moved = true;
    void hide(prefs.hiddenAccounts);
  };
  const reader = accountsReader(root, take);

  const timer = setInterval(() => (root.isConnected && listHost.isConnected ? again() : clearInterval(timer)), AGE_EVERY_MS);

  clear(
    root,
    h(
      "div",
      { class: "acct-head" },
      h("h1", {}, "Accounts & Holdings", hint(HELP, "Accounts & Holdings")),
      h("div", { class: "acct-views", role: "group", "aria-label": "View mode" }, ...views.map(([, b]) => b)),
      reader.refresh,
      reader.said,
      sums,
    ),
    toolbar,
    holdingsHost,
    listHost,
    liveFeedHost,
  );
  if (prefs.viewMode === "live-feed") mountLiveFeed();
  cards();
  void reader.read();
}
