import { fold, h, type Child, type Fold } from "./ui";

/** One group in the top bar's "⋯". */
export const moreSection = (name: string, ...parts: Child[]): HTMLElement => h("section", { class: "more-sec" }, h("h3", {}, name), ...parts);

/** What is not as usual among the folded parts, in a word or two: a part says so in its `data-odd`, and with `data-odd-warn` in amber. */
export function oddWords(parts: HTMLElement[]): HTMLElement | null {
  const odd = parts.flatMap((p) => [p, ...p.querySelectorAll<HTMLElement>("[data-odd]")]).filter((e) => e.dataset.odd);
  if (!odd.length) return null;
  const warn = (e: HTMLElement) => Number("oddWarn" in e.dataset);
  const words = odd.sort((a, b) => warn(b) - warn(a)).slice(0, 2).flatMap((e, i) => [i ? " · " : "", h("span", { class: warn(e) ? "warn" : "" }, e.dataset.odd!)]);
  return h("span", {}, ...words);
}

export function setOdd(e: HTMLElement, word: string | null, warn = false) {
  e.dataset.odd = word ?? "";
  if (warn && word) e.dataset.oddWarn = "1";
  else delete e.dataset.oddWarn;
}

/** The top bar's "⋯". What opens a page or a dialog from it closes it. */
export function topMore(...sections: HTMLElement[]): Fold {
  const f = fold(sections, "Pages, layout and settings", () => oddWords(sections));
  f.el.classList.add("top-more");
  f.el.addEventListener("click", () => setTimeout(() => document.querySelector(".cat-back, .lib-back, .qt-modal-back") && f.close()));
  return f;
}
