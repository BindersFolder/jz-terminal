export const BOOKS = ["bot1", "bot1_ai", "claude", "me"] as const;
export const MAX_DOLLARS = 1_000_000;

export interface LimitRow {
  strategy: string;
  per_order: number;
  per_day: number;
}

export function limitProblems(rows: LimitRow[], meMoney: number | null): string[] {
  const out: string[] = [];
  for (const r of rows) {
    if (!(BOOKS as readonly string[]).includes(r.strategy)) {
      out.push(`${r.strategy} is not a book the screen sets`);
      continue;
    }
    for (const [what, v] of [["per-order", r.per_order], ["per-day", r.per_day]] as const) {
      if (!Number.isFinite(v) || v <= 0 || v > MAX_DOLLARS)
        out.push(`${r.strategy}: the ${what} limit must be above $0 and at most $1,000,000`);
    }
    if (r.per_order > r.per_day) out.push(`${r.strategy}: the per-order limit is over the per-day limit`);
  }
  if (meMoney !== null && (!Number.isFinite(meMoney) || meMoney <= 0 || meMoney > MAX_DOLLARS))
    out.push("the me book's money must be above $0 and at most $1,000,000");
  return out;
}

export function tickerOk(t: string): boolean {
  return /^[A-Za-z0-9.\-]{1,12}$/.test(t.trim());
}

export function parseTickers(text: string): string[] {
  return text
    .split(/[\s,]+/)
    .map((t) => t.trim().toUpperCase())
    .filter((t) => t.length > 0);
}

export function passwordProblem(a: string, b: string): string | null {
  if ([...a].length < 12) return "The password needs at least 12 characters.";
  if (a.trim() !== a) return "The password may not start or end with a space.";
  if (a !== b) return "The two passwords differ.";
  return null;
}
