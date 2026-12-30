import { intersect, placeTip, tipWidth, type Box } from "./tip";

export type Child = Node | string | number | null | undefined | false | Child[];
type Attrs = Record<string, string | number | boolean | EventListener | null | undefined>;

export function h(tag: string, attrs: Attrs = {}, ...children: Child[]): HTMLElement {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v as EventListener);
    else if (v === true) el.setAttribute(k, "");
    else el.setAttribute(k, String(v));
  }
  add(el, children);
  return el;
}

function add(el: HTMLElement, children: Child[]) {
  for (const c of children) {
    if (c === null || c === undefined || c === false) continue;
    if (Array.isArray(c)) add(el, c);
    else if (c instanceof Node) el.appendChild(c);
    else el.appendChild(document.createTextNode(String(c)));
  }
}

export function num(text: string, src?: string | null, cls = ""): HTMLElement {
  if (!src) return h("span", { class: `num ${cls}` }, text);
  return h(
    "button",
    { class: `num sourced ${cls}`, type: "button", "data-src": src, title: src, "aria-label": `${text}, from ${src}` },
    text,
  );
}

export function label(text: string): HTMLElement {
  return h("span", { class: "label" }, text);
}

export function field(name: string, value: Node | string): HTMLElement {
  return h("div", { class: "field" }, label(name), h("div", { class: "value" }, value));
}

export function panel(title: string, ...children: Child[]): HTMLElement {
  return h("section", { class: "panel" }, h("h2", {}, title), ...children);
}

export function panelHint(title: string, explain: string, ...children: Child[]): HTMLElement {
  return h("section", { class: "panel" }, h("h2", {}, title, hint(explain, title)), ...children);
}

export function note(text: string, kind: "info" | "warn" | "bad" | "good" = "info"): HTMLElement {
  return h("p", { class: `note ${kind}` }, text);
}

/** Lines at the edge of the window, which stay when the page or the panel they came from is gone. */
export function pageBanners(): HTMLElement {
  let host = document.querySelector(".qs-banner-host") as HTMLElement | null;
  if (!host) {
    host = h("div", { class: "qs-banner-host" });
    document.body.append(host);
  }
  return host;
}

export function clear(el: HTMLElement, ...children: Child[]) {
  el.replaceChildren();
  add(el, children);
}

export const SOURCE_SHOWN_MS = 10_000;

export function wireSources(strip: HTMLElement) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const close = () => {
    strip.hidden = true;
    clearTimeout(timer);
    timer = undefined;
  };
  document.addEventListener("click", (e) => {
    const at = e.target as HTMLElement | null;
    if (at && strip.contains(at)) return;
    const t = at?.closest?.("[data-src]") as HTMLElement | null;
    if (!t) return strip.hidden ? undefined : close();
    const keys = document.querySelector("nav.fkeys")?.getBoundingClientRect();
    strip.style.bottom = keys && keys.height > 0 ? `${Math.max(0, window.innerHeight - keys.top)}px` : "0px";
    strip.hidden = false;
    clear(strip, h("button", { type: "button", class: "src-x", "aria-label": "Close source" }, "×"), h("span", { class: "label" }, "source"), " ", t.dataset.src ?? "");
    clearTimeout(timer);
    timer = setTimeout(close, SOURCE_SHOWN_MS);
  }, true);
  strip.addEventListener("click", close);
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !strip.hidden) close();
  });
}

let hintCount = 0;
export function hint(text: string, about = "this"): HTMLElement {
  const id = `hint-${++hintCount}`;
  const tip = h("span", { class: "hint-tip", role: "tooltip", id }, text);
  const btn = h("button", { type: "button", class: "hint-btn", "aria-label": `Explain ${about}`, "aria-describedby": id, "aria-expanded": "false" }, "?") as HTMLButtonElement;
  const wrap = h("span", { class: "hint" }, btn, tip);
  btn.addEventListener("click", (e) => {
    e.stopPropagation();
    const open = !wrap.classList.contains("open");
    closeHints();
    wrap.classList.toggle("open", open);
    btn.setAttribute("aria-expanded", String(open));
    if (open) placeHint(wrap);
  });
  wrap.addEventListener("mouseenter", () => placeHint(wrap));
  btn.addEventListener("focus", () => placeHint(wrap));
  return wrap;
}

function paneOf(el: Element): Box {
  const win: Box = { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight };
  const pane = el.closest(".wpanel, .panel");
  if (!pane) return win;
  const r = pane.getBoundingClientRect();
  const b = intersect(win, { left: r.left, top: r.top, right: r.right, bottom: r.bottom });
  return b.right - b.left < 160 ? win : b;
}

export function placeHint(wrap: HTMLElement) {
  const btn = wrap.querySelector(".hint-btn") as HTMLElement | null;
  const tip = wrap.querySelector(".hint-tip") as HTMLElement | null;
  if (!btn || !tip) return;
  const bounds = paneOf(wrap);
  if (bounds.right - bounds.left <= 0 || bounds.bottom - bounds.top <= 0) return;
  tip.style.position = "fixed";
  tip.style.maxWidth = `${tipWidth(bounds)}px`;
  tip.style.maxHeight = "";
  tip.style.left = "0px";
  tip.style.top = "0px";
  tip.style.right = "auto";
  tip.style.visibility = "hidden";
  tip.style.display = "block";
  const size = tip.getBoundingClientRect();
  const r = btn.getBoundingClientRect();
  const at: Box = { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
  let p = placeTip(at, { width: size.width, height: size.height }, bounds);
  if (p.maxHeight != null) p = placeTip(at, { width: size.width, height: size.height }, { ...bounds, top: 0, bottom: window.innerHeight });
  tip.style.left = `${p.left}px`;
  tip.style.top = `${p.top}px`;
  if (p.maxHeight != null) tip.style.maxHeight = `${p.maxHeight}px`;
  tip.style.display = "";
  tip.style.visibility = "";
}

export function closeHints() {
  for (const w of document.querySelectorAll(".hint.open")) {
    w.classList.remove("open");
    w.querySelector(".hint-btn")?.setAttribute("aria-expanded", "false");
  }
}

if (typeof document !== "undefined") {
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      const focused = document.activeElement as HTMLElement | null;
      closeHints();
      if (focused?.classList.contains("hint-btn")) focused.blur();
    }
  });
  document.addEventListener("click", (e) => {
    if (!(e.target as HTMLElement | null)?.closest?.(".hint")) closeHints();
  });
  const again = () => {
    for (const w of document.querySelectorAll(".hint.open, .hint:hover")) placeHint(w as HTMLElement);
  };
  document.addEventListener("scroll", again, { capture: true, passive: true });
  window.addEventListener("resize", again);
}

/** "⋯": opens what did not fit, over what is under it. A click elsewhere or Esc closes it. */
export function moreButton(host: HTMLElement, what: string, after: (open: boolean) => void = () => {}): HTMLButtonElement {
  const btn = h("button", { type: "button", class: "mini more-btn", title: "More", "aria-label": `${what}: more`, "aria-expanded": "false", onclick: () => set(!host.classList.contains("more")) }, "⋯") as HTMLButtonElement;
  const away = (e: Event) => {
    if (e instanceof KeyboardEvent ? e.key !== "Escape" : e.composedPath().includes(host)) return;
    // What is out of sight cannot keep the keyboard.
    if (e instanceof KeyboardEvent && host.contains(document.activeElement)) btn.focus();
    set(false);
  };
  const set = (on: boolean) => {
    host.classList.toggle("more", on);
    btn.setAttribute("aria-expanded", String(on));
    for (const type of ["pointerdown", "keydown"]) (on ? document.addEventListener : document.removeEventListener).call(document, type, away);
    after(on);
  };
  // Tab to a part that did not fit opens the row, and leaving it closes it again.
  host.addEventListener("focusin", (e) => {
    const part = parts(host).find((c) => c.contains(e.target as Node));
    if (part && part !== btn && host.matches(".one-line.tight:not(.more)") && part.offsetTop >= host.clientHeight - 2) set(true);
  });
  host.addEventListener("focusout", (e) => {
    if (e.relatedTarget && !host.contains(e.relatedTarget as Node)) set(false);
  });
  return btn;
}

export interface Fold {
  /** The "⋯" with what it opens: put this in the row. */
  el: HTMLElement;
  open: () => void;
  close: () => void;
  /** Asks for the word on the button again. A change in the folded parts does so by itself. */
  say: () => void;
}

/** A "⋯" on purpose, for what is used less. The parts stay in the page, so `.click()`, hotkeys and commands work on them while it is closed; `.focus()` needs `open()` first.
 *  `state` gives the word or two to show beside the "⋯" when something in it is not as usual ("Sync off"), or null. For a warning it gives an element with class "warn". Never fold a warning itself.
 *  `title` is a word to show in place of the "⋯" ("Strategies ▾"). */
export function fold(parts: Child[], name: string, state?: () => Child, title?: () => string): Fold {
  const pop = h("div", { class: "fold-pop", role: "group", "aria-label": name, popover: "manual" }, ...parts);
  const el = h("span", { class: "fold" });
  const place = () => {
    if (!el.classList.contains("more")) return;
    const at = pop.scrollTop;
    pop.style.maxHeight = "";
    const size = pop.getBoundingClientRect();
    const p = placeTip(btn.getBoundingClientRect(), size, { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight });
    pop.style.left = `${p.left}px`;
    pop.style.top = `${p.top}px`;
    if (p.maxHeight !== null) pop.style.maxHeight = `${p.maxHeight}px`;
    pop.scrollTop = at;
  };
  const scrolled = (e: Event) => pop.contains(e.target as Node) || place();
  // Closed by its class alone: an order form's guard reads `hidden` and inline styles as "not on the page".
  const btn = moreButton(el, name, (on) => {
    // The top layer: no panel's edge cuts it off and nothing lies over it.
    if ("togglePopover" in pop && pop.isConnected) pop.togglePopover(on);
    (on ? window.addEventListener : window.removeEventListener).call(window, "resize", place);
    (on ? document.addEventListener : document.removeEventListener).call(document, "scroll", scrolled, true);
    place();
  });
  const say = () => {
    const word = state?.();
    const says = word ? h("span", { class: "fold-says" }, word) : null;
    clear(btn, title ? `${title()} ▾` : "⋯", says);
    btn.setAttribute("aria-label", `${title?.() ?? name}: more${says ? `, ${says.textContent}` : ""}`);
  };
  const set = (on: boolean) => () => void (el.classList.contains("more") !== on && btn.click());
  el.append(btn, pop);
  pop.addEventListener("change", say);
  new MutationObserver(() => (say(), place())).observe(pop, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["class", "hidden", "disabled", "aria-pressed", "aria-checked", "data-odd"] });
  say();
  return { el, open: set(true), close: set(false), say };
}

/** The row's parts, also those in a wrapper that is laid out as if it were not there. */
const parts = (row: Element) => [...row.children].flatMap((c) => (getComputedStyle(c).display === "contents" ? [...c.children] : [c])) as HTMLElement[];

/** Marks a row that does not fit on one line: its "⋯" then shows. */
export function fitNow(row: Element) {
  row.classList.remove("tight");
  const kids = parts(row).filter((c) => c.offsetParent !== null && !c.matches(".more-btn"));
  if (!kids.length) return;
  const top = Math.min(...kids.map((c) => c.offsetTop + c.offsetHeight));
  const cut = (c: HTMLElement) => row.classList.contains("one-line") && c.scrollWidth > c.clientWidth + 1 && c.clientWidth > 0;
  row.classList.toggle("tight", kids.some((c) => c.offsetTop >= top || cut(c)));
}
const rowFit = typeof ResizeObserver === "undefined" ? null : new ResizeObserver((all) => all.forEach((x) => fitNow(x.target)));
/** Keeps to it as the row's size changes; a row whose words change calls `fitNow` too. */
export const fitRow = (row: HTMLElement) => rowFit?.observe(row);

export function wpanel(n: number, title: string, area: string, strip: (Node | string)[], ...body: (Node | string | null)[]): HTMLElement {
  return h(
    "section",
    { class: `wpanel area-${area}`, "aria-labelledby": `wp-${area}` },
    h("div", { class: "wp-strip" }, h("h2", { id: `wp-${area}` }, `${n} · ${title}`), ...strip),
    h("div", { class: "wp-body" }, ...body),
  );
}
