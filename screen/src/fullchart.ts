/** The chart over the whole window, under the top bar: the chart's ⤢ button or F, and Esc to go back. Kept per window. */
const KEY = "jz.fullChart";
let full: HTMLElement | null = null;
let escTook = false;
let escShut = false;
let scrolled = 0;

/** What it never covers: the top bar, a window's account line, an order left on its way, and a red line of the Desk. */
const kept = () =>
  [...document.querySelectorAll("header.top, .money-slot, .left-order, .ws-alerts")].filter((e) => !e.parentElement?.closest("header.top") && (!e.matches(".ws-alerts") || e.querySelector(".note.bad")));

export function placeFullChart() {
  full?.style.setProperty("--full-top", `${Math.round(Math.max(0, ...kept().map((e) => e.getBoundingClientRect().bottom)))}px`);
}
const strip = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(placeFullChart);

/** This chart by its place on the page: a window can have several. */
const where = (panel: Element) => `${location.pathname} ${[...document.querySelectorAll(panel.matches(".dt-chartwrap") ? ".dt-chartwrap" : ".wpanel")].indexOf(panel)}`;

const shown = (b: Element) => getComputedStyle(b).display !== "none";
const pressed = (b: Element | null | undefined) => b?.getAttribute("aria-pressed") === "true";

export function setFullChart(el: HTMLElement | null) {
  if (el === full) return;
  if (!full) scrolled = window.scrollY;
  full?.classList.remove("full-chart");
  strip?.disconnect();
  full = el;
  el?.classList.add("full-chart");
  // The account line is at the page's top: a page scrolled down goes there, and back afterwards.
  if (scrolled) window.scrollTo(0, el ? 0 : scrolled);
  if (el) for (const e of document.querySelectorAll("header.top, .money-slot, .left-order")) strip?.observe(e);
  placeFullChart();
  try {
    if (el) sessionStorage.setItem(KEY, where(el));
    else sessionStorage.removeItem(KEY);
  } catch {
  }
}

export function toggleFullChart(chart: HTMLElement): boolean {
  if (chart.closest(".phone-app")) return false;
  // On the Desk the panel's own button does it: the other panels rest meanwhile.
  const panel = chart.closest<HTMLElement>(".wpanel, .dt-chartwrap");
  const btn = panel?.querySelector<HTMLButtonElement>(".wp-max");
  if (!panel) return false;
  if (btn && (pressed(btn) || (shown(btn) && full !== panel))) btn.click();
  else setFullChart(full === panel ? null : panel);
  return true;
}

/** Once a chart has its size: back to full if this window had this one so. */
export function keepFullChart(chart: HTMLElement) {
  const panel = chart.closest(".wpanel, .dt-chartwrap");
  if (full?.isConnected || !panel) return;
  try {
    if (sessionStorage.getItem(KEY) === where(panel)) toggleFullChart(chart);
  } catch {
  }
}

/** Whether the last Esc was for something open over the chart, or for a box being typed in. */
export const escForOther = () => escTook;
/** Whether the last Esc shut a full chart or was for something open over one: it does nothing more then. */
export const escUsed = () => escShut;

if (typeof window !== "undefined") {
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Escape") return;
      const over = document.querySelector(".cmenu-list:not([hidden]), .wp-pop, .lib-back, .cat-back, .cs-back, .qt-modal-back, .tight.more, .fold.more, .jz-sel-bar:not([hidden]), .jz-note-pop:not([hidden]), .draw-info.open, .draw-layer.active, .ob-open, .cv-count.open, .cv-src-says:not([hidden]), .money-slot [aria-expanded=\"true\"]") !== null;
      escTook = over || Boolean(document.activeElement?.matches("input, textarea, select"));
      const shut = !escTook && full !== null && !pressed(full.querySelector(".wp-max"));
      escShut = over || shut;
      if (shut) setFullChart(null);
    },
    true,
  );
}
