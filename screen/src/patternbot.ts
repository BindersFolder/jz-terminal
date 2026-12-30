import { get, post } from "./api";
import { clear, h } from "./ui";

export interface PatternBotConfig {
  enabled: boolean;
  scanners: string[];
  patterns: string[];
  timeframe: "1m" | "5m" | "both";
  brokers: string[];
  size_dollars: number;
  stop_mode: "pattern_low" | "percent";
  stop_pct: number;
  target_r: number;
  max_open: number;
  daily_loss_dollars: number;
  updated_at?: string;
}

export interface PatternBotTrade {
  id: number;
  day: string;
  symbol: string;
  scanner: string;
  pattern: string;
  timeframe: string;
  broker_tag: string;
  status: string;
  shares: number;
  entry_price: number;
  stop_price: number;
  target_price: number;
  exit_price?: number | null;
  exit_reason?: string | null;
  pnl_dollars?: number | null;
  r_multiple?: number | null;
  mfe_pct: number;
  mae_pct: number;
  live_price?: number | null;
  unrealized_pnl?: number | null;
  opened_at: string;
  closed_at?: string | null;
}

const SCANNER_CHOICES: { key: string; label: string }[] = [
  { key: "five_pillars", label: "5 Pillars (Strict)" },
  { key: "outside_pillars", label: "Outside the Pillars" },
  { key: "penny_top_gainers", label: "Penny / Micro-Cap" },
  { key: "top_gainers", label: "Top Gainers" },
  { key: "continuation", label: "Continuation" },
];

export const PATTERN_CHOICES: { key: string; label: string; short: string; bullish: boolean }[] = [
  { key: "pullback_bull_flag", label: "Pullback / Bull Flag", short: "Bull Flag", bullish: true },
  { key: "hammer", label: "Hammer / Bottom Tail", short: "Hammer", bullish: true },
  { key: "inside_bar_break", label: "Inside Bar Break", short: "Inside Brk", bullish: true },
  { key: "bullish_engulfing", label: "Bullish Engulfing", short: "Engulfing", bullish: true },
  { key: "topping_tail", label: "Topping Tail / Star", short: "Top Tail", bullish: false },
];

const BROKER_CHOICES: { key: string; label: string }[] = [
  { key: "wb", label: "Webull Paper" },
  { key: "alp", label: "Alpaca Paper" },
];

function patLabel(key: string): string {
  return PATTERN_CHOICES.find((p) => p.key === key)?.label ?? key;
}

function scanLabel(key: string): string {
  return SCANNER_CHOICES.find((s) => s.key === key)?.label ?? key;
}

function moneyStr(v: number | null | undefined): string {
  if (typeof v !== "number" || !Number.isFinite(v)) return "—";
  return `${v >= 0 ? "+" : "-"}$${Math.abs(v).toFixed(2)}`;
}

function ticketUrl(broker: "webull" | "alpaca", t: PatternBotTrade): string {
  const qs = new URLSearchParams({
    broker,
    mode: "paper",
    symbol: t.symbol,
    side: "BUY",
    shares: String(t.shares),
    limit: String(t.entry_price),
  });
  return `/ticket?${qs.toString()}`;
}

export interface PatternBotView {
  stop: () => void;
  refresh: () => Promise<void>;
}

export function patternBotView(host: HTMLElement, onSelectSymbol?: (sym: string) => void): PatternBotView {
  let state: any = null;
  let draft: PatternBotConfig | null = null;
  let dirty = false;
  let msg = "";
  let stopped = false;
  let timer: number | undefined;

  async function refresh() {
    if (stopped) return;
    const r = await get("/api/pattern-bot");
    if (stopped) return;
    if (r.status === 200 && r.data) {
      state = r.data;
      if (!dirty) draft = structuredClone(r.data.config);
      render();
    } else if (!state) {
      msg = r.data?.error ?? "Could not load Paper Bot.";
      render();
    }
  }

  async function save(patch: Partial<PatternBotConfig>) {
    const r = await post("/api/pattern-bot/config", patch);
    if (r.status === 200 && r.data?.config) {
      if (state) state.config = r.data.config;
      draft = structuredClone(r.data.config);
      dirty = false;
      msg = r.data.config.enabled ? "Paper Bot running." : "Settings saved (Paper Bot OFF).";
      render();
    } else {
      msg = r.data?.error ?? "Save failed.";
      render();
    }
  }

  function toggleIn(list: string[], key: string): string[] {
    return list.includes(key) ? list.filter((x) => x !== key) : [...list, key];
  }

  function render() {
    if (!state || !draft) {
      clear(host, h("div", { class: "hod-empty dim small" }, msg || "Loading Post-Scanner Paper Bot…"));
      return;
    }
    const cfg = draft;
    const sc = state.scorecard ?? { overall: {}, by_pattern: [], by_scanner: [] };
    const ov = sc.overall ?? {};
    const openTrades: PatternBotTrade[] = state.open_trades ?? [];
    const closedTrades: PatternBotTrade[] = state.closed_trades ?? [];
    const dayPnl = Number(state.day_pnl ?? 0);
    const hasWb = cfg.brokers.includes("wb") || cfg.brokers.includes("webull");
    const hasAlp = cfg.brokers.includes("alp") || cfg.brokers.includes("alpaca");

    const numInput = (val: number, step: string, onChg: (n: number) => void) =>
      h("input", {
        type: "number",
        step,
        value: String(val),
        class: "pb-num",
        onchange: (e: Event) => {
          const n = Number((e.target as HTMLInputElement).value);
          if (Number.isFinite(n)) {
            onChg(n);
            dirty = true;
            render();
          }
        },
      });

    const toggleBtn = h(
      "button",
      {
        type: "button",
        class: `mini pb-power ${cfg.enabled ? "on" : ""}`,
        "aria-pressed": String(cfg.enabled),
        onclick: () => void save({ ...cfg, enabled: !cfg.enabled }),
      },
      cfg.enabled ? "Paper Bot: ON" : "Paper Bot: OFF",
    );

    const controls = h(
      "div",
      { class: "panel pb-controls" },
      h(
        "div",
        { class: "pb-head" },
        h("strong", {}, "POST-SCANNER CANDLESTICK PAPER BOT"),
        toggleBtn,
        dirty
          ? h("button", { type: "button", class: "mini on", onclick: () => void save(cfg) }, "Save Rules")
          : null,
        h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: async () => {
              await post("/api/pattern-bot/reset", {});
              msg = "Paper trade history cleared.";
              await refresh();
            },
          },
          "Reset History",
        ),
        msg ? h("span", { class: "small dim" }, msg) : null,
      ),
      h(
        "div",
        { class: "pb-row" },
        h("span", { class: "pb-lbl" }, "Scanners:"),
        ...SCANNER_CHOICES.map((s) =>
          h(
            "button",
            {
              type: "button",
              class: `mini${cfg.scanners.includes(s.key) ? " on" : ""}`,
              onclick: () => {
                cfg.scanners = toggleIn(cfg.scanners, s.key);
                dirty = true;
                render();
              },
            },
            s.label,
          ),
        ),
      ),
      h(
        "div",
        { class: "pb-row" },
        h("span", { class: "pb-lbl" }, "Patterns:"),
        ...PATTERN_CHOICES.filter((p) => p.bullish).map((p) =>
          h(
            "button",
            {
              type: "button",
              class: `mini${cfg.patterns.includes(p.key) ? " on" : ""}`,
              onclick: () => {
                cfg.patterns = toggleIn(cfg.patterns, p.key);
                dirty = true;
                render();
              },
            },
            p.label,
          ),
        ),
      ),
      h(
        "div",
        { class: "pb-row" },
        h("span", { class: "pb-lbl" }, "Timeframe:"),
        h(
          "span",
          { class: "seg" },
          ...(["1m", "5m", "both"] as const).map((tf) =>
            h(
              "button",
              {
                type: "button",
                class: `mini${cfg.timeframe === tf ? " on" : ""}`,
                onclick: () => {
                  cfg.timeframe = tf;
                  dirty = true;
                  render();
                },
              },
              tf === "both" ? "1m + 5m" : tf,
            ),
          ),
        ),
        h("span", { class: "pb-lbl", style: "margin-left:10px" }, "Paper Accounts:"),
        ...BROKER_CHOICES.map((b) =>
          h(
            "button",
            {
              type: "button",
              class: `mini${cfg.brokers.includes(b.key) ? " on" : ""}`,
              onclick: () => {
                cfg.brokers = toggleIn(cfg.brokers, b.key);
                dirty = true;
                render();
              },
            },
            b.label,
          ),
        ),
      ),
      h(
        "div",
        { class: "pb-row" },
        h("label", { class: "pb-field" }, "Size $", numInput(cfg.size_dollars, "50", (n) => (cfg.size_dollars = n))),
        h(
          "label",
          { class: "pb-field" },
          "Stop",
          h(
            "select",
            {
              onchange: (e: Event) => {
                cfg.stop_mode = (e.target as HTMLSelectElement).value as "pattern_low" | "percent";
                dirty = true;
                render();
              },
            },
            h("option", { value: "pattern_low", selected: cfg.stop_mode === "pattern_low" }, "Pattern low"),
            h("option", { value: "percent", selected: cfg.stop_mode === "percent" }, "Fixed %"),
          ),
        ),
        cfg.stop_mode === "percent"
          ? h("label", { class: "pb-field" }, "Stop %", numInput(cfg.stop_pct, "0.5", (n) => (cfg.stop_pct = n)))
          : null,
        h("label", { class: "pb-field" }, "Target R", numInput(cfg.target_r, "0.5", (n) => (cfg.target_r = n))),
        h("label", { class: "pb-field" }, "Max Open", numInput(cfg.max_open, "1", (n) => (cfg.max_open = Math.round(n)))),
        h("label", { class: "pb-field" }, "Daily Loss $", numInput(cfg.daily_loss_dollars, "25", (n) => (cfg.daily_loss_dollars = n))),
      ),
    );

    const kpi = (lbl: string, val: string, cls = "") =>
      h("div", { class: "pb-kpi" }, h("div", { class: "dim small" }, lbl), h("strong", { class: cls }, val));

    const scorecardEl = h(
      "div",
      { class: "panel pb-card" },
      h("div", { class: "hod-card-head" }, h("strong", { class: "hod-card-title" }, "ACCURACY SCORECARD")),
      h(
        "div",
        { class: "pb-kpis" },
        kpi("Closed Trades", String(ov.trades ?? 0)),
        kpi("Win Rate", `${Number(ov.win_pct ?? 0).toFixed(1)}%`, Number(ov.win_pct ?? 0) >= 50 ? "up" : ""),
        kpi("Total Paper P&L", moneyStr(ov.total_pnl ?? 0), Number(ov.total_pnl ?? 0) >= 0 ? "up" : "down"),
        kpi("Today P&L", moneyStr(dayPnl), dayPnl >= 0 ? "up" : "down"),
        kpi("Avg R", `${Number(ov.avg_r ?? 0) >= 0 ? "+" : ""}${Number(ov.avg_r ?? 0).toFixed(2)}R`, Number(ov.avg_r ?? 0) >= 0 ? "up" : "down"),
        kpi("Profit Factor", ov.profit_factor != null ? Number(ov.profit_factor).toFixed(2) : "—"),
      ),
      (sc.by_pattern?.length ?? 0) > 0
        ? h(
            "table",
            { class: "dense" },
            h(
              "thead",
              {},
              h(
                "tr",
                {},
                h("th", {}, "PATTERN"),
                h("th", { class: "r" }, "TRADES"),
                h("th", { class: "r" }, "WIN%"),
                h("th", { class: "r" }, "AVG R"),
                h("th", { class: "r" }, "PF"),
                h("th", { class: "r" }, "AVG BEST"),
                h("th", { class: "r" }, "AVG DIP"),
                h("th", { class: "r" }, "P&L"),
              ),
            ),
            h(
              "tbody",
              {},
              ...sc.by_pattern.map((b: any) =>
                h(
                  "tr",
                  {},
                  h("td", {}, patLabel(b.key)),
                  h("td", { class: "r" }, String(b.trades)),
                  h("td", { class: "r" }, `${Number(b.win_pct).toFixed(1)}%`),
                  h("td", { class: `r ${b.avg_r >= 0 ? "up" : "down"}` }, `${b.avg_r >= 0 ? "+" : ""}${Number(b.avg_r).toFixed(2)}R`),
                  h("td", { class: "r" }, b.profit_factor != null ? Number(b.profit_factor).toFixed(2) : "—"),
                  h("td", { class: "r up" }, `+${Number(b.avg_mfe_pct).toFixed(1)}%`),
                  h("td", { class: "r down" }, `${Number(b.avg_mae_pct).toFixed(1)}%`),
                  h("td", { class: `r ${b.total_pnl >= 0 ? "up" : "down"}` }, moneyStr(b.total_pnl)),
                ),
              ),
            ),
          )
        : null,
    );

    const renderTradeRows = (list: PatternBotTrade[], isOpen: boolean) => {
      if (!list.length) {
        return h(
          "div",
          { class: "hod-empty dim small" },
          isOpen
            ? cfg.enabled
              ? "Watching selected scanners for matching candlestick setups…"
              : "Switch Paper Bot ON above to start paper trading matching scanner setups."
            : "No closed paper trades yet.",
        );
      }
      return h(
        "table",
        { class: "dense" },
        h(
          "thead",
          {},
          h(
            "tr",
            {},
            h("th", {}, "SYM"),
            h("th", {}, "SCANNER"),
            h("th", {}, "PATTERN"),
            h("th", {}, "TF"),
            h("th", { class: "r" }, "SHARES"),
            h("th", { class: "r" }, "ENTRY"),
            h("th", { class: "r" }, "STOP"),
            h("th", { class: "r" }, "TARGET"),
            h("th", { class: "r" }, isOpen ? "LIVE" : "EXIT"),
            h("th", { class: "r" }, "BEST / DIP"),
            h("th", { class: "r" }, "P&L"),
            h("th", {}, "PAPER TICKET"),
          ),
        ),
        h(
          "tbody",
          {},
          ...list.map((t) => {
            const pnl = isOpen ? t.unrealized_pnl : t.pnl_dollars;
            const px = isOpen ? t.live_price : t.exit_price;
            return h(
              "tr",
              { class: "hod-row", onclick: () => onSelectSymbol?.(t.symbol) },
              h("td", {}, h("strong", { class: "sym" }, t.symbol)),
              h("td", { class: "small" }, scanLabel(t.scanner)),
              h("td", { class: "small" }, h("span", { class: "hod-pill p-good" }, patLabel(t.pattern))),
              h("td", { class: "small dim" }, t.timeframe),
              h("td", { class: "r" }, String(t.shares)),
              h("td", { class: "r" }, t.entry_price.toFixed(2)),
              h("td", { class: "r down" }, t.stop_price.toFixed(2)),
              h("td", { class: "r up" }, t.target_price.toFixed(2)),
              h("td", { class: "r" }, px != null ? `${px.toFixed(2)}${t.exit_reason ? ` (${t.exit_reason})` : ""}` : "—"),
              h("td", { class: "r small nowrap" }, h("span", { class: "up" }, `+${t.mfe_pct.toFixed(1)}%`), " / ", h("span", { class: "down" }, `${t.mae_pct.toFixed(1)}%`)),
              h("td", { class: `r ${Number(pnl ?? 0) >= 0 ? "up" : "down"}` }, moneyStr(pnl)),
              h(
                "td",
                { class: "nowrap", onclick: (e: Event) => e.stopPropagation() },
                hasWb ? h("a", { class: "button mini", href: ticketUrl("webull", t), "data-nav": "1" }, "Webull Paper") : null,
                hasAlp ? h("a", { class: "button mini", href: ticketUrl("alpaca", t), "data-nav": "1", style: "margin-left:4px" }, "Alpaca Paper") : null,
                isOpen
                  ? h(
                      "button",
                      {
                        type: "button",
                        class: "mini",
                        style: "margin-left:4px",
                        onclick: async () => {
                          await post(`/api/pattern-bot/trades/${t.id}/close`, {});
                          await refresh();
                        },
                      },
                      "Close",
                    )
                  : null,
              ),
            );
          }),
        ),
      );
    };

    clear(
      host,
      h(
        "div",
        { class: "pb-wrap" },
        controls,
        scorecardEl,
        h(
          "div",
          { class: "panel pb-card" },
          h("div", { class: "hod-card-head" }, h("strong", { class: "hod-card-title" }, `OPEN PAPER POSITIONS (${openTrades.length})`)),
          h("div", { class: "scroll" }, renderTradeRows(openTrades, true)),
        ),
        h(
          "div",
          { class: "panel pb-card" },
          h("div", { class: "hod-card-head" }, h("strong", { class: "hod-card-title" }, `CLOSED PAPER TRADES (${closedTrades.length})`)),
          h("div", { class: "scroll" }, renderTradeRows(closedTrades, false)),
        ),
      ),
    );
  }

  void refresh();
  timer = window.setInterval(() => void refresh(), 5_000);

  return {
    refresh,
    stop: () => {
      stopped = true;
      window.clearInterval(timer);
    },
  };
}
