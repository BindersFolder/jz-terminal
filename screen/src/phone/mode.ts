import { pageFor } from "../nav";

const KEY = "phone.mode";
/** Kept once this window has shown the phone layout: its full layout then has a way back. */
const CAME = "phone.came";

const here = () => location.pathname === "/phone" || location.pathname.startsWith("/phone/");

/** The phone layout: opened at /phone, and kept for this window until the full one is asked for. */
export function phoneMode(): boolean {
  try {
    if (here()) keepPhone();
    return here() || sessionStorage.getItem(KEY) === "1";
  } catch {
    return here();
  }
}

export function keepPhone(): void {
  try {
    sessionStorage.setItem(KEY, "1");
    sessionStorage.setItem(CAME, "1");
  } catch {
    /* a browser that keeps nothing goes by the address */
  }
}

export function leavePhone(): void {
  try {
    sessionStorage.removeItem(KEY);
  } catch {
    /* nothing was kept */
  }
}

/** The full layout's own address, typed or gone forward to, opens it whatever this window showed before. */
export function openedAt(): void {
  if (location.pathname === "/") leavePhone();
}

/** Whether the full layout shows its way back: the window came from the phone layout, or is a Home Screen app under a finger. */
export function phoneNear(): boolean {
  try {
    if (sessionStorage.getItem(CAME) === "1") return true;
  } catch {
    /* nothing was kept */
  }
  const is = (q: string) => window.matchMedia?.(q)?.matches === true;
  return is("(pointer: coarse)") && (is("(display-mode: standalone)") || (navigator as { standalone?: boolean }).standalone === true);
}

export const TABS = [
  { key: "trade", name: "Trade", path: "/phone" },
  { key: "scan", name: "Scan", path: "/phone/scan" },
  { key: "accounts", name: "Accounts", path: "/phone/accounts" },
  { key: "askj", name: "AskJ", path: "/phone/askj" },
  { key: "more", name: "More", path: "/phone/more" },
] as const;
export type TabKey = (typeof TABS)[number]["key"];

/** The full layout's pages that have a tab of their own here. */
const SAME: Record<string, string> = { "/": "/phone", "/daytrade": "/phone", "/scanner": "/phone/scan", "/accounts": "/phone/accounts", "/holdings": "/phone/accounts", "/askj": "/phone/askj" };

/** A link inside a page, as the phone opens it. */
export function phonePath(to: string): string {
  const u = new URL(to, location.origin);
  return (SAME[u.pathname] ?? u.pathname) + u.search;
}

/** What the phone layout shows at an address: a tab, a page of the full layout under More, or the Trade tab for one it does not know. */
export function phoneAddress(at: string): string {
  const u = new URL(at, location.origin);
  const path = u.pathname.replace(/(.)\/+$/, "$1");
  const to = SAME[path] ?? path;
  const known = TABS.some((t) => t.path === to) || pageFor(to).path === to;
  return (known ? to : "/phone") + u.search;
}

/** In play and the Bots page belong to AskJ, whose tab leads to them; every other page is under More. */
export const tabOf = (path: string): TabKey => TABS.find((t) => t.path === path)?.key ?? (path === "/bots" || path === "/inplay" ? "askj" : "more");
