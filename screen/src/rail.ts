import { h } from "./ui";
import { signalCount } from "./bots";
import { GROUPS, groupOf, groupPages, keyFor, pageFor, type Page, type PageGroup } from "./nav";

const SVG = "http://www.w3.org/2000/svg";

const ICON: Record<string, string> = {
  link: "M6.4 9.6l3.2-3.2M7.2 4.6l1.3-1.3a2.9 2.9 0 0 1 4.2 4.2l-1.3 1.3M8.8 11.4l-1.3 1.3a2.9 2.9 0 0 1-4.2-4.2l1.3-1.3",
  trade: "M2 13l4-5 3 3 5-7M10 4h4v4",
  daytrade: "M2 2.5h5v5H2zM9 2.5h5v5H9zM2 9.5h5v4H2zM9 9.5h5v4H9z",
  scan: "M7 2a5 5 0 1 0 0 10A5 5 0 0 0 7 2zM11 11l4 4",
  accounts: "M2 4h12v9H2zM2 7h12M10 10h2",
  askj: "M8 1.5a4 4 0 0 0-2.2 7.3V11h4.4V8.8A4 4 0 0 0 8 1.5zM6.2 13h3.6M7 14.5h2M2.5 5.5h1.3M12.2 5.5h1.3",
  kalshi: "M2 13V3M2 8l6-5M2 8l6 5M10 6h4M10 10h4",
  review: "M3 6a5.5 5.5 0 1 1 0 5M3 2v4h4M7 6l4 2-4 2z",
  settings: "M8 5a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM8 1v2M8 13v2M1 8h2M13 8h2M3 3l1.5 1.5M11.5 11.5L13 13M3 13l1.5-1.5M11.5 4.5L13 3",
  bots: "M3 4h10v8H3zM6 2v2M10 2v2M6 8h1M9 8h1",
  windows: "M1.5 2.5h8.5v6.5H1.5zM6 9v4.5h8.5V6H10",
  level2: "M1.5 4h5.5M3.5 7.5h3.5M1 11h6M9 4h3.5M9 7.5h6M9 11h3",
  list: "M5.5 3.5h9M5.5 8h9M5.5 12.5h9M2 3.5h.01M2 8h.01M2 12.5h.01",
  news: "M2.5 2.5h9v11H4A1.5 1.5 0 0 1 2.5 12zM11.5 6h2.3v6a1.5 1.5 0 0 1-1.5 1.5M4.8 5.3h4.4M4.8 8h4.4M4.8 10.7h2.6",
  own: "M7 2.5H2.5v11h11V9M10 2.5h3.5V6M13.5 2.5L7 9",
};

export function icon(key: string): SVGElement {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  const p = document.createElementNS(SVG, "path");
  p.setAttribute("d", ICON[key]);
  svg.append(p);
  return svg;
}

const LAST = "rail.last.";

/** Keeps the page its group's icon opens next time. */
export function rememberPage(path: string) {
  const g = groupOf(path);
  if (!g) return;
  try {
    localStorage.setItem(LAST + g.key, path);
  } catch {
  }
}

function lastPage(g: PageGroup, pages: Page[]): Page {
  let kept: string | null = null;
  try {
    kept = localStorage.getItem(LAST + g.key);
  } catch {
  }
  return pages.find((p) => p.path === kept) ?? pages[0];
}

const named = (p: Page) => {
  const k = keyFor(p.path);
  return k ? `${p.name} (${k})` : p.name;
};

/** The left rail: one icon per group, opening the page last used there. Trade always opens the main screen. */
export function pageRail(current: string, ...foot: HTMLElement[]): HTMLElement {
  const here = groupOf(current);
  const links = GROUPS.map((g) => {
    const listed = groupPages(g);
    const pages = listed.length || g !== here ? listed : [pageFor(current)];
    const real = pages.some((p) => p.real);
    if (!pages.length || (g.hidden && g !== here && !real)) return null;
    const to = g.key === "trade" ? pages[0] : lastPage(g, pages);
    return h(
      "a",
      {
        href: to.path,
        "data-nav": "1",
        class: `rail-a${real ? " real" : ""}`,
        "aria-current": g !== here ? null : to.path === current ? "page" : "true",
        "aria-keyshortcuts": keyFor(to.path),
        title: pages.length > 1 ? `${g.name}: ${named(to)}` : named(to),
      },
      icon(g.key) as unknown as HTMLElement,
      g.name,
      g.key === "askj" ? signalCount() : null,
    );
  });
  return h(
    "nav",
    { class: "rail", "aria-label": "Pages" },
    h("span", { class: "brand", role: "img", "aria-label": "JZ Terminal" }, "JZ"),
    h("div", { class: "rail-pages" }, ...links),
    h("div", { class: "rail-foot" }, ...foot),
  );
}

/** The open group's pages, in the top bar; not on the main screen, nor when only one is listed. */
export function pageTabs(current: string): HTMLElement {
  const g = groupOf(current);
  const pages = g ? groupPages(g) : [];
  const show = pages.length > 1 && current !== "/";
  return h(
    "nav",
    { class: "page-tabs", "aria-label": `${g?.name ?? "Other"} pages`, hidden: !show },
    ...(show ? pages : []).map((p) =>
      h(
        "a",
        {
          href: p.path,
          "data-nav": "1",
          class: `page-tab${p.real ? " real" : ""}`,
          "aria-current": p.path === current ? "page" : null,
          "aria-keyshortcuts": keyFor(p.path),
          title: named(p),
        },
        p.name,
      ),
    ),
  );
}

/** Scrolls a sideways rail or tab row to its lit link. */
export function showLit(row: HTMLElement) {
  const on = row.querySelector<HTMLElement>("[aria-current]");
  if (on && row.scrollWidth > row.clientWidth) row.scrollLeft = Math.max(0, on.offsetLeft - row.clientWidth / 2);
}
