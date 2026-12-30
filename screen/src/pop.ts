import { LEAVE } from "./orderreq";
import { placeTip } from "./tip";
import { clear, h } from "./ui";

/* One small box for the window, over the page: a scanner's rows are drawn anew several times a second and would take their own with them. */
let pop: HTMLElement | null = null;
let popBy: HTMLElement | null = null;
let focusBack: HTMLElement | null = null;

export interface PopOptions {
  label: string;
  /** Classes beside its own. */
  look?: string;
  /** Opened by a key: the focus goes into it, and back when it closes. */
  keys?: boolean;
  /** The button that opened it: a press on it is not one outside. */
  by?: HTMLElement | null;
  /** Beside the button or over it, since the words under it say whose money it is. */
  left?: boolean;
}

const away = (e: Event) => void (!pop?.contains(e.target as Node) && !popBy?.contains(e.target as Node) && closePop());
const key = (e: KeyboardEvent) => {
  const all = [...(pop?.querySelectorAll<HTMLElement>("button:not(:disabled), input") ?? [])];
  const at = all.indexOf(document.activeElement as HTMLElement);
  // Tab out of it closes it: the focus goes on from the button it came from.
  if (e.key === "Tab" && at >= 0 && at === (e.shiftKey ? 0 : all.length - 1)) return closePop();
  const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
  if (step && at >= 0 && pop!.classList.contains("stock-menu")) {
    e.preventDefault();
    e.stopPropagation();
    return all[(at + step + all.length) % all.length].focus();
  }
  if (e.key !== "Escape") return;
  e.preventDefault();
  e.stopPropagation();
  closePop();
};

export const popOpen = (by?: HTMLElement) => !!pop && (!by || popBy === by);

export function closePop(): void {
  if (!pop) return;
  pop.remove();
  pop = popBy = null;
  document.removeEventListener("pointerdown", away, true);
  document.removeEventListener("wheel", away, true);
  document.removeEventListener("keydown", key, true);
  window.removeEventListener("resize", closePop);
  window.removeEventListener(LEAVE, closePop);
  if (focusBack?.isConnected) focusBack.focus();
  focusBack = null;
}

let place = () => {};

/** What the open box holds from now on. It is put where it fits again. */
export function fillPop(...body: HTMLElement[]): void {
  if (!pop) return;
  clear(pop, ...body);
  place();
}

export function openPop(at: DOMRect, body: HTMLElement[], o: PopOptions): void {
  closePop();
  const el = h("div", { class: `askj-pop${o.look ? ` ${o.look}` : ""}`, role: "group", "aria-label": o.label, popover: "manual" }, ...body);
  pop = el;
  popBy = o.by ?? null;
  document.body.append(el);
  if ("showPopover" in el) el.showPopover();
  place = () => {
    el.style.maxHeight = "";
    const side = at.left - el.offsetWidth - 6;
    const room = { left: 0, top: 0, right: window.innerWidth, bottom: o.left ? at.top : window.innerHeight };
    const from = { left: at.left, top: at.top, right: at.left + el.offsetWidth, bottom: at.bottom };
    const p = o.left && side >= 4 ? { left: side, top: at.top, maxHeight: null } : placeTip(from, el.getBoundingClientRect(), room);
    el.style.left = `${p.left}px`;
    el.style.top = `${p.top}px`;
    if (p.maxHeight !== null) el.style.maxHeight = `${p.maxHeight}px`;
  };
  place();
  document.addEventListener("pointerdown", away, true);
  document.addEventListener("wheel", away, { capture: true, passive: true });
  document.addEventListener("keydown", key, true);
  window.addEventListener("resize", closePop);
  window.addEventListener(LEAVE, closePop);
  if (!o.keys) return;
  focusBack = document.activeElement as HTMLElement | null;
  el.querySelector<HTMLElement>("button")?.focus();
}
