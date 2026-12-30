import { errorOf, getWithin } from "./api";
import { emitOrdersChanged } from "./chartOrders";
import { NOT_FROM_HERE, READ_MS, kalshiCancelAsk, maybeThere, readSchwab, rowWords, schwabCancelAsk, schwabWords, takesCancel, tell, ticketApi, ticketCancelAsk, workWords } from "./brokercancel";
import { sameOrderSym } from "./chartOrders";
import { h, clear, note } from "./ui";
import { CancelCells, asWorkingOrder, ownCancelAsk, type CancelAsk } from "./cancelcells";
import { optionCancelAsk } from "./optionticket";
import { cancellable } from "./pages/workspace";
import { ticketWords } from "./stageorder";
import type { CancelTarget, CancelWhich } from "./command";

interface Found {
  mine: CancelAsk[];
  schwab: CancelAsk[];
  bots: string[];
  /** Working, or maybe so, with no Cancel here. */
  others: string[];
  problems: string[];
}

function matchRef(target: CancelTarget, ref: unknown): boolean {
  return target.by === "ref" && typeof ref === "string" && ref.toLowerCase() === target.ref.toLowerCase();
}

/** The stock an option is on, for a contract's own symbol. */
const underlying = (symbol: unknown) => /^([A-Z]{1,6})\s*\d{6}[CP]\d{8}$/.exec(String(symbol ?? "").toUpperCase())?.[1] ?? symbol;

const TICKETS = [
  ["alpaca", false],
  ["alpaca", true],
  ["webull", false],
  ["webull", true],
] as const;

export async function findOrders(target: CancelTarget): Promise<Found> {
  const which: CancelWhich | null = target.by === "all" ? target.which : null;
  const wants = (k: CancelWhich) => target.by !== "all" || which === k || which === "everything";
  const out: Found = { mine: [], schwab: [], bots: [], others: [], problems: [] };
  const pick = (symbol: unknown, ref: unknown) => target.by === "all" || (target.by === "symbol" && sameOrderSym(String(symbol ?? ""), target.symbol)) || matchRef(target, ref);
  const read = async (want: boolean, path: string, words: string): Promise<any> => {
    if (!want) return null;
    const r = await getWithin(path, READ_MS);
    const err = errorOf(r);
    if (err) out.problems.push(`${words} could not be read: ${err}`);
    return err ? null : r.data;
  };
  const mine = wants("mine");
  const ticketReads = Promise.all(TICKETS.map(([broker, live]) => read(mine, `${ticketApi(broker, live)}/ticket`, `Your orders at ${ticketWords(broker, live)}`)));
  const [desk, options, kalshi, schwab, tickets, cards] = await Promise.all([
    read(mine || wants("bots"), "/api/workspace", "Your orders at Interactive Brokers"),
    read(mine, "/api/options/book", "Your option orders"),
    read(mine, "/api/kalshi", "Your Kalshi orders"),
    wants("schwab") ? readSchwab() : null,
    ticketReads,
    // After the tickets: their reads are what the cards show.
    ticketReads.then(() => read(mine, "/api/accounts", "Orders sent from outside JZ Terminal")),
  ]);

  for (const o of desk?.orders ?? []) {
    if (!pick(o.symbol, o.order_ref)) continue;
    if (cancellable(o) && mine) out.mine.push(ownCancelAsk(asWorkingOrder(o), o.mode));
    else if (o.book !== "me" && o.state === "working" && wants("bots"))
      out.bots.push(`${String(o.book)}'s ${String(o.side).toUpperCase()} ${o.shares} ${o.symbol} (${String(o.mode ?? "").toUpperCase()}) is a bot's order: a bot's order is not cancelled from the terminal.`);
  }
  for (const o of (options?.orders ?? []).filter((x: any) => x.working)) if (pick(o.underlying, o.order_ref)) out.mine.push(optionCancelAsk(o, options.mode));
  for (const [i, v] of tickets.entries()) {
    const [broker, live] = TICKETS[i];
    if (v?.problem) out.problems.push(`${ticketWords(broker, live)}: ${v.problem}`);
    // Its orders go by the app's own row numbers, which nobody types: a reference never names one.
    for (const o of v?.orders ?? []) {
      if (!pick(o.symbol, null)) continue;
      if (takesCancel(broker, live, o)) out.mine.push(ticketCancelAsk({ broker, live, id: o.id, words: rowWords(o) }));
      else if (maybeThere(o)) out.others.push(`${rowWords(o)} · ${ticketWords(broker, live)}: ${o.status === "sending" ? "still being sent" : "its answer was not clear"}, so it may be working. Look at it at ${ticketWords(broker, null)}.`);
    }
  }
  for (const a of cards?.accounts ?? []) {
    const broker = String(a.broker).toLowerCase();
    if (broker !== "webull" && broker !== "alpaca") continue;
    if (a.working_read === false && !a.hidden) out.problems.push(`${a.label}: orders sent from outside JZ Terminal were not read.`);
    for (const w of a.working ?? []) if (typeof w.id !== "number" && pick(w.symbol, null)) out.others.push(`${workWords(w)} · ${a.label} is working. ${NOT_FROM_HERE(broker)}`);
  }
  for (const o of kalshi?.orders ?? []) if (pick(o.ticker, o.ticker) || matchRef(target, o.order_id)) out.mine.push(kalshiCancelAsk(o, kalshi.site));
  out.problems.push(...(schwab?.problems ?? []));
  for (const v of schwab?.views ?? [])
    for (const o of v.working ?? []) {
      if (!pick(underlying(o.symbol), String(o.id)) && !pick(o.symbol, null)) continue;
      if (o.cancelable === true) {
        const a = schwabCancelAsk(o, v.account.key);
        const { send } = a;
        a.send = () => send().finally(emitOrdersChanged);
        out.schwab.push(a);
      } else out.others.push(`${schwabWords(o)} is working at Schwab, and Schwab does not let it be cancelled now.`);
    }
  return out;
}

const WHICH_WORDS: Record<CancelWhich, string> = { mine: "Mine", bots: "Bots", schwab: "Schwab", everything: "Everything" };

function noneWords(target: CancelTarget): string {
  if (target.by === "symbol") return `No working order of yours for ${target.symbol}.`;
  if (target.by === "ref") return `No working order of yours with reference ${target.ref}.`;
  return target.which === "schwab" ? "No working Schwab order of yours." : target.which === "bots" ? "No working order of a bot." : target.which === "mine" ? "No working order of yours outside Schwab." : "No working order of yours.";
}

const latest = new WeakMap<HTMLElement, number>();
const nextTurn = (host: HTMLElement) => {
  const n = (latest.get(host) ?? 0) + 1;
  latest.set(host, n);
  return n;
};

export async function cancelFromCommand(host: HTMLElement, target: CancelTarget): Promise<void> {
  const turn = nextTurn(host);
  const close = h("button", { type: "button", class: "quiet mini", "aria-label": "Close" }, "×");
  close.addEventListener("click", () => {
    nextTurn(host);
    clear(host);
  });
  if (target.by === "all" && target.which === null) {
    const choose = (w: CancelWhich) => void cancelFromCommand(host, { by: "all", which: w });
    return clear(
      host,
      h(
        "div",
        { class: "cmd-cx" },
        h("strong", {}, "Cancel all: which? "),
        ...(Object.keys(WHICH_WORDS) as CancelWhich[]).map((w) => h("button", { type: "button", class: "mini", onclick: () => choose(w) }, WHICH_WORDS[w])),
        " ",
        close,
      ),
    );
  }
  clear(host, h("div", { class: "cmd-cx" }, note("Finding your working orders…"), close));
  const f = await findOrders(target);
  if (latest.get(host) !== turn) return;
  const cells = new CancelCells(undefined, (question, answer) => tell(null, h("strong", {}, question), answer));
  const rows = (asks: CancelAsk[]) =>
    asks.map((a) => {
      const row = h("div", { class: "cx-row" }, a.prepare ? `${a.named.replace(/^CANCEL /, "")} ` : null, cells.cell(a));
      if (!a.prepare) cells.open(a.key);
      return row;
    });
  const all = target.by === "all" && f.mine.length >= 2 ? cells.allCell(f.mine, "Cancel all mine", f.schwab.length ? "of your orders (each Schwab order has its own Cancel)" : "of your orders") : null;
  const nothing = !f.mine.length && !f.schwab.length && !f.bots.length && !f.others.length;
  clear(
    host,
    h(
      "div",
      { class: "cmd-cx" },
      close,
      ...f.problems.map((p) => note(p, "warn")),
      nothing && !f.problems.length ? note(noneWords(target)) : null,
      all,
      ...rows(f.mine),
      ...rows(f.schwab),
      ...f.others.map((o) => note(o, "warn")),
      ...f.bots.map((b) => note(b, "info")),
      cells.told,
    ),
  );
}
