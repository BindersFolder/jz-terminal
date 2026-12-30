import { get, post, errorOf } from "../api";
import { h, num, panelHint, note, field, clear, hint } from "../ui";
import { modeSwitch, livePanel } from "../live";

export async function strategies(root: HTMLElement) {
  clear(root, note("Reading…"));
  const [r, d, lv] = await Promise.all([get("/api/strategies"), get("/api/desk"), get("/api/live")]);
  const err = errorOf(r);
  if (err) return clear(root, note(err, "bad"));
  const plans: any[] = d.data?.plans ?? [];
  const modes = lv.data?.modes ?? {};
  const loginSet = !!lv.data?.login_set;
  const switchFor = (n: string) => (modes[n] ? modeSwitch(n, modes[n].mode, modes[n].src, loginSet, modes[n].switching ?? undefined, !!modes[n].not_taken) : null);
  const live = h("div", {});
  livePanel(live);
  clear(
    root,
    panelHint("Live", "Switch each strategy between paper and live (requires CONFIRM; waits until the leaving book is empty). Live bots start on alerts with $0; set money and autonomy on Limits.", live, h("div", { class: "fields" }, h("span", {}, "me "), switchFor("me"))),
    ...r.data.strategies.map((s: any) => {
      const pinned = s.tested_version !== undefined;
      const same = pinned && s.running_version === s.tested_version && s.config_version === s.tested_version;
      return panelHint(
        s.name,
        `${s.about ? s.about + " " : ""}Rules are read-only here.`,
        h(
          "div",
          { class: "fields" },
          switchFor(s.name) ?? field("Mode", num("paper", "No mode saved yet: paper (no row in table strategy_modes)")),
          field("Autonomy, paper", num(s.autonomy.paper ?? "alerts", s.autonomy_src ?? "config/system.yaml")),
          field("Autonomy, live", num(s.autonomy.live ?? "alerts", s.autonomy_src ?? "config/system.yaml")),
          pinned ? field("Tested version", num(s.tested_version, s.tested_src)) : null,
          pinned ? field("Running", num(s.running_version, s.running_src)) : null,
          field("In config now", num(s.config_version ?? "—", s.config_src ?? "config/system.yaml")),
        ),
        pinned ? (same && s.trading ? note("Trading the tested rules.", "good") : note(`Not trading: ${s.refused ?? "versions differ"}`, "bad")) : null,
        s.sleeves?.length ? h("p", {}, "Sleeves: ", s.sleeves.join(", ")) : null,
        s.tickers?.length ? h("p", { class: "dim" }, "Reads: ", s.tickers.join(" ")) : null,
        s.name === "bot1" || s.name === "bot1_ai" ? instructionPanel(s.name, (plans.find((p: any) => p.strategy === s.name)?.instructions ?? []) as any[], (s.sleeves_held ?? []) as string[]) : null,
        settingsFold(s.name, s.settings, s.drift_points),
      );
    }),
  );
}

export function settingsFold(name: string, settings: any, drift?: number): HTMLElement {
  const bot = name === "bot1" || name === "bot1_ai";
  return h(
    "details",
    {},
    h("summary", {}, "Settings (read-only)"),
    h("ul", { class: "srows" }, ...settingRows(settings ?? {}, drift)),
    bot ? steerLine() : null,
    h("details", { class: "sjson" }, h("summary", {}, "As the bot reads it"), h("pre", {}, JSON.stringify(settings, null, 2))),
  );
}

type Part = string | HTMLElement;
const SRC = "config/system.yaml";
const pct = (x: unknown) => `${Math.round(Number(x) * 100000) / 1000}%`;
const usd = (x: unknown, places = 2) => `$${Number(x).toLocaleString("en-US", { minimumFractionDigits: places, maximumFractionDigits: Math.max(places, 3) })}`;
const shown = (v: unknown) => (typeof v === "string" ? v : JSON.stringify(v));

export function settingRows(settings: any, drift?: number): HTMLElement[] {
  const rows: HTMLElement[] = [];
  const row = (...parts: Part[]) => rows.push(h("li", {}, ...parts));
  const rest = (obj: any, path: string, used: string[]) => {
    for (const [k, v] of Object.entries(obj ?? {})) if (!used.includes(k)) row(`${k}: `, num(shown(v), `${SRC}, ${path}${k}`));
  };
  const aiOwn = typeof settings?.bot1_ai?.ai_layer === "boolean";
  for (const [section, body] of Object.entries(settings ?? {})) {
    if (section === "bot1" && body && typeof body === "object") bot1Rows(body as any, row, rest, aiOwn, drift);
    else if (section === "bot1_ai" && body && typeof body === "object") {
      const b = body as any;
      const used: string[] = [];
      if (typeof b.rules === "string") {
        used.push("rules");
        row("Trades the rules of ", num(b.rules, `${SRC}, bot1_ai.rules`), ", in its own book.");
      }
      if (typeof b.ai_layer === "boolean") {
        used.push("ai_layer");
        row(
          "AI layer: ",
          num(b.ai_layer ? "on" : "off", `${SRC}, bot1_ai.ai_layer`),
          b.ai_layer ? ". The newest saved Fed call can put the core in the engine fund, the safe fund or the cash fund for that call's number of sessions; a hold call changes nothing." : ".",
        );
      }
      rest(b, "bot1_ai.", used);
    } else row(`${section}: `, num(shown(body), `${SRC}, ${section}`));
  }
  return rows;
}

function bot1Rows(b: any, row: (...p: Part[]) => void, rest: (o: any, p: string, u: string[]) => void, aiOwn: boolean, drift?: number) {
  const s = (path: string) => `${SRC}, bot1.${path}`;
  const RULES = "crates/strategies/src/account.rs";
  const used: string[] = [];
  const as = (t: string) => b.trade_as?.[t];
  const fund = (t: string) => (as(t) ? [num(as(t), s(`trade_as.${t}`)), " (for ", num(t, ""), ")"] : [num(t, "")]);
  if (b.core) {
    used.push("core", "trade_as");
    const c = b.core;
    row(
      "Core: holds ",
      ...fund(c.engine),
      " while ",
      num(c.engine, s("core.engine")),
      " closes above its ",
      num(String(c.line_days), s("core.line_days")),
      "-day average, else ",
      ...fund(c.safe).map((x, i) => (i === 0 && !as(c.safe) ? num(c.safe, s("core.safe")) : x)),
      "; switched at the next open, in whole shares, and set back to its target when it drifts more than ",
      typeof drift === "number" ? num(`${drift} points`, `${RULES}, DRIFT_POINTS`) : num("its drift limit", `${RULES}, DRIFT_POINTS (not given by the server)`),
      " from its target weight at a close.",
    );
    rest(c, "bot1.core.", ["engine", "safe", "line_days"]);
    for (const [k, v] of Object.entries(b.trade_as ?? {})) if (k !== c.engine && k !== c.safe) row(`trade_as.${k}: `, num(shown(v), s(`trade_as.${k}`)));
  }
  for (const [i, sl] of (b.sleeves ?? []).entries()) sleeveRow(sl, `sleeves[${i}]`, row, s);
  if (b.sleeves) used.push("sleeves");
  if (b.slot !== undefined) {
    used.push("slot", "size_rule");
    row(
      "Each sleeve trade uses a slot of ",
      num(pct(b.slot), s("slot")),
      " of the book's equity at its signal close",
      ...(b.size_rule === true
        ? [", half of that when the signal comes on a wild day for its fund (size rule ", num("on", s("size_rule")), ")"]
        : b.size_rule === false
          ? [" (size rule ", num("off", s("size_rule")), ": never halved)"]
          : []),
      ". A trade whose slot cannot buy ",
      num("one whole share", `${RULES}, whole_shares`),
      " is skipped, and that sleeve waits for its signal to end before a new trade.",
    );
  }
  if (b.funding !== undefined) {
    used.push("funding", "margin_rate");
    const rate = b.margin_rate !== undefined ? [" at ", num(pct(b.margin_rate), s("margin_rate")), " a year"] : [];
    if (b.funding === "on_top") row("Sleeve trades are bought on top of the core with borrowed money", ...rate, " (", num("on_top", s("funding")), "). The core never borrows, but may leave the sleeves' loan in place.");
    else if (b.funding === "inside") row("Sleeve trades are taken out of the core and given back when they end; cash never goes below zero (", num("inside", s("funding")), ").", ...(rate.length ? [" Margin rate", ...rate, "."] : []));
    else row("funding: ", num(shown(b.funding), s("funding")));
  }
  if (b.starting_money !== undefined) {
    used.push("starting_money");
    row("Starting money in the backtest: ", num(usd(b.starting_money, 0), s("starting_money")), ". The running bot sizes from its own book's equity, not from this.");
  }
  if (b.cost) {
    used.push("cost");
    const c = b.cost;
    row(
      "Costs assumed on every trade: slippage of ",
      num(pct(c.slippage), s("cost.slippage")),
      " of the traded value, plus ",
      num(usd(c.per_share, 3), s("cost.per_share")),
      " a share, at least ",
      num(usd(c.min_per_order), s("cost.min_per_order")),
      " and at most ",
      num(pct(c.max_share_of_trade), s("cost.max_share_of_trade")),
      " of the trade's value.",
    );
    rest(c, "bot1.cost.", ["slippage", "per_share", "min_per_order", "max_share_of_trade"]);
  }
  if (b.ai_layer !== undefined) {
    used.push("ai_layer");
    if (!aiOwn) row("AI layer: ", num(b.ai_layer ? "on" : "off", s("ai_layer")), ".");
  }
  if (b.cash !== undefined) {
    used.push("cash");
    row("Cash fund for the AI layer's cash calls: ", num(shown(b.cash), s("cash")), ".");
  }
  rest(b, "bot1.", used);
}

function sleeveRow(sl: any, path: string, row: (...p: Part[]) => void, s: (p: string) => string) {
  const p = (k: string) => s(`${path}.${k}`);
  const name = () => num(shown(sl.name ?? sl.ticker), p("name"));
  const known = ["name", "ticker", "family", "enabled"];
  if (sl.enabled === false) {
    row(name(), ": switched off (", num("enabled: false", p("enabled")), "); it trades nothing.");
  } else if (sl.family === "DIP-BUY") {
    known.push("rsi_below", "line_days", "exit_above_avg_days", "max_days", "stop");
    row(name(), ": buys ", num(sl.ticker, p("ticker")), " at the next open after a close with its 2-day RSI below ", num(String(sl.rsi_below), p("rsi_below")), " while it closes above its ", num(String(sl.line_days), p("line_days")), "-day average.");
    row(name(), ": sells at the next open after a close above its ", num(String(sl.exit_above_avg_days), p("exit_above_avg_days")), "-day average, or after its ", num(String(sl.max_days), p("max_days")), "th close in the trade, whichever comes first; a stop ", num(pct(sl.stop), p("stop")), " below the entry price sits at the broker from the entry day; stops work 9:30-4:00 only.");
  } else if (sl.family === "BREAKOUT") {
    known.push("high_days", "low_days", "line_days", "stop");
    row(name(), ": buys ", num(sl.ticker, p("ticker")), " at the next open after its highest close of the last ", num(String(sl.high_days), p("high_days")), " days while it closes above its ", num(String(sl.line_days), p("line_days")), "-day average.");
    row(name(), ": sells at the next open after its lowest close of the last ", num(String(sl.low_days), p("low_days")), " days or a close below that average; a stop ", num(pct(sl.stop), p("stop")), " below the entry price sits at the broker from the entry day; stops work 9:30-4:00 only.");
  } else {
    row(name(), ": ", num(shown(sl.family), p("family")), " on ", num(shown(sl.ticker), p("ticker")), ".");
  }
  for (const [k, v] of Object.entries(sl)) if (!known.includes(k)) row(`${shown(sl.name ?? path)} ${k}: `, num(shown(v), p(k)));
}

function steerLine(): HTMLElement {
  return h(
    "p",
    { class: "dim small" },
    "Steer it with an instruction, ASKJ or Limits; its rules do not change here. ",
    hint(
      "Give a temporary instruction here, propose one via ASKJ, or adjust caps and autonomy on Limits.",
      "steering the bot",
    ),
  );
}

export function instructionPanel(name: string, current: any[], _held: string[]): HTMLElement {
  const msg = h("div", { "aria-live": "polite" });
  const preview = h("div", { class: "instr-preview", "aria-live": "polite" });
  const kind = h("select", { "aria-label": "Instruction" }, h("option", { value: "" }, "pick…"), h("option", { value: "skip_entries" }, "skip new entries"), h("option", { value: "exit_sleeve" }, "exit a sleeve"), h("option", { value: "hold_core" }, "hold the core's fund")) as HTMLSelectElement;
  const sessions = h("input", { type: "number", min: "1", max: "20", value: "1", "aria-label": "Sessions" }) as HTMLInputElement;
  const symbol = h("input", { placeholder: "fund", "aria-label": "Sleeve fund", autocapitalize: "characters" }) as HTMLInputElement;
  const give = h("button", { type: "button", class: "primary", disabled: "" }, "Give") as HTMLButtonElement;
  const body = () => ({ strategy: name, kind: kind.value, sessions: Number(sessions.value), symbol: kind.value === "exit_sleeve" ? symbol.value.trim().toUpperCase() : "" });
  let shown = "";
  const look = async () => {
    give.disabled = true;
    shown = "";
    clear(msg);
    if (!kind.value) return clear(preview);
    const b = body();
    const key = JSON.stringify(b);
    const r = await post("/api/instructions/preview", b);
    if (JSON.stringify(body()) !== key) return;
    const e = errorOf(r);
    if (e) return clear(preview, note(e, "bad"));
    clear(preview, note(`${r.data.words}. ${r.data.changes}`, r.data.held_back?.length ? "warn" : "info"));
    shown = key;
    give.disabled = false;
  };
  for (const el of [kind, sessions, symbol]) {
    el.addEventListener("change", look);
    el.addEventListener("input", look);
  }
  give.addEventListener("click", async () => {
    const b = body();
    if (JSON.stringify(b) !== shown) return;
    give.disabled = true;
    const r = await post("/api/instructions", b);
    const e = errorOf(r);
    clear(msg, e ? note(e, "bad") : note(`Instruction ${r.data.id}: ${r.data.words}`, "good"));
  });
  const rows = current.map((x: any) => {
    const cancel = h("button", { type: "button" }, "Cancel");
    cancel.addEventListener("click", async () => {
      const r = await post(`/api/instructions/${x.id}/cancel`, {});
      const e = errorOf(r);
      clear(msg, e ? note(e, "bad") : note(`Instruction ${x.id} cancelled.`, "good"));
    });
    return h("li", {}, num(`#${x.id}`, x.src), ` ${x.words}, given by ${x.given_by} `, cancel);
  });
  return h(
    "div",
    { class: "instr-box" },
    h("h3", {}, "Instructions"),
    rows.length ? h("ul", {}, ...rows) : h("p", { class: "dim small" }, "None in effect."),
    h("div", { class: "row" }, kind, " for ", sessions, " sessions ", symbol, " ", give),
    preview,
    msg,
  );
}
