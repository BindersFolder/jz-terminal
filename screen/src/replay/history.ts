import { errorOf, get } from "../api";
import { clear, h, panelHint } from "../ui";

interface HistoryMarket {
  id: string;
  name: string;
  first: string;
  last: string;
  sessions: string[];
  rolls: { session: string; from: string; to: string }[];
}
interface HistoryList {
  markets: HistoryMarket[];
  bar_sizes: string[];
  refused?: string[];
}
export interface HistoryAsk {
  market: string;
  session: string;
  start: string;
  bar_size: string;
}

const START = "09:30";
const HELP =
  "Recorded futures prices. A session runs from 6 pm the evening before its date to 5 pm, New York time, so a start of 18:00 or later is the evening before. The replay is kept in Saved Setups and opens paused at the start time, with only earlier candles showing.";

/** A New York clock time a futures session trades: any but 17:00 to 17:59. */
const startOk = (s: string) => /^([01]\d|2[0-3]):[0-5]\d$/.test(s) && !s.startsWith("17:");

function isList(d: any): d is HistoryList {
  return (
    Array.isArray(d?.markets) &&
    Array.isArray(d.bar_sizes) &&
    d.markets.every((m: any) => m && typeof m.id === "string" && Array.isArray(m.sessions) && m.sessions.length > 0 && Array.isArray(m.rolls))
  );
}

/**
 * The Price History panel. A link's market, session, start and size (`?history=NQ&session=…`) fill it in; only the
 * button saves, through `save`, which gives back the words of a refusal or null.
 */
export function historyPanel(q: URLSearchParams, save: (ask: HistoryAsk) => Promise<string | null>) {
  const body = h("div");
  const el = panelHint("Price History", HELP, body);
  el.classList.add("rp-history");

  async function load() {
    const r = await get<HistoryList>("/api/replays/history");
    const err = errorOf(r);
    if (err) return clear(body, h("span", { class: "bad" }, err));
    if (!isList(r.data) || !r.data.markets.length)
      return clear(body, h("span", { class: "dim" }, ["No price history found on this machine.", ...(r.data?.refused ?? [])].join(" ")));
    fill(r.data);
  }

  function fill({ markets, bar_sizes, refused = [] }: HistoryList) {
    const market = h("select", { "aria-label": "Market" }, ...markets.map((m) => h("option", { value: m.id }, `${m.id} · ${m.name}`))) as HTMLSelectElement;
    const session = h("input", { type: "date", "aria-label": "Session date" }) as HTMLInputElement;
    const start = h("input", { type: "time", "aria-label": "Start time, New York", value: START }) as HTMLInputElement;
    const size = h("select", { "aria-label": "Candle size" }, ...bar_sizes.map((s) => h("option", { value: s }, s))) as HTMLSelectElement;
    const line = h("div", { role: "status" });
    const go = h("button", { class: "mini", type: "button", onclick: create }, "Create Replay") as HTMLButtonElement;
    const chosen = () => markets.find((m) => m.id === market.value)!;
    let busy = false;

    const missing: string[] = [];
    const take = (key: string, ok: (v: string) => boolean, use: (v: string) => void) => {
      const v = q.get(key);
      if (v === null) return;
      if (ok(v)) use(v);
      else missing.push(`${key === "history" ? "market" : key} ${v}`);
    };
    take("history", (v) => markets.some((m) => m.id === v), (v) => (market.value = v));
    session.value = chosen().last;
    if (q.has("history")) {
      take("session", (v) => chosen().sessions.includes(v), (v) => (session.value = v));
      take("start", startOk, (v) => (start.value = v));
      take("size", (v) => bar_sizes.includes(v), (v) => (size.value = v));
    }

    function check(said = "") {
      const m = chosen();
      session.min = m.first;
      session.max = m.last;
      const roll = m.rolls.find((r) => r.session === session.value);
      const no = !m.sessions.includes(session.value) ? `No ${m.id} session on that date.` : !startOk(start.value) ? "Futures do not trade from 5 to 6 pm New York." : "";
      go.disabled = busy || !!no;
      const words = said || no;
      clear(
        line,
        words ? h("span", { class: "bad" }, words) : roll ? `The contract changes in this session (${roll.from} to ${roll.to}): that price jump is not a market move.` : "",
      );
    }
    async function create() {
      if (busy) return;
      busy = true;
      check();
      let said: string | null = null;
      try {
        said = await save({ market: market.value, session: session.value, start: start.value, bar_size: size.value });
        // Space plays the replay; it must not press this button again.
        if (!said) go.blur();
      } finally {
        busy = false;
        check(said ?? "");
      }
    }
    for (const c of [market, session, start, size]) c.addEventListener("change", () => check());
    clear(body, h("div", { class: "row rp-row" }, market, session, start, size, go), line, refused.length ? h("div", { class: "dim" }, `Left out: ${refused.join(" · ")}`) : null);
    check(missing.length ? `Not in the price history: ${missing.join(", ")}` : "");
  }

  return { el, load };
}
