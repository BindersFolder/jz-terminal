import { get } from "../api";
import { clear, h } from "../ui";

const EVERY_MS = 4_000;

/** The program's own lines on a stock's book and its last minute, as the In play page has them. They cost nothing. */
export function askjLines(symbol: () => string, wanted: () => boolean): { el: HTMLElement; now(): void; stop(): void } {
  const el = h("div", { class: "lad-askj", hidden: true, "aria-label": "AskJ on Level 2" });
  let turn = 0;
  let shown = "";
  async function read() {
    if (!wanted() || document.hidden) {
      if (!wanted()) el.hidden = true;
      return;
    }
    const s = symbol();
    if (s !== shown) {
      el.hidden = true;
      shown = s;
    }
    const mine = ++turn;
    const r = await get(`/api/inplay/stock?symbol=${encodeURIComponent(s)}`);
    if (mine !== turn || s !== symbol() || !wanted()) return;
    const book = r.status === 200 && r.data?.symbol === s ? r.data.book?.line : null;
    const tape = r.status === 200 && r.data?.symbol === s ? r.data.tape?.line : null;
    const row = (name: string, words: unknown) => (typeof words === "string" && words ? h("div", {}, h("span", { class: "dim" }, name), " ", words) : null);
    clear(el, h("b", {}, "AskJ"), row("L2", book), row("Tape", tape));
    el.hidden = !book && !tape;
  }
  const timer = setInterval(() => void read(), EVERY_MS);
  return { el, now: () => void read(), stop: () => (turn++, clearInterval(timer)) };
}
