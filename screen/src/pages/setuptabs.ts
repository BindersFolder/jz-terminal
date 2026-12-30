import { h, clear } from "../ui";
import { isOutside } from "./setupcards";

export type TabId = "signin" | "brokers" | "news" | "alerts";

export const TABS: { id: TabId; name: string; logins: string[] }[] = [
  { id: "signin", name: "Sign-in", logins: [] },
  { id: "brokers", name: "Brokers", logins: ["paper_pin", "kalshi_demo", "kalshi_live", "schwab", "alpaca", "webull"] },
  { id: "news", name: "News and data", logins: ["bigdata", "finnhub", "wirealpha", "marketnews", "browserbase"] },
  { id: "alerts", name: "Alerts and ASKJ", logins: ["telegram"] },
];

const KEPT = "setup.tab";
const NOT_TESTED = "Test has not been run since it was saved";

export function firstTab(search: string, kept: string | null): TabId {
  const ids = TABS.map((t) => t.id as string);
  const asked = new URLSearchParams(search).get("tab");
  if (asked !== null) return (ids.includes(asked) ? asked : ids[0]) as TabId;
  return (kept && ids.includes(kept) ? kept : ids[0]) as TabId;
}

export function attention(s: any, providers: any[]): Record<TabId, string[]> {
  const out: Record<TabId, string[]> = { signin: [], brokers: [], news: [], alerts: [] };
  for (const t of TABS)
    for (const name of t.logins) {
      if (name === "paper_pin" && s?.ibkr_off === true) continue;
      const l = s?.logins?.[name];
      if (l?.state !== "saved") continue;
      const title = String(l.title ?? name);
      out[t.id].push(!l.why || l.why === NOT_TESTED ? `${title}: saved, not tested` : `${title}: ${l.why}`);
    }
  for (const p of providers.filter(isOutside)) {
    if (!p.on || p.kind === "moomoo") continue;
    const name = String(p.name ?? p.code);
    if (p.kind === "sec" && !s?.sec_email) out.news.push(`${name}: on, with no contact email`);
    if (p.kind !== "sec" && (s?.logins?.[p.kind]?.state ?? "not_set") === "not_set") out.news.push(`${name}: on, with no key`);
  }
  return out;
}

export function setupTabs(root: HTMLElement, s: any, panes: Record<TabId, (HTMLElement | null)[]>, providers: { list: () => any[]; on: (d: (ps: any[]) => void) => void }): void {
  let status = s;
  const tabs = {} as Record<TabId, HTMLButtonElement>;
  const marks = {} as Record<TabId, HTMLElement>;
  const bodies = {} as Record<TabId, HTMLElement>;
  for (const t of TABS) {
    marks[t.id] = h("span", { class: "tab-mark" });
    tabs[t.id] = h(
      "button",
      { type: "button", role: "tab", id: `setup-tab-${t.id}`, "aria-controls": `setup-pane-${t.id}`, "data-tab": t.id },
      t.name,
      marks[t.id],
    ) as HTMLButtonElement;
    bodies[t.id] = h(
      "div",
      { role: "tabpanel", id: `setup-pane-${t.id}`, "aria-labelledby": `setup-tab-${t.id}`, class: "setup-pane" },
      ...panes[t.id],
    );
  }
  const show = (id: TabId) => {
    for (const t of TABS) {
      const on = t.id === id;
      tabs[t.id].setAttribute("aria-selected", String(on));
      tabs[t.id].tabIndex = on ? 0 : -1;
      bodies[t.id].hidden = !on;
    }
    try {
      localStorage.setItem(KEPT, id);
    } catch {
    }
    const u = new URL(location.href);
    u.searchParams.set("tab", id);
    history.replaceState(history.state, "", `${u.pathname}${u.search}${u.hash}`);
  };
  const mark = () => {
    const need = attention(status, providers.list());
    for (const t of TABS) {
      const words = need[t.id];
      if (!words.length) {
        clear(marks[t.id]);
        continue;
      }
      const said = words.join("; ");
      clear(marks[t.id], h("span", { class: "tab-dot", role: "img", title: said, "aria-label": `needs a look: ${said}` }, "●"));
    }
  };
  const list = h("div", { class: "setup-tabs", role: "tablist", "aria-label": "Setup" }, ...TABS.map((t) => tabs[t.id]));
  list.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest("[data-tab]") as HTMLElement | null;
    if (b) show(b.dataset.tab as TabId);
  });
  list.addEventListener("keydown", (e) => {
    const ids = TABS.map((t) => t.id);
    const at = ids.indexOf((document.activeElement as HTMLElement | null)?.dataset?.tab as TabId);
    if (at < 0) return;
    const to = e.key === "ArrowRight" ? (at + 1) % ids.length : e.key === "ArrowLeft" ? (at + ids.length - 1) % ids.length : e.key === "Home" ? 0 : e.key === "End" ? ids.length - 1 : -1;
    if (to < 0) return;
    e.preventDefault();
    show(ids[to]);
    tabs[ids[to]].focus();
  });
  const seen = (e: Event) => {
    if (!list.isConnected) return window.removeEventListener("station:setup-status", seen);
    status = (e as CustomEvent).detail ?? status;
    mark();
  };
  window.addEventListener("station:setup-status", seen);
  providers.on(() => mark());
  let kept: string | null = null;
  try {
    kept = localStorage.getItem(KEPT);
  } catch {
    kept = null;
  }
  clear(root, list, ...TABS.map((t) => bodies[t.id]));
  show(firstTab(location.search, kept));
}
