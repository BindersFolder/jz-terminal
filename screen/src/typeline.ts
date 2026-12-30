import { fold, h, type Fold } from "./ui";

/** What an order form is about to ask for: its type, and when it can fill. */
export interface OrderKind {
  type: string;
  when: string;
}

const USUAL = "LIMIT · regular hours";
/** The words for a stock ticket's Session box. */
export const hoursWords = (session: string | undefined) => (session === "extended" ? "extended hours" : session === "overnight" ? "overnight" : "regular hours");

export interface TypeLine {
  el: HTMLElement;
  /** What the "⋯" holds: more can be put in it. */
  more: HTMLElement;
  fold: Fold;
  /** Reads the form again: to be called wherever the program itself writes one of its boxes. */
  say(): void;
}

/**
 * The order column's one line about the order: its type and hours, what it comes to, and a "⋯" with what is used less.
 * `kind` is asked each time and reads the form as its Preview does, so the line can never name another type than the one asked for.
 */
export function typeLine(kind: () => OrderKind, ...parts: (HTMLElement | null)[]): TypeLine {
  const words = h("span", { class: "tl-words" });
  const rest = h("div", { class: "ot-est tl-rest", hidden: true });
  const more = h("div", { class: "tl-more" }, ...parts, rest);
  const f = fold([more], "Type, hours and more");
  const el = h("div", { class: "tl" }, words, h("span", { class: "tl-est", "aria-live": "polite" }), f.el);
  const say = () => {
    const k = kind();
    const now = `${k.type.toUpperCase()} · ${k.when}`;
    if (words.textContent !== now) words.textContent = now;
    // The usual one is quiet; any other stands out.
    words.classList.toggle("is-other", now !== USUAL);
  };
  return { el, more, fold: f, say };
}

/**
 * Draws a ticket's "Track price" and "Now 4.30 ↻". `none` says why there is no price to track now; `moved` is the price now while a Preview at another one is held.
 * In the order column the two share one place and the box itself says why it is empty, so what is under the limit never moves for a price.
 */
export function trackButtons(o: { track: HTMLButtonElement; sync: HTMLButtonElement; limit: HTMLInputElement; compact: boolean; show: boolean; on: boolean; none?: string; moved: string | null }) {
  const none = o.on ? (o.none ?? "") : "";
  const moved = o.show && o.on ? o.moved : null;
  o.track.hidden = !o.show || (o.compact && moved !== null);
  o.track.setAttribute("aria-pressed", String(o.on));
  o.track.textContent = !o.on ? "Track price" : o.compact ? "Track: ON" : none ? `Track price: ON, ${none}` : "Track price: ON";
  if (o.compact) o.limit.placeholder = none;
  if (moved !== null) o.sync.textContent = `Now ${moved} ↻`;
  o.sync.hidden = moved === null;
}
