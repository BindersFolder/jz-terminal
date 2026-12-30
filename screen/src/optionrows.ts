import { get, errorOf } from "./api";
import { h, clear, note, num } from "./ui";
import { orderLine, dollars } from "./optionticket";
import { handRows, readHand, type Say } from "./optionhand";
import { CancelCells } from "./cancelcells";
import { say } from "./notices";

export async function readOptions(): Promise<any | string> {
  const v = await get("/api/options/book");
  return errorOf(v) ?? v.data;
}

export function optionRows(d: any, opts: { under?: string; cells: CancelCells; halts?: boolean }): HTMLElement[] {
  const on = (x: any) => !opts.under || String(x.underlying).toUpperCase() === opts.under.toUpperCase();
  const out: HTMLElement[] = [];
  const halts = opts.halts === false ? [] : (d.halts ?? []);
  for (const x of halts.filter((x: any) => !opts.under || x.words.includes(` ${opts.under.toUpperCase()} `))) out.push(note(x.words, "bad"));
  for (const p of (d.positions ?? []).filter(on)) out.push(h("p", { class: "opt-pos" }, h("span", { class: "tag" }, "OPT"), " ", num(p.line, p.src)));
  for (const o of (d.orders ?? []).filter(on)) out.push(orderLine(o, opts.cells, d.mode));
  opts.cells.done();
  return out;
}

export function totalWords(d: any): string {
  return `Options: value ${dollars(Number(d.value ?? 0))} (cost ${dollars(Number(d.cost ?? 0))})`;
}

export function leftOut(strategy: string, where: "below" | "panel 4"): HTMLElement | null {
  if (strategy !== "me") return null;
  return h("span", { class: "dim small opt-left-out" }, where === "below" ? "options not included: see Options below" : "options not included: see Options in panel 4");
}

export function optionSection(d: any, cells: CancelCells, hand?: { read: any | string; again: (say?: Say) => Promise<void>; say?: Say }): HTMLElement | null {
  const said = h("div", { "aria-live": "polite" });
  const ways = hand && typeof hand.read !== "string" ? handRows(hand.read, hand.again) : [];
  const rows = [...optionRows(d, { cells, halts: !(hand && typeof hand.read !== "string") }), ...ways];
  if (cells.told.childNodes.length) rows.unshift(cells.told);
  if (hand && typeof hand.read === "string") say("options.halt-help", `What puts a halt in options right could not be read: ${hand.read}`);
  if (hand?.say) said.append(note(hand.say.text, hand.say.kind));
  if (!rows.length && !hand?.say) return null;
  return h("div", { class: "opt-section" }, h("h3", {}, `Options · ${d.where ?? "Interactive Brokers · your own book"}`), num(totalWords(d), d.src), ...rows, said);
}

const kept = new WeakMap<HTMLElement, CancelCells>();
function cellsOf(host: HTMLElement, after: () => void): CancelCells {
  let c = kept.get(host);
  if (!c) kept.set(host, (c = new CancelCells(() => after())));
  return c;
}

export async function paintOptions(host: HTMLElement, opts: { hand?: boolean; say?: Say } = {}): Promise<void> {
  const d = await readOptions();
  if (typeof d === "string") {
    clear(host, note(`Your options could not be read: ${d}`, "warn"), ...(opts.say ? [note(opts.say.text, opts.say.kind)] : []));
    return;
  }
  const again = (say?: Say) => paintOptions(host, { hand: opts.hand, say });
  const hand = opts.hand ? { read: await readHand(), again, say: opts.say } : undefined;
  const s = optionSection(d, cellsOf(host, () => void again()), hand);
  clear(host, ...(s ? [s] : []));
}
