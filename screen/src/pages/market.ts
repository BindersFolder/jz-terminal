import { keyOf, say } from "../notices";
import { get, errorOf } from "../api";
import { price } from "../fmt";
import { h, num, panel, note, field, clear, hint } from "../ui";
// drawings: begin
import { alpacaStatus, chartView, moomooStatus, schwabStatus, webullStatus, type ChartView } from "../chart";
// drawings: end
import { loadGlobalChartSettings } from "../chartsettings";
import { chartParams, chartStateOf, linkControl, linkParam, params, setParams, setTitle, symbolParam, type LinkControl } from "../windows";
import { orderBox, type OrderBox } from "../orderbox";
import { detectInstrumentKind, tradingHoursBadge } from "../tradinghours";
import { orderChooser } from "./workspace";
import { fromTop } from "../scanner/fromtop";
import {
  EMPTY_WIKI_FILTER,
  WIKI_BROKERS,
  WIKI_SECTORS,
  WIKI_VEHICLES,
  facetCounts,
  filterWiki,
  findWikiBySymbol,
  relatedInstruments,
  type WikiBroker,
  type WikiFilter,
  type WikiInstrument,
  type WikiSector,
  type WikiVehicle,
} from "../marketwiki";

let view: ChartView | null = null;
let box: OrderBox | null = null;
let mktBadge: ReturnType<typeof tradingHoursBadge> | null = null;
let link: LinkControl | null = null;
let told: HTMLElement = h("div", {});
/** With a chart open the sector and vehicle buttons sit with the list they pick from, and the chart comes first. */
let chartFirst: () => void = () => {};

function guessSecType(symbol: string): string {
  const s = symbol.trim().toUpperCase();
  if (s.startsWith("/")) return "FUT";
  if (s.startsWith("$")) return "IND";
  if (s.includes("-PERP")) return "PERP";
  if (detectInstrumentKind(s) === "crypto") return "CRYPTO";
  if (s.startsWith("KX")) return "EVENT";
  return "STK";
}

function isOfflineProblem(data: any, err: string): boolean {
  if (data?.ibkr_offline === true) return true;
  return /not connected|connection refused|os error 111/i.test(err);
}

export async function market(root: HTMLElement) {
  const filter: WikiFilter = { ...EMPTY_WIKI_FILTER };
  let showAll = false;
  let spotData: { movers: { symbol: string; note: string }[]; headlines: { title: string; symbol?: string; src?: string }[] } | null = null;
  const input = h("input", { type: "search", placeholder: "Search ticker, name, or concept — e.g. GLDM, gold, micro, perp", autocomplete: "off", "aria-label": "Search a symbol" }) as HTMLInputElement;
  const results = h("div", { class: "mw-results" });
  const detail = h("div", {});
  const spotHost = h("div", { class: "mw-spotlight-host" });
  const wikiHost = h("div", { class: "mw-panel" });
  const form = h(
    "form",
    {
      class: "search mw-hero-search",
      onsubmit: (e: Event) => {
        e.preventDefault();
      },
    },
    input,
    h("button", { type: "submit", class: "primary" }, "Search"),
  );
  link?.stop();
  link = linkControl({
    initial: linkParam(params().get("link"), "none"),
    onSymbol: (s) => {
      if (detail.isConnected) void show(s, "STK", detail, false);
    },
    onChange: (l) => setParams({ link: l === "none" ? null : l }),
  });
  const heroHead = h(
    "div",
    { class: "mw-hero-head" },
    h("h2", { class: "mw-hero-title" }, "Market"),
    h("span", { class: "dim small mw-hero-say" }, "Jump to any stock, ETF, future, micro, crypto, perp, or event market."),
    link.dot,
  );
  const heroPillsHost = h("div", { class: "mw-hero-pills" });
  const renderAll = () => {
    paintHeroPills(heroPillsHost, filter, renderAll);
    paintWiki(wikiHost, spotHost, filter, input, detail, () => showAll, (v) => (showAll = v), () => spotData, renderAll);
  };
  // Override form & input listeners to re-render hero pills + wiki
  form.onsubmit = (e: Event) => {
    e.preventDefault();
    filter.query = input.value;
    renderAll();
    search(input.value, results, detail);
  };
  input.addEventListener("input", () => {
    filter.query = input.value;
    renderAll();
  });
  renderAll();
  const hero = h("section", { class: "panel mw-hero" }, heroHead, form, heroPillsHost, results);
  chartFirst = () => {
    hero.classList.add("mw-slim");
    wikiHost.before(heroPillsHost);
  };
  clear(
    root,
    hero,
    told = h("div", { class: "ob-toldhost", "aria-live": "polite" }),
    detail,
    spotHost,
    panelHint("Instrument Wiki", "Browse bidirectionally by sector, vehicle (Micro, Futures, ETF, Spot, Perp, Options, Event), underlying, or broker. Start from Metals → Gold → Micro, or reverse from Micro → Gold.", wikiHost),
    screenerPanel(detail),
  );
  const q = params();
  const sym = symbolParam(q.get("symbol"));
  if (sym) show(sym, q.get("sec") ?? guessSecType(sym), detail, false);
  // Load Spotlight asynchronously (safe fallback if endpoints absent/empty)
  void Promise.all([get("/api/scanner").catch(() => null), get("/api/news?limit=8").catch(() => null)]).then(([sc, nw]) => {
    if (!root.isConnected) return;
    const rawRows: any[] = Array.isArray(sc?.data?.rows) ? sc.data.rows : Array.isArray(sc?.data?.hits) ? sc.data.hits : [];
    const movers = rawRows
      .slice(0, 6)
      .map((r) => ({
        symbol: String(r.symbol ?? "").trim().toUpperCase(),
        note: [
          typeof r.change_pct === "number" ? `${r.change_pct >= 0 ? "+" : ""}${r.change_pct.toFixed(1)}%` : "",
          typeof r.rel_volume === "number" ? `${r.rel_volume.toFixed(1)}× vol` : "",
          typeof r.price === "number" ? `$${r.price.toFixed(2)}` : "",
        ]
          .filter(Boolean)
          .join(" · "),
      }))
      .filter((x) => x.symbol);
    const rawNews: any[] = Array.isArray(nw?.data?.items) ? nw.data.items : Array.isArray(nw?.data?.articles) ? nw.data.articles : [];
    const headlines = rawNews
      .slice(0, 5)
      .map((n) => ({
        title: String(n.headline ?? n.title ?? "").trim(),
        symbol: typeof n.symbol === "string" ? n.symbol.toUpperCase() : Array.isArray(n.symbols) && n.symbols[0] ? String(n.symbols[0]).toUpperCase() : undefined,
        src: typeof n.source === "string" ? n.source : undefined,
      }))
      .filter((x) => x.title);
    spotData = {
      movers: movers.length
        ? movers
        : [
            { symbol: "NVDA", note: "Curated spotlight · equities" },
            { symbol: "SPY", note: "Curated spotlight · index ETF" },
            { symbol: "GLDM", note: "Curated spotlight · gold ETF" },
          ],
      headlines,
    };
    renderAll();
  });
}

function panelHint(title: string, explain: string, ...children: (Node | string | null | undefined | false)[]): HTMLElement {
  return h("section", { class: "panel" }, h("h2", {}, title, hint(explain, title)), ...children);
}

function paintHeroPills(host: HTMLElement, filter: WikiFilter, redraw: () => void) {
  const counts = facetCounts(filter);
  const pill = (text: string, count: number, active: boolean, onClick: () => void) =>
    h(
      "button",
      {
        type: "button",
        class: `mw-pill${active ? " active" : ""}${count === 0 && !active ? " zero" : ""}`,
        "aria-pressed": String(active),
        onclick: onClick,
      },
      text,
      h("span", { class: "mw-cnt" }, String(count)),
    );
  const sectorRow = h(
    "div",
    { class: "mw-facet-row mw-hero-row", role: "group", "aria-label": "Filter by sector" },
    h("span", { class: "label mw-facet-lbl" }, "Sector"),
    ...WIKI_SECTORS.map((s: WikiSector) =>
      pill(s, counts.sectors.get(s) ?? 0, filter.sector === s, () => {
        filter.sector = filter.sector === s ? null : s;
        redraw();
      }),
    ),
  );
  const vehicleRow = h(
    "div",
    { class: "mw-facet-row mw-hero-row", role: "group", "aria-label": "Filter by vehicle" },
    h("span", { class: "label mw-facet-lbl" }, "Vehicle"),
    ...WIKI_VEHICLES.map((v: WikiVehicle) =>
      pill(v, counts.vehicles.get(v) ?? 0, filter.vehicle === v, () => {
        filter.vehicle = filter.vehicle === v ? null : v;
        redraw();
      }),
    ),
  );
  clear(host, sectorRow, vehicleRow);
}

function paintWiki(
  host: HTMLElement,
  spotHost: HTMLElement,
  filter: WikiFilter,
  input: HTMLInputElement,
  detail: HTMLElement,
  getShowAll: () => boolean,
  setShowAll: (v: boolean) => void,
  getSpot: () => { movers: { symbol: string; note: string }[]; headlines: { title: string; symbol?: string; src?: string }[] } | null,
  redraw: () => void,
) {
  const counts = facetCounts(filter);
  const items = filterWiki(filter);
  const hasAny = !!(filter.sector || filter.vehicle || filter.underlying || filter.broker || filter.query.trim());
  const showingAll = hasAny || getShowAll();

  const spot = getSpot() ?? {
    movers: [
      { symbol: "NVDA", note: "Curated spotlight · equities" },
      { symbol: "SPY", note: "Curated spotlight · index ETF" },
      { symbol: "GLDM", note: "Curated spotlight · gold ETF" },
    ],
    headlines: [],
  };
  clear(
    spotHost,
    !hasAny
      ? h(
          "section",
          { class: "panel mw-spotlight" },
          h("div", { class: "mw-spot-head" }, h("h2", {}, "Hot Today / Spotlight"), h("span", { class: "small dim" }, "Quick jump to active movers & curated themes")),
          h(
            "div",
            { class: "mw-spot-grid" },
            h(
              "div",
              { class: "mw-spot-col" },
              h("span", { class: "label" }, "Active / Featured"),
              h(
                "div",
                { class: "mw-spot-chips" },
                ...spot.movers.map((m) =>
                  h(
                    "button",
                    {
                      type: "button",
                      class: "mw-spot-card",
                      onclick: () => void show(m.symbol, guessSecType(m.symbol), detail, true),
                    },
                    h("strong", {}, m.symbol),
                    m.note ? h("span", { class: "small dim" }, m.note) : null,
                  ),
                ),
              ),
            ),
            spot.headlines.length
              ? h(
                  "div",
                  { class: "mw-spot-col" },
                  h("span", { class: "label" }, "Latest Headlines"),
                  h(
                    "ul",
                    { class: "mw-spot-news" },
                    ...spot.headlines.map((n) =>
                      h(
                        "li",
                        {},
                        n.symbol
                          ? h(
                              "button",
                              { type: "button", class: "link small", onclick: () => void show(n.symbol!, guessSecType(n.symbol!), detail, true) },
                              n.symbol,
                            )
                          : null,
                        n.symbol ? " · " : null,
                        h("span", { class: "small" }, n.title),
                        n.src ? h("span", { class: "small dim" }, ` (${n.src})`) : null,
                      ),
                    ),
                  ),
                )
              : null,
          ),
        )
      : null,
  );

  const crumbs = h(
    "div",
    { class: "mw-crumbs" },
    h("span", { class: "small dim" }, showingAll ? `Showing ${items.length} instrument${items.length === 1 ? "" : "s"}` : `${items.length} instruments indexed — pick a Sector, Vehicle, or search above`),
    filter.sector
      ? h("button", { type: "button", class: "mw-crumb", onclick: () => ((filter.sector = null), redraw()) }, `Sector: ${filter.sector} ×`)
      : null,
    filter.vehicle
      ? h("button", { type: "button", class: "mw-crumb", onclick: () => ((filter.vehicle = null), redraw()) }, `Vehicle: ${filter.vehicle} ×`)
      : null,
    filter.underlying
      ? h("button", { type: "button", class: "mw-crumb", onclick: () => ((filter.underlying = null), redraw()) }, `Topic: ${filter.underlying} ×`)
      : null,
    filter.broker
      ? h("button", { type: "button", class: "mw-crumb", onclick: () => ((filter.broker = null), redraw()) }, `Broker: ${filter.broker} ×`)
      : null,
    filter.query.trim()
      ? h("button", { type: "button", class: "mw-crumb", onclick: () => ((filter.query = ""), (input.value = ""), redraw()) }, `Search: "${filter.query.trim()}" ×`)
      : null,
    hasAny
      ? h(
          "button",
          {
            type: "button",
            class: "mw-clear",
            onclick: () => {
              filter.sector = null;
              filter.vehicle = null;
              filter.underlying = null;
              filter.broker = null;
              filter.query = "";
              input.value = "";
              setShowAll(false);
              redraw();
            },
          },
          "Clear all",
        )
      : null,
  );

  const pill = (text: string, count: number, active: boolean, onClick: () => void) =>
    h(
      "button",
      {
        type: "button",
        class: `mw-pill${active ? " active" : ""}${count === 0 && !active ? " zero" : ""}`,
        "aria-pressed": String(active),
        onclick: onClick,
      },
      text,
      h("span", { class: "mw-cnt" }, String(count)),
    );

  const topicList = counts.underlyings.filter((u) => u.count > 0 || filter.underlying === u.name);
  const underlyingRow = h(
    "div",
    { class: "mw-facet-row", role: "group", "aria-label": "Filter by underlying topic" },
    h("span", { class: "label mw-facet-lbl" }, "Topic"),
    ...(topicList.length
      ? topicList.map((u) =>
          pill(u.name, u.count, filter.underlying === u.name, () => {
            filter.underlying = filter.underlying === u.name ? null : u.name;
            redraw();
          }),
        )
      : [h("span", { class: "small dim" }, "No matching topics")]),
  );

  const brokerRow = h(
    "div",
    { class: "mw-facet-row", role: "group", "aria-label": "Filter by broker" },
    h("span", { class: "label mw-facet-lbl" }, "Broker"),
    h(
      "button",
      {
        type: "button",
        class: `mw-pill${!filter.broker ? " active" : ""}`,
        "aria-pressed": String(!filter.broker),
        onclick: () => {
          filter.broker = null;
          redraw();
        },
      },
      "All",
    ),
    ...WIKI_BROKERS.map((b: WikiBroker) =>
      pill(b, counts.brokers.get(b) ?? 0, filter.broker === b, () => {
        filter.broker = filter.broker === b ? null : b;
        redraw();
      }),
    ),
  );

  const equityNote =
    filter.sector === "Equities & Sectors"
      ? note("Individual stocks aren't listed one by one here — search any ticker above or use the Screener below.", "info")
      : null;

  const body = showingAll
    ? items.length
      ? h(
          "div",
          { class: "mw-grid" },
          ...items.map((inst) => wikiCard(inst, filter, detail, redraw)),
        )
      : note("No wiki instruments match these filters. Clear a facet or use Search above to look up any ticker.")
    : h(
        "div",
        { class: "mw-browse-bar" },
        h(
          "button",
          {
            type: "button",
            class: "mini mw-browse-all",
            onclick: () => {
              setShowAll(true);
              redraw();
            },
          },
          `Browse all ${items.length} instruments`,
        ),
      );

  clear(
    host,
    crumbs,
    showingAll ? h("div", { class: "mw-facets" }, underlyingRow, brokerRow) : null,
    equityNote,
    body,
  );
}

function wikiCard(
  inst: WikiInstrument,
  filter: WikiFilter,
  detail: HTMLElement,
  redraw: () => void,
): HTMLElement {
  const tags = h(
    "div",
    { class: "mw-tags" },
    h(
      "button",
      {
        type: "button",
        class: "mw-tag",
        title: `Filter sector: ${inst.sector}`,
        onclick: () => {
          filter.sector = inst.sector;
          redraw();
        },
      },
      inst.sector,
    ),
    h(
      "button",
      {
        type: "button",
        class: "mw-tag topic",
        title: `Pivot to all ${inst.underlying} instruments`,
        onclick: () => {
          filter.sector = null;
          filter.vehicle = null;
          filter.underlying = inst.underlying;
          redraw();
        },
      },
      inst.underlying,
    ),
    ...inst.vehicles.map((v) =>
      h(
        "button",
        {
          type: "button",
          class: "mw-tag veh",
          title: `Filter vehicle: ${v}`,
          onclick: () => {
            filter.vehicle = v;
            redraw();
          },
        },
        v,
      ),
    ),
  );
  const actions = h(
    "div",
    { class: "mw-actions" },
    h(
      "button",
      {
        type: "button",
        class: "button",
        onclick: () => {
          void show(inst.symbol, inst.secType, detail, true, inst);
          detail.scrollIntoView?.({ block: "nearest" });
        },
      },
      inst.secType === "STK" || inst.secType === "CRYPTO" ? "Chart & Quote" : "Inspect",
    ),
    inst.secType === "STK"
      ? h("a", { href: `/ticket?symbol=${encodeURIComponent(inst.symbol)}`, class: "button", "data-nav": "1" }, "Trade")
      : inst.secType === "CRYPTO"
        ? h("a", { href: `/ticket?symbol=${encodeURIComponent(inst.symbol)}&asset=crypto`, class: "button", "data-nav": "1" }, "Trade")
        : null,
    inst.secType === "STK"
      ? h("a", { href: `/options?symbol=${encodeURIComponent(inst.symbol)}`, class: "button", "data-nav": "1" }, "Options")
      : null,
    inst.chartProxy
      ? h(
          "button",
          {
            type: "button",
            class: "button",
            onclick: () => {
              void show(inst.chartProxy!, "STK", detail, true, findWikiBySymbol(inst.chartProxy!));
              detail.scrollIntoView?.({ block: "nearest" });
            },
          },
          `Proxy ${inst.chartProxy}`,
        )
      : null,
    inst.kalshiQuery
      ? h("a", { href: "/kalshi", class: "button", "data-nav": "1" }, "Kalshi ↗")
      : null,
  );
  return h(
    "article",
    { class: "mw-row" },
    h(
      "div",
      { class: "mw-row-top" },
      h(
        "button",
        {
          type: "button",
          class: "link mw-sym",
          onclick: () => void show(inst.symbol, inst.secType, detail, true, inst),
        },
        h("strong", {}, inst.symbol),
      ),
      h("span", { class: "mw-name" }, inst.name),
      h("span", { class: "small dim mw-exch" }, inst.exchange),
    ),
    tags,
    h("p", { class: "small dim mw-spec" }, `${inst.contractSpec} · ${inst.hours}`),
    h("p", { class: "small mw-brokers" }, `Venues: ${inst.brokers.join(", ")}`),
    actions,
  );
}

async function search(q: string, results: HTMLElement, detail: HTMLElement) {
  const trimmed = q.trim();
  if (!trimmed) return;
  clear(results, note("Searching…"));
  const r = await get(`/api/market/search?q=${encodeURIComponent(trimmed)}`);
  const err = errorOf(r) ?? r.data?.problem;
  if (err) {
    if (isOfflineProblem(r.data, String(err))) {
      const wikiMatches = filterWiki({ ...EMPTY_WIKI_FILTER, query: trimmed }).slice(0, 8);
      const upper = trimmed.toUpperCase();
      const looksTicker = /^[A-Z0-9./$-]{1,16}$/.test(upper) && !upper.includes("..");
      const items: HTMLElement[] = wikiMatches.map((m) =>
        h(
          "li",
          {},
          h(
            "button",
            { type: "button", class: "link", onclick: () => show(m.symbol, m.secType, detail, true, m) },
            h("strong", {}, m.symbol),
            ` ${m.vehicles.join("/")}, ${m.sector} · ${m.underlying}`,
            h("span", { class: "dim" }, ` ${m.name}`),
          ),
        ),
      );
      if (looksTicker && !wikiMatches.some((m) => m.symbol.toUpperCase() === upper)) {
        items.unshift(
          h(
            "li",
            {},
            h(
              "button",
              { type: "button", class: "link", onclick: () => show(upper, guessSecType(upper), detail) },
              h("strong", {}, `Open ${upper}`),
              " (Chart & Quote)",
            ),
          ),
        );
      }
      say("market.wiki-only", "IBKR does not answer: Market searches its own list of instruments, and any symbol opens by its name.");
      return clear(
        results,
        items.length ? h("ul", { class: "matches" }, ...items) : null,
      );
    }
    return clear(results, note(err, "bad"));
  }
  if (!r.data.matches.length) {
    const wikiMatches = filterWiki({ ...EMPTY_WIKI_FILTER, query: trimmed }).slice(0, 8);
    if (wikiMatches.length) {
      return clear(
        results,
        note(`No broker match for "${trimmed}" — showing Instrument Wiki matches.`),
        h(
          "ul",
          { class: "matches" },
          ...wikiMatches.map((m) =>
            h(
              "li",
              {},
              h(
                "button",
                { type: "button", class: "link", onclick: () => show(m.symbol, m.secType, detail, true, m) },
                h("strong", {}, m.symbol),
                ` ${m.vehicles.join("/")}, ${m.underlying}`,
                h("span", { class: "dim" }, ` ${m.name}`),
              ),
            ),
          ),
        ),
      );
    }
    const upper = trimmed.toUpperCase();
    const looksTicker = /^[A-Z0-9./$-]{1,16}$/.test(upper) && !upper.includes("..");
    if (looksTicker) {
      return clear(
        results,
        note(`No broker match for "${trimmed}".`),
        h(
          "ul",
          { class: "matches" },
          h(
            "li",
            {},
            h(
              "button",
              { type: "button", class: "link", onclick: () => show(upper, guessSecType(upper), detail) },
              h("strong", {}, `Open ${upper}`),
              " (Chart & Quote)",
            ),
          ),
        ),
      );
    }
    return clear(results, note(`IBKR lists nothing under "${trimmed}".`));
  }
  clear(
    results,
    h(
      "ul",
      { class: "matches" },
      ...r.data.matches.map((m: any) =>
        h(
          "li",
          {},
          h(
            "button",
            { type: "button", class: "link", onclick: () => show(m.symbol, m.sec_type, detail) },
            h("strong", {}, m.symbol),
            ` ${m.kind}, ${m.exchange} ${m.currency}`,
            m.description ? h("span", { class: "dim" }, ` ${m.description}`) : null,
          ),
        ),
      ),
    ),
    h("p", { class: "dim small" }, r.data.src),
  );
}

async function show(symbol: string, secType: string, detail: HTMLElement, mine = true, wikiInst?: WikiInstrument) {
  const wiki = wikiInst ?? findWikiBySymbol(symbol);
  if (detail.isConnected) setParams({ symbol, sec: secType === "STK" ? null : secType });
  setTitle(`${symbol} · Market`);
  if (mine) link?.share(symbol);
  clear(detail, note(`Reading ${symbol}…`));
  const r = await get(`/api/market/info?symbol=${encodeURIComponent(symbol)}&sec_type=${encodeURIComponent(secType)}`);
  const err = errorOf(r);
  if (err) return clear(detail, note(err, "bad"));
  const d = r.data;
  const q = d.quote;
  // drawings: begin
  view?.dispose();
  const chartable = d.sec_type === "STK" || d.sec_type === "CRYPTO";
  if (chartable) void loadGlobalChartSettings();
  const [schwab, webull, moomoo, alpaca] = chartable
    ? await Promise.all([
        schwabStatus(),
        typeof webullStatus === "function" ? webullStatus() : Promise.resolve(undefined),
        typeof moomooStatus === "function" ? moomooStatus() : Promise.resolve(undefined),
        typeof alpacaStatus === "function" ? alpacaStatus() : Promise.resolve(undefined),
      ])
    : [undefined, undefined, undefined, undefined];
  view = chartable ? chartView({ schwab, webull, moomoo, alpaca, state: chartStateOf(params()), onState: (s) => detail.isConnected && setParams(chartParams(s)) }) : null;
  if (view && q) view.setStaticQuote?.({ ...q, symbol: d.symbol });
  // drawings: end
  box?.stop();
  mktBadge?.dispose();
  mktBadge = d?.symbol ? tradingHoursBadge(() => d.symbol, { kind: () => d.kind ?? d.sec_type, phase: () => d.quote?.phase }) : null;
  box = view && d.sec_type === "STK" ? orderBox({ view, symbol: d.symbol, ownPoll: true, told }) : null;
  const chooserHost = h("div", {});
  const side = (s: "BUY" | "SELL") =>
    h(
      "button",
      {
        type: "button",
        class: `button ${s === "BUY" ? "buy" : "sell"}`,
        "aria-label": `${s === "BUY" ? "Buy" : "Sell"} ${d.symbol}: open the order box beside the chart`,
        onclick: async () => {
          if (!view || !box) return;
          if (view.source() !== "schwab") return box.open(s);
          const lv = await get("/api/live");
          clear(chooserHost, orderChooser(s, d.symbol, lv.data?.modes?.me?.mode, () => clear(chooserHost), () => box?.open(s)));
        },
      },
      `${s === "BUY" ? "▲" : "▼"} ${s}`,
    );
  const rel = wiki ? relatedInstruments(wiki) : null;
  const relBlock =
    wiki && rel && (rel.sameUnderlying.length || rel.sameVehicle.length)
      ? h(
          "div",
          { class: "mw-related" },
          rel.sameUnderlying.length
            ? h(
                "div",
                { class: "mw-rel-row" },
                h("span", { class: "label" }, `${wiki.underlying} — other vehicles`),
                ...rel.sameUnderlying.map((x) =>
                  h(
                    "button",
                    {
                      type: "button",
                      class: "mw-pill",
                      onclick: () => void show(x.symbol, x.secType, detail, true, x),
                    },
                    `${x.symbol} · ${x.vehicles.join("/")}`,
                  ),
                ),
              )
            : null,
          rel.sameVehicle.length
            ? h(
                "div",
                { class: "mw-rel-row" },
                h("span", { class: "label" }, `Other ${wiki.vehicles[0]} instruments`),
                ...rel.sameVehicle.map((x) =>
                  h(
                    "button",
                    {
                      type: "button",
                      class: "mw-pill",
                      onclick: () => void show(x.symbol, x.secType, detail, true, x),
                    },
                    `${x.symbol} · ${x.underlying}`,
                  ),
                ),
              )
            : null,
        )
      : null;
  const cryptoTradeLink =
    d.sec_type === "CRYPTO"
      ? h("a", { href: `/ticket?symbol=${encodeURIComponent(d.symbol)}&asset=crypto`, class: "button buy", "data-nav": "1" }, `Trade ${d.symbol}`)
      : null;
  if (d.excluded) say(keyOf("exclusion", d.excluded), `${d.symbol} is on your exclusion list "${d.excluded}". The bots stay out of it; on the ticket you may still go ahead.`);
  // A price that is not of this moment is dim with a mark; its words are behind a press.
  const live = q.state === "live";
  const priced = [q.last, q.bid, q.ask].some((x) => typeof x === "number");
  if (!live && priced) say("quote.delayed", `${d.symbol}: ${q.words}`);
  const said = (x: unknown) => num(price(x as number), `${q.words} ${q.src ?? ""}`, live || typeof x !== "number" ? "" : "is-old");
  // drawings: begin
  const chart =
    view && box
      ? panel(`Chart · ${d.symbol}`, chooserHost, h("div", { class: "cv-trade" }, view.el, box.el))
      : view
        ? panel(`Chart · ${d.symbol}`, view.el)
        : null;
  if (view) view.menus.append(h("span", { class: "cv-sides" }, ...(box ? [side("BUY"), side("SELL"), box.at] : [cryptoTradeLink])));
  // drawings: end
  if (chart) {
    chartFirst();
    chart.classList.add("mw-chart");
    fromTop(chart, view!.el, "--mw-top");
  }
  clear(
    detail,
    chart,
    panel(
      `${d.symbol}${d.name || wiki?.name ? " · " + (d.name ?? wiki?.name) : ""}`,
      h(
        "div",
        { class: "fields" },
        field("What it is", num(d.kind, d.details_src)),
        mktBadge ? field("Market", mktBadge.el) : null,
        field("Last", said(q.last)),
        field("Bid", said(q.bid)),
        field("Ask", said(q.ask)),
        field("Close", num(price(q.close), q.src)),
        wiki ? field("Contract spec", wiki.contractSpec) : null,
        wiki ? field("Session hours", wiki.hours) : null,
        wiki ? field("Venues", wiki.brokers.join(", ")) : null,
        d.excluded ? field("Exclusion list", h("span", { class: "warn" }, d.excluded)) : null,
      ),
      priced ? null : note(q.words, "bad"),
      wiki ? h("p", { class: "dim small" }, wiki.summary) : null,
      h("h3", {}, "Who can trade it"),
      d.brokers?.alpaca ? h("p", {}, d.brokers.alpaca) : null,
      d.brokers?.webull ? h("p", {}, d.brokers.webull) : null,
      d.brokers?.schwab ? h("p", {}, d.brokers.schwab) : null,
      d.brokers?.ibkr ? h("p", {}, d.brokers.ibkr) : null,
      d.brokers?.kalshi ? h("p", { class: "dim" }, d.brokers.kalshi) : null,
      h(
        "div",
        { class: "mw-actions" },
        d.ticket === "yes"
          ? h(
              "a",
              {
                href: d.sec_type === "CRYPTO" ? `/ticket?symbol=${encodeURIComponent(d.symbol)}&asset=crypto` : `/ticket?symbol=${encodeURIComponent(d.symbol)}`,
                class: "button",
                "data-nav": "1",
              },
              `Trade ${d.symbol}`,
            )
          : h("span", { class: "coming" }, "Ticket: coming"),
        d.sec_type === "STK" ? h("a", { href: `/options?symbol=${encodeURIComponent(d.symbol)}`, class: "button", "data-nav": "1" }, "Options") : null,
        wiki?.chartProxy && d.sec_type !== "STK"
          ? h(
              "button",
              {
                type: "button",
                class: "button",
                onclick: () => void show(wiki.chartProxy!, "STK", detail, true, findWikiBySymbol(wiki.chartProxy!)),
              },
              `Chart proxy (${wiki.chartProxy})`,
            )
          : null,
        wiki?.kalshiQuery ? h("a", { href: "/kalshi", class: "button", "data-nav": "1" }, "Open on Kalshi ↗") : null,
      ),
      relBlock,
    ),
  );
  if (view) void view.show(d.symbol).then(() => box?.refresh());
}

function screenerPanel(detail: HTMLElement): HTMLElement {
  const rule = h("input", { type: "search", placeholder: "top gainers, price under $50, market cap over 2B", "aria-label": "Screen rules", maxlength: "300" }) as HTMLInputElement;
  const out = h("div", {});
  const form = h(
    "form",
    {
      class: "search",
      onsubmit: async (e: Event) => {
        e.preventDefault();
        if (!rule.value.trim()) return;
        clear(out, note("Asking IBKR's scanner…"));
        const r = await get(`/api/screener?rule=${encodeURIComponent(rule.value.trim())}`);
        const err = errorOf(r);
        if (err) {
          if (isOfflineProblem(r.data, String(err))) {
            return clear(out, h("span", { class: "mw-ibkr-badge dim", title: String(err) }, "IBKR: offline"));
          }
          return clear(out, note(err, "bad"));
        }
        const d = r.data;
        clear(
          out,
          h("p", { class: "dim small" }, num(`${d.scan_code} · ${d.used.map((u: any) => `${u.code} ${u.value}`).join(" · ")}`, d.src)),
          ...(d.dropped ?? []).map((x: any) => note(`Dropped "${x.words}": ${x.why}.`, "warn")),
          d.rows.length
            ? h("ul", { class: "matches" }, ...d.rows.map((x: any) => h("li", {}, h("button", { type: "button", class: "link", onclick: () => show(x.symbol, "STK", detail) }, x.symbol), ` ${x.name}`)))
            : note("Nothing matched."),
          d.excluded_by_checklist?.length ? h("div", {}, h("strong", {}, "Excluded by checklist"), h("ul", { class: "small" }, ...d.excluded_by_checklist.map((x: any) => h("li", {}, `${x.symbol} ${x.name} — ${x.line}`)))) : null,
        );
      },
    },
    rule,
    h("button", { type: "submit" }, "Screen"),
  );
  return panel("Screener", form, hint("IBKR scanner in plain words (defaults: price > $5, avg vol > 500k). List only, never a trade call.", "the screener"), out);
}
