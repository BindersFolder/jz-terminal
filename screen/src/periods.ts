import type { Acct } from "./money";

/** One account's P&L since Monday, the 1st or January 1, as the server made it. */
export interface Period {
  key: string;
  label: string;
  dollars: number;
  /** The first day counted (YYYY-MM-DD); late: the period itself began before it. */
  from: string;
  late: boolean;
  /** Trading days since then with no figure. */
  missing: number;
  /** Today's figure is left out until the open. */
  waits?: boolean;
  worked: boolean;
  src: string;
}

export const PERIODS = ["Week's P&L", "Month's P&L", "Year's P&L"];

const day = (iso: string) => new Date(`${iso}T00:00:00Z`).toLocaleDateString("en-US", { month: "short", day: "numeric", timeZone: "UTC" });

/** What a period lacks: "since Dec 24, 2 days missing, today counts from 9:30". Empty when it is whole. */
export function sinceWords(p: Period): string {
  return [p.late ? `since ${day(p.from)}` : "", p.missing ? `${p.missing} day${p.missing === 1 ? "" : "s"} missing` : "", p.waits ? "today counts from 9:30" : ""].filter(Boolean).join(", ");
}

/** The periods worth a line: one that covers the very days of an earlier one is left out. */
export function periodsOf(a: Acct): Period[] {
  const all = a.periods ?? [];
  return all.filter((p, i) => !all.slice(0, i).some((q) => q.from === p.from));
}

/** Why an account with a day figure lacks a period, in words. */
export function noPeriod(a: Acct): string | null {
  if (!a.read || !a.periods_why || !a.pnls.some((p) => p.key === "day")) return null;
  const has = (a.periods ?? []).map((p) => p.label);
  const lacks = has.length ? PERIODS.filter((l) => !has.includes(l)) : PERIODS.slice(0, 1);
  return `No ${lacks.join(", ")}: ${a.periods_why}.`;
}
