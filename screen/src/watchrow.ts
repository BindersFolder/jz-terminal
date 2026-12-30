import { nyWall, oldMark, STANDS_S } from "./chartdata";
import { detectInstrumentKind } from "./tradinghours";
import { haltChip } from "./halts";
import { noteOf } from "./picks";
import { rowMore, stockAt } from "./stockmenu";
import { h, num } from "./ui";

const LABEL: Record<string, string> = { pre: "Pre", post: "After", night: "Night" };
const FIELD: Record<string, string> = { pre: "pre", post: "after", night: "overnight" };

const finite = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

export function sessionLabel(phase: string | null | undefined): string | null {
  return LABEL[phase ?? ""] ?? null;
}

export function lastText(v: number): string {
  return v.toFixed(Math.abs(v) < 1 ? 4 : 2);
}

const HOUR = 3600;

/** Whether a trade (ms) falls in the extended session now running, by New York clock: pre 4:00–9:30, after 16:00–20:00, night from 20:00 on. */
export function inSessionSpan(tradeMs: unknown, phase: string | null | undefined, nowMs = Date.now()): boolean {
  if (!finite(tradeMs)) return false;
  const now = nyWall(nowMs);
  const t = nyWall(tradeMs);
  const day = now - (now % 86400);
  const span: Record<string, [number, number]> = {
    pre: [day + 4 * HOUR, day + 9.5 * HOUR],
    post: [day + 16 * HOUR, day + 20 * HOUR],
    night: now - day >= 20 * HOUR ? [day + 20 * HOUR, day + 28 * HOUR] : [day - 4 * HOUR, day + 4 * HOUR],
  };
  const s = span[phase ?? ""];
  return !!s && t >= s[0] && t < s[1] && t <= now + 60;
}

/**
 * Outside the regular session: the session's own price against the regular last. Moomoo sends that price apart;
 * Schwab's last is it when the trade falls in the session now running. Otherwise none.
 */
export function sessionMove(q: any, phase: string | null | undefined, now = Date.now()): { label: string; pct: number | null } | null {
  const label = sessionLabel(phase);
  if (!label) return null;
  const ext = q?.[FIELD[phase!]];
  const base = q?.shown ?? q?.last;
  if (finite(ext) && finite(base) && base > 0) return { label, pct: ((ext - base) / base) * 100 };
  const reg = q?.regular_last;
  if (finite(reg) && reg > 0 && finite(base) && base !== reg && inSessionSpan(q?.trade_time, phase, now)) return { label, pct: ((base - reg) / reg) * 100 };
  return { label, pct: null };
}

function signed(pct: number): string {
  return `${pct > 0 ? "+" : pct < 0 ? "-" : ""}${Math.abs(pct).toFixed(2)}%`;
}

function arrow(pct: number): string {
  return pct > 0 ? "▲" : pct < 0 ? "▼" : "■";
}

/** The change line under a price: the session's move outside regular hours when the quote has it, else the day's change. */
export function changeLine(q: any, phase: string | null | undefined, now = Date.now()): HTMLElement {
  const m = sessionMove(q, phase, now);
  if (m && m.pct !== null) {
    const cls = m.pct > 0 ? "up" : m.pct < 0 ? "down" : "";
    return num(`${arrow(m.pct)} ${m.label} ${signed(m.pct)}`, q?.src ? `${q.src}: the ${m.label.toLowerCase()} price against the last regular price` : null, `wl-chg ${cls}`);
  }
  const pct = q?.change_pct;
  if (!finite(pct)) return h("span", { class: "wl-chg dim" }, "—");
  const cls = pct > 0 ? "up" : pct < 0 ? "down" : "";
  return num(`${arrow(pct)} ${signed(pct)}`, q?.src ? `${q.src}: the last price against the previous close` : null, `wl-chg ${cls}`);
}

export function flags(q: any, ibkrFallback: boolean): HTMLElement | null {
  const f: [string, string][] = [];
  if (q?.state === "delayed") f.push(["D", q.words ?? "Delayed"]);
  if (q?.state === "not_said") f.push(["NS", q.words ?? "Not said whether real-time"]);
  if (ibkrFallback) f.push(["IB", "Schwab sent no quote for it: IBKR's price"]);
  if (!f.length) return null;
  return h("span", { class: "wl-flag dim" }, ...f.map(([t, title]) => h("span", { title }, t)));
}

/** The list is read every 15 s: nothing for three reads is a price that stopped. */
const SILENT_S = 45;
/** "old 2 min" for a price that is really old: by its own time, or, where the source gives none, by when it last came. */
export function rowOld(symbol: string, q: any, phase: string | null, now = Date.now()): string | null {
  const heard = finite(q?.heard) ? (now - q.heard) / 1000 : 0;
  const hours = detectInstrumentKind(symbol) === "crypto" ? "regular" : phase;
  return oldMark(finite(q?.age_s) ? q.age_s : null, heard, hours, STANDS_S, SILENT_S) ?? (q?.stale ? "old" : null);
}

export interface RowItem {
  symbol: string;
  kind: string;
  name?: string;
}

const KIND_WORD: Record<string, string> = { stock: "Stock", fund: "Fund", option: "Option", future: "Future", "stock or fund": "Stock/fund" };

/** One dense watchlist row: symbol over name on the left, last over the change on the right. */
export function watchRow(
  i: RowItem,
  q: any,
  o: { phase: string | null; on: boolean; ibkrFallback: boolean; pick: () => void; remove: () => void; listName: string; listId?: number; now?: number },
): HTMLElement {
  const tradable = i.kind === "stock" || i.kind === "fund" || i.kind === "stock or fund";
  const old = tradable && finite(q?.shown) ? rowOld(i.symbol, q, o.phase, o.now) : null;
  const last = !tradable
    ? h("span", { class: "dim" }, "coming")
    : finite(q?.shown)
      ? num(lastText(q.shown), old ? `${old}. ${q.src ?? ""}` : q.src, old ? "is-old" : "")
      : h("span", { class: "dim", title: q?.words ?? "" }, q?.state === "reading" ? "…" : "—");
  const note = noteOf(i.symbol);
  const row = h(
    "div",
    { class: `wl-row${o.on ? " on" : ""}`, role: "listitem" },
    h(
      "div",
      { class: "wl-left" },
      h("span", {}, h("button", { type: "button", class: "link sym", onclick: o.pick, "aria-label": `Open ${i.symbol} in the chart` }, i.symbol), tradable ? rowMore(i.symbol) : null, tradable ? haltChip(i.symbol) : null),
      h("span", { class: "wl-name dim", title: note || null }, note || (i.name ?? KIND_WORD[i.kind] ?? i.kind)),
    ),
    h(
      "div",
      { class: "wl-right" },
      h("span", { class: "wl-top" }, tradable ? flags(q, o.ibkrFallback) : null, h("span", { class: "wl-last" }, last)),
      tradable ? changeLine(q, o.phase, o.now) : h("span", { class: "wl-chg dim" }, "—"),
    ),
    h("button", { type: "button", class: "mini x", "aria-label": `Remove ${i.symbol} from ${o.listName}`, onclick: o.remove }, "×"),
  );
  return tradable ? stockAt(row, i.symbol, finite(q?.shown) ? q.shown : null, o.listId) : row;
}
