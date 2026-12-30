import { errorOf, get, post, type Reply } from "./api";
import { brokerWord, isOpen, ofBroker, readLiveExits, within, type ExitBroker, type ExitMode, type ExitRow } from "./exitapi";
import { accountWords, rowWhere, stockWhere } from "./exitlist";
import { exitsOf } from "./exitrow";
import { clear, h, note } from "./ui";

/** How long the stops that are on are waited for before the switch goes off without them: a default. */
const NAMED_WITHIN_MS = 4000;

/** What becomes of a sale already at the broker, with the LIVE stops switch or where its cancel was not confirmed. */
export const saleStays = (n: number, b: ExitBroker, mode: ExitMode = "live") => {
  const it = n === 1 ? "it" : "them";
  const stays = `${n === 1 ? "This open sale stays" : "These open sales stay"} at ${brokerWord(b)}`;
  return mode === "live" ? `${stays} unless you cancel ${it} on the LIVE ticket.` : `${stays}. To cancel ${it}, turn paper trading on again.`;
};
/** A sale on its way, as the broker has it. */
export const saleWords = (r: ExitRow, view?: unknown) => [`${r.selling?.qty ?? r.qty} ${r.symbol} ${r.selling?.price ? `at ${r.selling.price}` : "at the market"}`, accountWords(r, view)].filter(Boolean).join(" · ");

/** A stop that sold while its switch went off, as the server tells it. `price`: null where it is not known. */
type SoldRow = { id: number; symbol: string; qty: string; price: string | null; left: string };
const soldWords = (x: SoldRow, row: ExitRow | undefined, view: unknown) =>
  [`${x.qty} ${x.symbol}${x.price ? ` at ${x.price}` : ""}`, Number(x.left) > 0 ? `${x.left} left` : null, row ? accountWords(row, view) : null].filter(Boolean).join(" · ");

/** Names what turning a switch off ends, in `ask`, and asks once. `view`: a read that lists the accounts they are in. `cancels`: a sale at the broker is cancelled first, else it stays there. */
export function askEnds(ask: HTMLElement, open: ExitRow[], at: { broker: ExitBroker; mode: ExitMode; view?: unknown; cancels?: boolean }, go: (ends: ExitRow[], selling: ExitRow[]) => void) {
  const selling = open.filter((x) => x.status === "selling");
  const ends = open.filter((x) => x.status !== "selling");
  const n = ends.length;
  const no = h("button", { type: "button", onclick: () => (ask.hidden = true) }, "Keep on") as HTMLButtonElement;
  const yes = h("button", { type: "button", class: at.mode === "live" ? "primary real" : "primary" }, "Turn off");
  yes.addEventListener("click", () => {
    ask.hidden = true;
    go(ends, selling);
  });
  const sale = selling.length === 1 ? "This open sale is" : "These open sales are";
  const becomes = at.cancels ? `${sale} cancelled at ${brokerWord(at.broker)} first.` : saleStays(selling.length, at.broker, at.mode);
  clear(
    ask,
    n ? note(`This ends ${n === 1 ? "this stop" : `these ${n} stops`}. Nothing sells ${n === 1 ? "it" : "them"} for you after that:`, "warn") : null,
    n ? h("ul", {}, ...ends.map((x) => h("li", {}, rowWhere(x, at.view)))) : null,
    selling.length ? note(`Selling now. ${becomes} Nothing else sells by itself after that:`, "warn") : null,
    selling.length ? h("ul", {}, ...selling.map((x) => h("li", {}, saleWords(x, at.view)))) : null,
    h("div", { class: "xl-acts" }, no, yes),
  );
  ask.hidden = false;
  no.focus();
}

/**
 * The Off of a trading switch that takes its stops with it: names the ones that are on and asks once, then
 * says which ended. One that cannot be read never keeps the switch on. `done` has the answer, why it is not
 * off (null: it is), and what to say of the stops.
 */
export function tradingOff(o: { broker: ExitBroker; mode: ExitMode; path: string; ask: HTMLElement; done: (r: Reply, why: string | null, stops: HTMLElement[]) => void }): () => void {
  let going = false;
  let view: any = null;

  /** The open rows of the mode, in every account; null: not read. */
  async function openNow(): Promise<ExitRow[] | null> {
    if (o.mode === "live") {
      const a = await within(readLiveExits(o.broker), NAMED_WITHIN_MS);
      return a.ok && Array.isArray(a.data.open) ? a.data.open.filter(isOpen) : null;
    }
    const a = await within(
      get(`/api/${o.broker}/ticket`).then((r) => {
        const why = errorOf(r);
        return why === null ? { ok: true as const, data: r.data } : { ok: false as const, why };
      }),
      NAMED_WITHIN_MS,
    );
    const v: any = a.ok ? a.data : null;
    if (!Array.isArray(v?.exits)) return null;
    view = v;
    return exitsOf(view, o.broker).filter(isOpen);
  }

  const asks = (open: ExitRow[]) => askEnds(o.ask, open, { broker: o.broker, mode: o.mode, view, cancels: true }, (ends, selling) => void send({ ends, selling }));

  async function send(named: { ends: ExitRow[]; selling: ExitRow[] } | null, read = true) {
    if (going) return;
    going = true;
    const r = await post(o.path, { on: false, ...(named ? { ids: [...named.ends, ...named.selling].map((x) => x.id) } : {}) });
    going = false;
    const err = errorOf(r);
    const d: any = r.data;
    const on = err === null && d?.on === true;
    // Still on: stops nobody was asked about are on. Nothing has changed, and they are named now.
    const more = on && Array.isArray(d.exits) ? exitsOf(d, o.broker).filter(isOpen) : [];
    if (more.length) return asks(more);
    const why = err ?? (on ? "It did not turn off: look at the switch." : null);
    o.done(r, why, why === null ? ended(d, named, read) : []);
  }

  function ended(d: any, named: { ends: ExitRow[]; selling: ExitRow[] } | null, read: boolean): HTMLElement[] {
    // A stop that sold is among the ended ones too, and is told as sold only.
    const sold: SoldRow[] = Array.isArray(d?.sold) ? d.sold : [];
    const ids: unknown[] | null = Array.isArray(d?.ended) ? d.ended.filter((id: unknown) => !sold.some((x) => x.id === id)) : null;
    const left: ExitRow[] | null = Array.isArray(d?.left) ? d.left.map((x: ExitRow) => ofBroker(x, o.broker)).filter(isOpen) : null;
    if (ids === null && left === null) {
      const lost = named ? "Which stops ended was not said" : read ? null : "The stops that were on could not be read";
      return lost ? [note(`${lost}: look at them on the ticket.`, "warn")] : [];
    }
    const asked = [...(named?.ends ?? []), ...(named?.selling ?? [])];
    const names = (ids ?? []).flatMap((id) => asked.filter((x) => x.id === id).map((x) => stockWhere(x, view)));
    const others = (ids?.length ?? 0) - names.length;
    const all = [...names, others ? `${others} ${names.length ? "more" : others === 1 ? "stop" : "stops"}` : null].filter(Boolean).join(", ");
    const sales = (left ?? named?.selling ?? []).filter((x) => x.status === "selling");
    const rest = (left ?? []).filter((x) => x.status !== "selling");
    const part = sold.some((x) => Number(x.left) > 0);
    return [
      sold.length ? note(`Sold: ${sold.map((x) => soldWords(x, asked.find((r) => r.id === x.id), view)).join("; ")}.${part ? " Nothing sells what is left for you now." : ""}`, part ? "warn" : "good") : null,
      all ? note(`Ended: ${all}. Nothing sells ${(ids?.length ?? 0) === 1 ? "it" : "them"} for you now.`, "good") : null,
      sales.length ? note(`Still selling: ${sales.map((x) => saleWords(x, view)).join("; ")}. ${saleStays(sales.length, o.broker, o.mode)}`, "warn") : null,
      rest.length ? note(`Still open: ${rest.map((x) => rowWhere(x, view)).join("; ")}. Look at them on the ticket.`, "warn") : null,
    ].filter((x): x is HTMLElement => x !== null);
  }

  return () => {
    if (going) return;
    going = true;
    o.ask.hidden = true;
    void openNow().then((open) => {
      going = false;
      if (open?.length) asks(open);
      else void send(null, open !== null);
    });
  };
}
