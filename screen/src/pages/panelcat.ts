import { h, clear } from "../ui";
import { openWindow, withParams } from "../windows";
import {
  PANELS_MAX,
  PANEL_GROUPS,
  REGISTRY,
  TABS_MAX,
  TRACKS_MAX,
  activeTabOf,
  sampleFrame,
  totalPanels,
  type Area,
  type BrokerAvailability,
  type CostContext,
  type LayoutDoc,
  type PanelCost,
  type PanelGroup,
  type PanelType,
  type SourceKey,
} from "../layouts";

export interface CatalogItem {
  id: string;
  wired?: PanelType;
  title: string;
  group: PanelGroup;
  description: string;
  sources: SourceKey[];
  sourceLabel: string;
  unwiredNeeds?: string;
  many: boolean;
  popPath: string | null;
  cost: (state: Record<string, unknown>, ctx?: CostContext) => PanelCost[];
  preview: () => HTMLElement;
}

function tableSample(head: string, cols: string[], rows: [string, string, string, ("up" | "down" | "")?][]): () => HTMLElement {
  return () =>
    sampleFrame(
      head,
      h(
        "table",
        { class: "dense" },
        h("thead", {}, h("tr", {}, ...cols.map((c, i) => h("th", { class: i > 0 ? "r" : null }, c)))),
        h(
          "tbody",
          {},
          ...rows.map(([a, b, c, dir]) =>
            h(
              "tr",
              {},
              h("td", { class: "sym" }, a),
              h("td", { class: "r num" }, b),
              h("td", { class: `r ${dir ?? "dim"}` }, c),
            ),
          ),
        ),
      ),
    );
}

function linesSample(head: string, lines: [string, string, ("up" | "down" | "cyan" | "")?][]): () => HTMLElement {
  return () =>
    sampleFrame(
      head,
      ...lines.map(([k, v, cls]) =>
        h(
          "div",
          { class: "cat-kv small" },
          h("span", { class: "dim" }, k),
          h("span", { class: cls || "sym" }, v),
        ),
      ),
    );
}

function wiredItem(id: PanelType, sourceLabel: string): CatalogItem {
  const r = REGISTRY[id];
  return {
    id: r.id,
    wired: id,
    title: r.title,
    group: r.group,
    description: r.description,
    sources: r.sources,
    sourceLabel,
    many: r.many,
    popPath: r.popPath,
    cost: r.cost,
    preview: r.preview,
  };
}

export const CATALOG_ITEMS: readonly CatalogItem[] = [
  wiredItem("chart", "Schwab / IBKR"),
  {
    id: "options",
    title: "Option Chain",
    group: "QUOTE",
    description: "Calls and puts by expiration (read-only).",
    sources: ["schwab"],
    sourceLabel: "Schwab chains",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/w/options",
    cost: () => [{ broker: "schwab", readsPerMin: 12, dedupKey: "schwab:options", words: "Option chain refresh (every 5 s)" }],
    preview: tableSample("OPTION CHAIN · SPY", ["CALL BID/ASK", "STRIKE", "PUT BID/ASK"], [
      ["4.10 / 4.15", "595", "1.20 / 1.24", "up"],
      ["1.85 / 1.90", "600", "3.90 / 3.95", "down"],
    ]),
  },
  wiredItem("level2", "Moomoo L2 + quotes"),
  {
    id: "tape",
    title: "Time & Sales",
    group: "QUOTE",
    description: "Live trade prints.",
    sources: ["schwab"],
    sourceLabel: "Schwab streamer",
    unwiredNeeds: "Schwab streamer probe",
    many: false,
    popPath: null,
    cost: () => [],
    preview: tableSample("TIME & SALES · NVDA", ["TIME", "PRICE", "SIZE"], [
      ["09:31:04", "138.42", "▲ 200", "up"],
      ["09:31:03", "138.40", "▼ 100", "down"],
    ]),
  },
  {
    id: "stats",
    title: "Key Statistics",
    group: "QUOTE",
    description: "Cap, float, P/E, yield, 52w range, avg vol.",
    sources: ["schwab"],
    sourceLabel: "Schwab fundamentals",
    unwiredNeeds: "Step 7B stats feed",
    many: false,
    popPath: null,
    cost: () => [{ broker: "schwab", readsPerMin: 1, dedupKey: "schwab:stats", words: "Cached fundamentals (10-min TTL)" }],
    preview: linesSample("KEY STATISTICS · AAPL", [
      ["MKT CAP", "$3.42T"],
      ["52W RANGE", "164.08 – 237.23"],
      ["AVG VOL 10D", "44.2M"],
    ]),
  },
  {
    id: "quotes",
    title: "Quotes",
    group: "QUOTE",
    description: "Bid, ask, last, range and change.",
    sources: ["schwab"],
    sourceLabel: "Schwab / IBKR quote",
    unwiredNeeds: "quote card wrapper",
    many: true,
    popPath: null,
    cost: () => [],
    preview: linesSample("QUOTES · QQQ", [
      ["LAST", "512.30 ▲ 0.84%", "up"],
      ["BID / ASK", "512.29 × 512.31"],
      ["DAY RANGE", "508.10 – 513.00"],
    ]),
  },
  {
    id: "events",
    title: "Events",
    group: "QUOTE",
    description: "Earnings, dividends and splits.",
    sources: [],
    sourceLabel: "Events feed",
    unwiredNeeds: "corporate events feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("EVENTS · MSFT", [
      ["NEXT EARNINGS", "Jan 28 after close"],
      ["EX-DIVIDEND", "Feb 20 · $0.83"],
    ]),
  },
  {
    id: "volanalysis",
    title: "Volume Analysis",
    group: "QUOTE",
    description: "Volume by price level.",
    sources: [],
    sourceLabel: "Tick volume feed",
    unwiredNeeds: "trade-by-price feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("VOLUME ANALYSIS · SPY", [
      ["598.00 – 598.50", "1.8M sh · ▲ 62% buy", "up"],
      ["597.50 – 598.00", "2.4M sh · POC", "cyan"],
    ]),
  },
  {
    id: "noii",
    title: "NOII Imbalance",
    group: "QUOTE",
    description: "Open/close auction imbalance.",
    sources: [],
    sourceLabel: "Exchange imbalance feed",
    unwiredNeeds: "auction imbalance feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("NOII IMBALANCE · QQQ", [
      ["PAIRED", "420,000 sh"],
      ["IMBALANCE", "▲ +65,000 BUY", "up"],
    ]),
  },
  {
    id: "optstats",
    title: "Options Stats",
    group: "QUOTE",
    description: "Put/call ratio, volume, OI and IV percentile.",
    sources: ["schwab"],
    sourceLabel: "Schwab options summary",
    unwiredNeeds: "options stats feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("OPTIONS STATS · NVDA", [
      ["PUT / CALL VOL", "0.64 · ▲ CALL HEAVY", "up"],
      ["IV RANK", "41% · 30D IV 48.2%"],
    ]),
  },
  {
    id: "optcalc",
    title: "Options Calculator",
    group: "QUOTE",
    description: "Option value and Greeks calculator.",
    sources: [],
    sourceLabel: "Local Black-Scholes",
    unwiredNeeds: "options pricing tool",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("OPTIONS CALCULATOR", [
      ["THEO VALUE", "$4.18 · DELTA +0.52"],
      ["THETA / VEGA", "-$0.14 / +$0.22"],
    ]),
  },
  {
    id: "volatility",
    title: "Volatility (IV vs RV)",
    group: "QUOTE",
    description: "30-day implied vs realized volatility.",
    sources: [],
    sourceLabel: "IV history feed",
    unwiredNeeds: "historical IV series",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("VOLATILITY · SPY", [
      ["30D IMPLIED", "14.8%"],
      ["30D REALIZED", "11.9% · +2.9 pts spread"],
    ]),
  },
  {
    id: "netprem",
    title: "Net Premium Flow",
    group: "QUOTE",
    description: "Intraday call vs put premium flow.",
    sources: [],
    sourceLabel: "Options trade tape",
    unwiredNeeds: "options trade tape",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("NET PREMIUM FLOW · QQQ", [
      ["CALL NET", "▲ +$18.4M", "up"],
      ["PUT NET", "▼ -$9.1M", "down"],
    ]),
  },

  wiredItem("orders", "Local store + IBKR"),
  wiredItem("books", "Local store"),
  {
    id: "reportcard",
    title: "Report Card",
    group: "TRADE",
    description: "Checklist, grades and weekly win/loss.",
    sources: [],
    sourceLabel: "Local journal tables",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/w/reportcard",
    cost: () => [],
    preview: linesSample("REPORT CARD", [
      ["WEEKLY GRADE", "A- · 4 green days"],
      ["CHECKLIST", "5 / 5 rules followed"],
    ]),
  },
  {
    id: "strategies",
    title: "Strategies (read-only)",
    group: "TRADE",
    description: "Read-only bot status (F4 Strategies).",
    sources: [],
    sourceLabel: "Local engine settings",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/w/strategies",
    cost: () => [],
    preview: tableSample("STRATEGIES · READ ONLY", ["STRATEGY", "MODE", "STATE"], [
      ["BOT1", "PAPER", "AUTO · READY", "cyan" as any],
      ["BOT1_AI", "PAPER", "ALERTS · READY", ""],
    ]),
  },
  {
    id: "ladder",
    title: "Price Ladder",
    group: "TRADE",
    description: "DOM price ladder (not yet enabled).",
    sources: ["webull_data"],
    sourceLabel: "Level 2 + ticket engine",
    unwiredNeeds: "Level 2 + money build",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("PRICE LADDER · LATER BUILD", [
      ["138.45", "ASK 500"],
      ["138.40", "BID 400 · NO CLICK-TO-TRADE YET"],
    ]),
  },

  wiredItem("news", "Local store (SEC + wires)"),
  {
    id: "research",
    title: "Research",
    group: "STOCK",
    description: "Backtests, filing notes and research runs.",
    sources: [],
    sourceLabel: "Local research store",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/w/research",
    cost: () => [],
    preview: linesSample("RESEARCH · GLDM", [
      ["200D TREND RULE", "▲ PASS · Sharpe 1.24", "up"],
      ["LAST RUN", "Saved in research table"],
    ]),
  },
  {
    id: "orderflow",
    title: "Order Flow",
    group: "STOCK",
    description: "Block vs small-lot buy/sell flow.",
    sources: [],
    sourceLabel: "Tick trade feed",
    unwiredNeeds: "tick trade feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("ORDER FLOW · NVDA", [
      ["LARGE BLOCKS", "▲ +$42.0M inflow", "up"],
      ["SMALL LOTS", "▼ -$6.3M outflow", "down"],
    ]),
  },
  {
    id: "shortint",
    title: "Short Interest",
    group: "STOCK",
    description: "Short interest, % of float and days to cover.",
    sources: [],
    sourceLabel: "Short interest feed",
    unwiredNeeds: "short interest feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("SHORT INTEREST · GME", [
      ["SHARES SHORT", "34.1M (11.2% float)"],
      ["DAYS TO COVER", "3.8 days"],
    ]),
  },
  {
    id: "profile",
    title: "Profile & Fundamentals",
    group: "STOCK",
    description: "Sector, industry, float and financials.",
    sources: ["schwab"],
    sourceLabel: "Schwab fundamentals",
    unwiredNeeds: "Step 7B fundamentals",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("PROFILE · AAPL", [
      ["SECTOR", "Technology · NASDAQ"],
      ["GROSS MARGIN", "46.2% · ROE 147%"],
    ]),
  },
  {
    id: "corpactions",
    title: "Corporate Actions",
    group: "STOCK",
    description: "Splits, shelf offerings and S-3/424B5.",
    sources: [],
    sourceLabel: "SEC filings + corporate actions",
    unwiredNeeds: "corporate actions feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("CORPORATE ACTIONS", [
      ["SPLIT HISTORY", "10-for-1 (Jun 2024)"],
      ["ACTIVE SHELF", "None flagged"],
    ]),
  },
  {
    id: "related",
    title: "Related Symbols",
    group: "STOCK",
    description: "Sector ETF and peer tickers.",
    sources: [],
    sourceLabel: "Peer group table",
    unwiredNeeds: "peer group data",
    many: false,
    popPath: null,
    cost: () => [],
    preview: tableSample("RELATED SYMBOLS · NVDA", ["PEER", "LAST", "CHG"], [
      ["AMD", "141.20", "▲ 1.4%", "up"],
      ["SMH", "252.80", "▲ 0.9%", "up"],
    ]),
  },
  {
    id: "tradingrules",
    title: "Trading Rules",
    group: "STOCK",
    description: "Exclusions, SSR, halt code and hours.",
    sources: [],
    sourceLabel: "Exclusions + venue rules",
    unwiredNeeds: "venue rule table",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("TRADING RULES · GLDM", [
      ["EXCLUSION LIST", "Allowed"],
      ["HOURS", "Pre 04:00 · Reg 09:30–16:00 · Post 20:00"],
    ]),
  },

  wiredItem("watchlist", "Webull / Schwab / IBKR"),
  wiredItem("trade", "Webull / Alpaca / Schwab / IBKR"),
  wiredItem("bots", "Live bots + Research"),
  wiredItem("askj", "Claude + local store"),
  {
    id: "screener",
    title: "Screener",
    group: "GENERAL",
    description: "IBKR plain-word stock screener.",
    sources: ["ibkr"],
    sourceLabel: "IBKR scanner",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/w/screener",
    cost: () => [{ broker: "ibkr", readsPerMin: 1, dedupKey: "ibkr:screener", words: "Manual screener query" }],
    preview: tableSample("SCREENER · TOP GAINERS", ["SYMBOL", "EXCH", "NOTE"], [
      ["PLTR", "NASDAQ", "Vol > 1M · > $5"],
      ["IONQ", "NYSE", "Vol > 1M · > $5"],
    ]),
  },
  {
    id: "watches",
    title: "Watches (Alerts)",
    group: "GENERAL",
    description: "Price watches and alerts (F8).",
    sources: [],
    sourceLabel: "Local watches table",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/w/watches",
    cost: () => [],
    preview: linesSample("WATCHES (ALERTS)", [
      ["GLDM < $71.00", "ACTIVE · NOTIFY"],
      ["QQQ > $515.00", "ACTIVE · NOTIFY"],
    ]),
  },
  {
    id: "notes",
    title: "Notes",
    group: "GENERAL",
    description: "Local plain-text scratchpad.",
    sources: [],
    sourceLabel: "Local workspace_notes table",
    unwiredNeeds: "Step 7A notes table",
    many: true,
    popPath: "/w/notes",
    cost: () => [],
    preview: linesSample("NOTES · SPY", [
      ["NOTE", "Watch 598.50 pre-market high; wait for 5m close."],
    ]),
  },
  {
    id: "clock",
    title: "Clock",
    group: "GENERAL",
    description: "NY/local time, session phase and bell countdown.",
    sources: [],
    sourceLabel: "Server calendar (/api/clock)",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/w/clock",
    cost: () => [],
    preview: linesSample("CLOCK · 23/5 SESSION", [
      ["NEW YORK", "10:42:15 · REGULAR OPEN", "up"],
      ["CLOSES IN", "05:17:45 (16:00 ET)"],
    ]),
  },
  {
    id: "optscreener",
    title: "Option Screener",
    group: "GENERAL",
    description: "Filter chains by IV rank, vol/OI and DTE.",
    sources: ["schwab"],
    sourceLabel: "Options scan feed",
    unwiredNeeds: "options scan feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("OPTION SCREENER", [
      ["FILTER", "DTE 7–45 · Vol > 2,000"],
      ["SAMPLE HIT", "SPY 600C · IV 14.5%"],
    ]),
  },

  {
    id: "market",
    title: "Market Overview",
    group: "MARKET",
    description: "Symbol lookup and quote status (F2).",
    sources: [],
    sourceLabel: "IBKR / Schwab info",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/market",
    cost: () => [],
    preview: linesSample("MARKET OVERVIEW", [
      ["SPY", "598.40 ▲ 0.54% · ETF", "up"],
      ["QQQ", "512.30 ▲ 0.84% · ETF", "up"],
    ]),
  },
  {
    id: "scanner",
    title: "Scanner (5 Pillars)",
    group: "MARKET",
    description: "5 Pillars momentum & reversal scanner.",
    sources: ["schwab"],
    sourceLabel: "Scanner engine (/api/scanner)",
    unwiredNeeds: "Step 7A panel wrapper",
    many: false,
    popPath: "/scanner",
    cost: () => [],
    preview: tableSample("SCANNER · 5 PILLARS", ["SYM", "CHG%", "RVOL"], [
      ["ABCD", "▲ +24.5%", "6.4x · 5/5", "up"],
      ["EFGH", "▲ +14.2%", "3.8x · 4/5", "up"],
    ]),
  },
  {
    id: "movers",
    title: "Top Gainers / Losers & Most Active",
    group: "MARKET",
    description: "Top movers and volume leaders.",
    sources: ["schwab"],
    sourceLabel: "Schwab movers (30 s cache)",
    unwiredNeeds: "Step 7B movers feed",
    many: false,
    popPath: null,
    cost: () => [{ broker: "schwab", readsPerMin: 2, dedupKey: "schwab:movers", words: "Movers cached 30 s on Lane::Rest" }],
    preview: tableSample("TOP MOVERS", ["SYM", "LAST", "CHG%"], [
      ["SMCI", "44.10", "▲ +9.2%", "up"],
      ["INTC", "21.05", "▼ -3.4%", "down"],
    ]),
  },
  {
    id: "highlow",
    title: "52-Week High/Low",
    group: "MARKET",
    description: "Symbols near 52-week highs/lows.",
    sources: ["schwab"],
    sourceLabel: "Derived from Schwab quotes",
    unwiredNeeds: "Step 7B 52-week feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: tableSample("52-WEEK HIGH / LOW", ["SYM", "LAST", "52W"], [
      ["COST", "988.00", "▲ NEW 52W HIGH", "up"],
      ["BA", "142.10", "▼ NEAR 52W LOW", "down"],
    ]),
  },
  {
    id: "heatmap",
    title: "Sector Heat Map",
    group: "MARKET",
    description: "Sector ETF tiles.",
    sources: ["schwab"],
    sourceLabel: "Batched Schwab quotes (30 s cache)",
    unwiredNeeds: "Step 7B sector quotes",
    many: false,
    popPath: null,
    cost: () => [{ broker: "schwab", readsPerMin: 2, dedupKey: "schwab:heatmap", words: "Sector ETF batch (30 s cache)" }],
    preview: tableSample("SECTOR HEAT MAP", ["ETF", "SECTOR", "CHG%"], [
      ["XLK", "Tech", "▲ +1.12%", "up"],
      ["XLE", "Energy", "▼ -0.65%", "down"],
    ]),
  },
  {
    id: "calendar",
    title: "Calendar",
    group: "MARKET",
    description: "Upcoming earnings and macro events.",
    sources: [],
    sourceLabel: "Calendar feed",
    unwiredNeeds: "calendar feed",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("CALENDAR", [
      ["WED 08:30 ET", "CPI YoY"],
      ["THU 16:05 ET", "AVGO Earnings"],
    ]),
  },
  {
    id: "markets_extra",
    title: "Index / Futures / Crypto / 24H / IPO / Perps",
    group: "MARKET",
    description: "Indices, futures, 24H, IPOs and perps.",
    sources: [],
    sourceLabel: "Multi-asset feeds (planned)",
    unwiredNeeds: "multi-asset feeds",
    many: false,
    popPath: null,
    cost: () => [],
    preview: linesSample("MULTI-ASSET · PLANNED", [
      ["INDICES", "SPX · NDX · RUT"],
      ["PERPS / 24H", "Planned follow-up"],
    ]),
  },
];

export interface CatalogHost {
  doc(): LayoutDoc;
  activeAreaId(): string;
  symbol(): string;
  availability(): BrokerAvailability;
  budgetProblem(panel: PanelType, state: Record<string, unknown>, replaceAreaId?: string): string | null;
  budgetImpactWords(costs: PanelCost[]): string;
  hasPanel(panel: PanelType): { area: Area; tabIndex: number } | null;
  jumpToPanel(panel: PanelType): Promise<void>;
  addAsTab(areaId: string, panel: PanelType): Promise<string | null>;
  addAsSplit(areaId: string, panel: PanelType): Promise<string | null>;
  popHrefFor(panel: PanelType): string | null;
  workspaceId?(): string;
}

export function itemNeeds(item: CatalogItem, avail: BrokerAvailability): string | null {
  if (item.unwiredNeeds) return item.unwiredNeeds;
  if (item.wired) {
    const check = REGISTRY[item.wired].available(avail);
    if (!check.ok) return check.needs ?? "data source";
  }
  for (const s of item.sources) {
    if (s === "schwab" && avail.schwabSignedIn === false) return "Schwab sign-in";
    if (s === "ibkr" && avail.ibkrConnected === false) return "IBKR Gateway";
    if (s === "webull_data" && !avail.webullConfigured) return "Webull Level 2 feed";
  }
  return null;
}

export function openPanelCatalog(host: CatalogHost, initialAreaId?: string): { close: () => void; el: HTMLElement } {
  const doc = host.doc();
  let targetAreaId = initialAreaId && doc.areas.some((a) => a.id === initialAreaId) ? initialAreaId : host.activeAreaId();
  let query = "";
  let selectedId = "chart";
  const expanded = new Set<PanelGroup>(PANEL_GROUPS);

  const back = h("div", { class: "lib-back cat-back" });
  const sayEl = h("p", { class: "cat-say", role: "status", "aria-live": "polite" });
  const say = (...parts: (Node | string)[]) => clear(sayEl, ...parts);

  const searchInput = h("input", {
    type: "search",
    class: "cat-search",
    placeholder: "Search panels (/ to focus)…",
    "aria-label": "Search panels",
    autocomplete: "off",
    spellcheck: "false",
  }) as HTMLInputElement;

  const leftList = h("div", { class: "cat-groups" });
  const rightPane = h("div", { class: "cat-detail" });

  function close() {
    back.remove();
  }

  function filteredItems(): CatalogItem[] {
    const q = query.trim().toLowerCase();
    if (!q) return [...CATALOG_ITEMS];
    return CATALOG_ITEMS.filter(
      (it) =>
        it.title.toLowerCase().includes(q) ||
        it.id.toLowerCase().includes(q) ||
        it.description.toLowerCase().includes(q) ||
        it.group.toLowerCase().includes(q) ||
        it.sourceLabel.toLowerCase().includes(q) ||
        (it.unwiredNeeds ?? "").toLowerCase().includes(q),
    );
  }

  function drawGroups() {
    const matches = filteredItems();
    if (matches.length && !matches.some((m) => m.id === selectedId)) {
      selectedId = matches[0].id;
    }
    const avail = host.availability();
    const searching = query.trim().length > 0;
    const sections: HTMLElement[] = [];

    for (const grp of PANEL_GROUPS) {
      const inGroup = matches.filter((m) => m.group === grp);
      if (searching && inGroup.length === 0) continue;
      const isOpen = searching || expanded.has(grp);
      const hdr = h(
        "button",
        {
          type: "button",
          class: "cat-acc-head",
          "aria-expanded": String(isOpen),
          "data-group": grp,
          onclick: () => {
            if (expanded.has(grp)) expanded.delete(grp);
            else expanded.add(grp);
            drawGroups();
          },
        },
        h("span", { class: "cat-arrow", "aria-hidden": "true" }, isOpen ? "▾" : "▸"),
        h("span", { class: "cat-grp-name" }, grp),
        h("span", { class: "dim small" }, String(inGroup.length)),
      );
      const ul = h(
        "ul",
        { class: "cat-items", hidden: !isOpen },
        ...inGroup.map((it) => {
          const needs = itemNeeds(it, avail);
          const onScreen = it.wired && !it.many ? host.hasPanel(it.wired) !== null : false;
          const sel = it.id === selectedId;
          return h(
            "li",
            { class: `cat-row${sel ? " sel" : ""}` },
            h(
              "button",
              {
                type: "button",
                class: "link cat-item-btn",
                "aria-current": sel ? "true" : null,
                "data-panel-id": it.id,
                onclick: () => {
                  selectedId = it.id;
                  say("");
                  drawGroups();
                  drawDetail();
                },
              },
              h("span", { class: needs ? "dim" : "sym" }, it.title),
              needs
                ? h("span", { class: "cat-needs" }, `needs: ${needs}`)
                : onScreen
                  ? h("span", { class: "cat-onscreen dim small" }, "on screen")
                  : null,
            ),
          );
        }),
      );
      sections.push(h("section", { class: "cat-acc" }, hdr, ul));
    }

    if (!sections.length) {
      clear(leftList, h("p", { class: "dim small" }, "No panels match that search."));
    } else {
      clear(leftList, ...sections);
    }
  }

  function canSplitArea(d: LayoutDoc, area: Area): string | null {
    if (totalPanels(d) >= PANELS_MAX) return `At most ${PANELS_MAX} panels in one layout.`;
    if (d.areas.length >= 16) return "At most 16 areas in one layout.";
    const canRight = area.colSpan >= 2 || d.cols.length < TRACKS_MAX;
    const canBottom = area.rowSpan >= 2 || d.rows.length < TRACKS_MAX;
    if (!canRight && !canBottom) return `Grid already has ${TRACKS_MAX} columns and ${TRACKS_MAX} rows.`;
    return null;
  }

  function drawDetail() {
    const item = CATALOG_ITEMS.find((x) => x.id === selectedId) ?? CATALOG_ITEMS[0];
    const d = host.doc();
    if (!d.areas.some((a) => a.id === targetAreaId)) targetAreaId = d.areas[0]?.id ?? "a1";
    const targetArea = d.areas.find((a) => a.id === targetAreaId) ?? d.areas[0];
    const avail = host.availability();
    const needs = itemNeeds(item, avail);
    const costs = item.cost({ symbol: host.symbol() }, { ...avail, defaultSymbol: host.symbol() });
    const impactWords = host.budgetImpactWords(costs);

    const already = item.wired && !item.many ? host.hasPanel(item.wired) !== null : false;
    const tabBudgetWhy = item.wired ? host.budgetProblem(item.wired, { symbol: host.symbol() }, targetArea?.id) : null;
    const addBudgetWhy = item.wired ? host.budgetProblem(item.wired, { symbol: host.symbol() }) : null;
    const tabsFullWhy = targetArea && targetArea.tabs.length >= TABS_MAX ? `Target area already has ${TABS_MAX} tabs.` : null;
    const panelsFullWhy = totalPanels(d) >= PANELS_MAX ? `At most ${PANELS_MAX} panels in one layout.` : null;
    const splitGridWhy = targetArea ? canSplitArea(d, targetArea) : "No target area.";

    const tabDisabledReason = needs
      ? `Needs: ${needs}.`
      : already
        ? "Already on screen."
        : tabBudgetWhy ?? panelsFullWhy ?? tabsFullWhy;

    const splitDisabledReason = needs
      ? `Needs: ${needs}.`
      : already
        ? "Already on screen."
        : addBudgetWhy ?? panelsFullWhy ?? splitGridWhy;

    const winHref = item.wired ? host.popHrefFor(item.wired) : item.popPath;
    const winDisabledReason = needs
      ? `Needs: ${needs}.`
      : !winHref
        ? "No single-panel window address for this panel."
        : addBudgetWhy;

    const areaSel = h(
      "select",
      {
        "aria-label": "Target area",
        onchange: () => {
          targetAreaId = areaSel.value;
          drawDetail();
        },
      },
      ...d.areas.map((a, idx) => {
        const t = activeTabOf(a);
        return h(
          "option",
          { value: a.id, selected: a.id === targetAreaId },
          `Area ${idx + 1}: ${REGISTRY[t.panel].name}${a.tabs.length > 1 ? ` (+${a.tabs.length - 1})` : ""}`,
        );
      }),
    ) as HTMLSelectElement;

    const addTabBtn = h(
      "button",
      {
        type: "button",
        class: "primary",
        disabled: Boolean(tabDisabledReason),
        title: tabDisabledReason ?? "",
        onclick: async () => {
          if (!item.wired) return;
          const err = await host.addAsTab(targetAreaId, item.wired);
          if (err) return say(err);
          close();
        },
      },
      "Add as tab",
    ) as HTMLButtonElement;

    const addSplitBtn = h(
      "button",
      {
        type: "button",
        disabled: Boolean(splitDisabledReason),
        title: splitDisabledReason ?? "",
        onclick: async () => {
          if (!item.wired) return;
          const err = await host.addAsSplit(targetAreaId, item.wired);
          if (err) return say(err);
          close();
        },
      },
      "Add as split",
    ) as HTMLButtonElement;

    const openWinBtn = h(
      "button",
      {
        type: "button",
        disabled: Boolean(winDisabledReason),
        title: winDisabledReason ?? "",
        onclick: () => {
          if (!winHref) return;
          const latestBudget = item.wired ? host.budgetProblem(item.wired, { symbol: host.symbol() }) : null;
          if (latestBudget) return say(latestBudget);
          openWindow(
            item.wired === "chart" ? withParams(winHref, "", { symbol: host.symbol() }) : winHref,
            host.workspaceId?.(),
          );
          close();
        },
      },
      "Open in window",
    ) as HTMLButtonElement;

    const shownBudgetWhy = tabBudgetWhy ?? addBudgetWhy;
    const statusLine = needs
      ? h("p", { class: "note warn small cat-reason" }, `Needs: ${needs}`)
      : shownBudgetWhy
        ? h("p", { class: "note bad small cat-reason" }, shownBudgetWhy)
        : already && item.wired
          ? h(
              "p",
              { class: "note info small cat-reason" },
              "Already on screen. ",
              h(
                "button",
                {
                  type: "button",
                  class: "mini",
                  onclick: async () => {
                    await host.jumpToPanel(item.wired!);
                    close();
                  },
                },
                "Jump to panel",
              ),
            )
          : null;

    clear(
      rightPane,
      h("div", { class: "cat-title-row" }, h("h3", { class: "lib-title" }, item.title), h("span", { class: "chip" }, item.group)),
      h("p", { class: "cat-desc" }, item.description),
      h("p", { class: "dim small cat-meta" }, `Source: ${item.sourceLabel} · ${impactWords}`),
      item.preview(),
      h("div", { class: "cat-target small" }, h("span", { class: "label" }, "Target area "), areaSel),
      statusLine,
      h("div", { class: "lib-actions cat-actions" }, addTabBtn, addSplitBtn, openWinBtn),
    );
  }

  searchInput.addEventListener("input", () => {
    query = searchInput.value;
    drawGroups();
    drawDetail();
  });

  const dialog = h(
    "div",
    { class: "lib cat-dialog", role: "dialog", "aria-modal": "true", "aria-label": "Add panel" },
    h(
      "div",
      { class: "lib-head" },
      h("h2", {}, "ADD PANEL"),
      h("button", { type: "button", class: "mini", "aria-label": "Close", onclick: close }, "×"),
    ),
    h("div", { class: "lib-body cat-body" }, h("div", { class: "cat-left" }, searchInput, leftList), rightPane),
    sayEl,
  );

  back.append(dialog);
  back.addEventListener("click", (e) => {
    if (e.target === back) close();
  });
  back.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      close();
      return;
    }
    const tag = (e.target as HTMLElement | null)?.tagName;
    if (e.key === "/" && tag !== "INPUT" && tag !== "TEXTAREA" && tag !== "SELECT") {
      e.preventDefault();
      searchInput.focus();
    }
  });

  drawGroups();
  drawDetail();
  document.body.append(back);
  queueMicrotask(() => searchInput.focus());
  return { close, el: back };
}
