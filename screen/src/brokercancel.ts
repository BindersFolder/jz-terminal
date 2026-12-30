import { errorOf, getWithin, post, type Reply } from "./api";
import type { CancelAsk } from "./cancelcells";
import { followTap, readOne } from "./kalshisent";
import type { Work } from "./money";
import { cancelAnswer, cancelPost } from "./orderreq";
import { confirmError } from "./pages/schwabticket";
import { ticketWords } from "./stageorder";
import { clear, h, note, pageBanners } from "./ui";

export const ticketApi = (broker: "webull" | "alpaca", live: boolean) => `/api/${broker}${live ? "/live" : ""}`;

const qtyWords = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? String(Math.round(v * 1e9) / 1e9) : String(v ?? ""));
/** Every decimal the price has: at least two, or four under a dollar. */
export const pxWords = (p: number) => p.toFixed(10).replace(p < 1 ? /0{1,6}$/ : /0{1,8}$/, "");

/** An order with no row here, as one the app did not send: nothing here can name it to the broker. */
export const NOT_FROM_HERE = (broker: string) => `It can't be cancelled from here: cancel it at ${ticketWords(broker, null)}.`;

/** Still being sent, or sent with no clear answer: it may be at the broker. */
export const maybeThere = (o: any) => o?.working !== true && (o?.status === "sending" || o?.status === "unclear");
/** What the ticket's Cancel takes. */
export const takesCancel = (broker: string, live: boolean, o: any) => typeof o?.id === "number" && (o.working === true || (broker === "webull" && live && o.status === "unclear"));

/** Cancels one Alpaca or Webull order by its own row, never by its symbol. */
export function ticketCancelAsk(o: { broker: "webull" | "alpaca"; live: boolean; id: number; words: string; where?: string }, ok: () => boolean = () => true): CancelAsk {
  const at = o.where ?? ticketWords(o.broker, o.live);
  return {
    key: `${o.broker}:${o.live ? "live" : "paper"}:${o.id}`,
    question: `Cancel ${o.words} · ${at}${o.live ? " · REAL MONEY" : ""}?`,
    yes: "Yes, cancel",
    live: o.live,
    named: `CANCEL ${o.words} · ${at}`,
    send: async () => {
      const r = cancelPost(`${ticketApi(o.broker, o.live)}/cancel`, { id: o.id }, ok);
      return r ? cancelAnswer(await r) : note("Not signed in, or the screen changed: nothing was cancelled.", "warn");
    },
  };
}

export const schwabWords = (o: any) =>
  `${String(o.instruction ?? "").replace(/_/g, " ")} ${o.quantity ?? ""} ${o.shown ?? o.symbol}${o.order_type === "MARKET" ? " MARKET" : typeof o.price === "number" ? ` at ${pxWords(o.price)}` : ""} (order ${o.id})`;

export function schwabCancelAsk(o: any, account: string): CancelAsk {
  const words = schwabWords(o);
  let confirm: unknown = null;
  const a: CancelAsk = {
    key: `schwab:${o.id}`,
    question: `Cancel at Schwab ${words} · REAL MONEY?`,
    yes: "Yes, cancel at Schwab (REAL MONEY)",
    live: true,
    named: `CANCEL AT SCHWAB ${words}`,
    prepare: async () => {
      const r = await post("/api/schwab/ticket/cancel", { account, order_id: o.id });
      const err = errorOf(r);
      if (err) return note(err, "bad");
      if (r.data.refused) return note(r.data.refused, "bad");
      a.question = r.data.question;
      confirm = r.data.confirm;
      return null;
    },
    send: async () => {
      const y = await post("/api/schwab/ticket/cancel/confirm", { account, order_id: o.id, confirm });
      const e2 = confirmError(y);
      if (e2) return note(e2, "bad");
      if (y.data.refused) return note(y.data.refused, "bad");
      const c = y.data?.cancelled ?? {};
      return c.status === "cancelled" ? note(`Cancelled order ${c.order_id}: read back CANCELED.`, "good") : note(String(c.words ?? ""), "warn");
    },
  };
  return a;
}

export function kalshiCancelAsk(o: any, site: string): CancelAsk {
  const live = site === "live";
  const words = `${o.words} on ${o.ticker} · Kalshi ${live ? "LIVE" : "demo"}`;
  return {
    key: `kalshi:${o.order_id}`,
    question: `Cancel ${words}${live ? " · REAL MONEY" : ""}?`,
    yes: "Yes, cancel",
    live,
    named: `CANCEL ${words}`,
    send: async () => {
      const a = await followTap({
        site,
        words: `Cancel ${o.ticker} ${o.words}`,
        path: "/api/kalshi/cancel",
        body: { site, order_id: o.order_id },
        read: (d) => {
          const s = readOne({ ...d, not_seen: null });
          if (d.not_seen?.length) s?.lines[0]?.append(" Kalshi's list does not show it yet.");
          return s;
        },
        row: `cancel:${o.order_id}`,
      });
      return a.lines[0];
    },
  };
}

/** One slow place never holds back the others for longer. */
export const READ_MS = 10_000;

/** The Schwab ticket read once for each of its accounts, and what could not be read. `keys`: the accounts it has, null when that was not read. */
/** `skip` names the accounts left unread. */
export async function readSchwab(skip: (key: string) => boolean = () => false): Promise<{ views: any[]; problems: string[]; keys: string[] | null }> {
  const why = (r: Reply): string | null => errorOf(r) ?? r.data.problem ?? null;
  // With no account named it answers with the list of them.
  const list = await getWithin("/api/schwab/ticket", READ_MS);
  const no = why(list);
  if (no) return { views: [], problems: [`Schwab's orders could not be read: ${no}`], keys: null };
  const accounts: any[] = (Array.isArray(list.data.accounts) ? list.data.accounts : []).filter((a: any) => !skip(String(a.key)));
  const reads = await Promise.all(accounts.map((a) => getWithin(`/api/schwab/ticket?account=${encodeURIComponent(a.key)}`, READ_MS)));
  const views: any[] = [];
  const problems: string[] = accounts.length ? [] : ["Schwab listed no account, so no Schwab order was read."];
  for (const [i, r] of reads.entries()) {
    const named = `Your orders at Schwab ${accounts[i].masked ?? ""}`.trimEnd();
    const err = why(r) ?? (r.data.account?.key === accounts[i].key ? null : "Schwab answered for another account");
    if (err) problems.push(`${named} could not be read: ${err}`);
    else {
      if (r.data.orders_cut) problems.push(`${named}: not every order could be read.`);
      views.push(r.data);
    }
  }
  return { views, problems, keys: accounts.map((a) => String(a.key)) };
}

const boxes = (host: HTMLElement) => [...host.children] as HTMLElement[];
const onItsWay = (host: HTMLElement, key: string) => boxes(host).some((c) => c.dataset.sent === key);

/** Shows `node` in `host` in place of what is there. Work on its way, and an answer that needs an OK, keep their own lines. */
export function showIn(host: HTMLElement, node: HTMLElement | null) {
  host.replaceChildren(...(node ? [node] : []), ...boxes(host).filter((c) => c.dataset.sent !== undefined || c.dataset.keep !== undefined));
}

/** A line of its own for work that takes a while: nothing else takes its place, and it takes no other's. */
export function ownLine(host: HTMLElement | null | undefined, name: HTMLElement) {
  const box = h("div", { class: "co-banner", role: "status" });
  box.dataset.keep = "";
  const show = (...words: HTMLElement[]) => {
    clear(box, name, ...words);
    if (!box.isConnected) (host?.isConnected ? host : pageBanners()).prepend(box);
  };
  return { show, end: (...words: HTMLElement[]) => show(...words, h("button", { type: "button", class: "mini", onclick: () => box.remove() }, "OK")) };
}

/** A line with OK, at the edge of the window when its own place is gone. */
export function tell(host: HTMLElement | null | undefined, ...words: HTMLElement[]) {
  const box = h("div", { class: "co-banner", role: "status" }, ...words, h("button", { type: "button", class: "mini", onclick: () => box.remove() }, "OK"));
  if (host?.isConnected) showIn(host, box);
  else pageBanners().append(box);
}

/** As askCancel, for an order whose broker words the question first. */
export async function askWithPrepare(host: HTMLElement, a: CancelAsk, done: () => void) {
  if (onItsWay(host, a.key)) return;
  if (a.prepare) {
    const wait = note("Reading the order…");
    showIn(host, wait);
    const refused = await a.prepare();
    // Something newer took its place: a question that comes late never lands under a tap meant for that one.
    if (wait.parentNode !== host) return;
    if (refused) return showIn(host, refused);
  }
  askCancel(host, a, done);
}

/** The question, Yes and Keep in `host`; the answer takes their place. Nothing is posted before Yes. */
export function askCancel(host: HTMLElement, a: CancelAsk, done: () => void) {
  if (onItsWay(host, a.key)) return;
  const named = () => h("strong", {}, a.named);
  const box = h(
    "div",
    { class: "co-banner", role: "alert" },
    note(a.question, a.live ? "bad" : "warn"),
    h(
      "div",
      { class: "co-banner-acts" },
      h(
        "button",
        {
          type: "button",
          class: "mini primary",
          onclick: async () => {
            box.dataset.sent = a.key;
            clear(box, named(), note("Asking the broker…"));
            const answer = (await a.send()) ?? note("Nothing was cancelled.", "warn");
            delete box.dataset.sent;
            if (!answer.classList.contains("good")) box.dataset.keep = "";
            clear(box, named(), answer, h("button", { type: "button", class: "mini", onclick: () => box.remove() }, "OK"));
            // Its place gone, or emptied by a change of page: said at the edge of the window.
            if (!box.isConnected) pageBanners().append(box);
            done();
          },
        },
        a.yes,
      ),
      h("button", { type: "button", class: "mini", onclick: () => box.remove() }, "Keep"),
    ),
  );
  showIn(host, box);
}

export interface OrderEnd {
  /** ended: no longer working. unknown: it may still be. */
  state: "ended" | "unknown";
  /** null: it ended, and how much of it filled could not be read. */
  filled: number | null;
}

/** The broker's list is read again at most every 10 seconds, so the wait covers more than two of its reads. */
const END_FIRST_MS = 1000;
const END_EVERY_MS = 2000;
const END_READS = 12;
const ROW_MS = 8_000;

/** The ticket's own row of one order: null when its list has none, undefined when it could not be read. `account` is the Accounts card key of a stock order's account. */
export async function readRow(broker: "webull" | "alpaca", live: boolean, id: number, account: string | null): Promise<any | null | undefined> {
  const own = broker === "webull" ? (account?.split(":").slice(2).join(":") ?? "") : "";
  const r = await getWithin(`${ticketApi(broker, live)}/ticket${own ? `?account_id=${encodeURIComponent(own)}` : ""}`, ROW_MS);
  return errorOf(r) || !Array.isArray(r.data?.orders) ? undefined : (r.data.orders.find((o: any) => o?.id === id) ?? null);
}

/** Reads the ticket until the row is no longer working there. */
export async function waitOrderEnd(broker: "webull" | "alpaca", live: boolean, id: number, account: string | null): Promise<OrderEnd> {
  let gone = 0;
  for (let i = 0; i < END_READS; i++) {
    await new Promise((r) => setTimeout(r, i ? END_EVERY_MS : END_FIRST_MS));
    const row = await readRow(broker, live, id, account);
    // Its list keeps every order that may still work, and only the newest of those that ended.
    gone = row === null ? gone + 1 : 0;
    if (gone === 2) return { state: "ended", filled: null };
    if (!row || row.working !== false || maybeThere(row)) continue;
    const filled = Number(row.filled_qty ?? (String(row.state).toUpperCase() === "FILLED" ? NaN : 0));
    return { state: "ended", filled: Number.isFinite(filled) ? filled : null };
  }
  return { state: "unknown", filled: null };
}

export function workWords(w: Pick<Work, "side" | "symbol" | "price"> & { qty: unknown; dollars?: unknown }): string {
  const size = w.dollars && !w.qty ? `$${Number(w.dollars).toFixed(2)} of` : qtyWords(w.qty);
  return [String(w.side).toUpperCase(), size, w.symbol, typeof w.price === "number" && w.price > 0 ? `at ${pxWords(w.price)}` : "MARKET"].filter(Boolean).join(" ");
}

/** The same words for a ticket's own row, whose figures come as text. */
export const rowWords = (o: any) => workWords({ side: o.side, symbol: o.symbol, qty: o.qty, dollars: o.notional, price: Number(o.limit_price ?? 0) });
