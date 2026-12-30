export function money(x: unknown): string {
  if (typeof x !== "number" || !Number.isFinite(x)) return "—";
  const s = Math.abs(x).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  return (x < 0 ? "−$" : "$") + s;
}

export function shares(x: unknown): string {
  if (typeof x !== "number" || !Number.isFinite(x)) return "—";
  return x.toLocaleString("en-US", { minimumFractionDigits: 4, maximumFractionDigits: 4 });
}

export function price(x: unknown): string {
  if (typeof x !== "number" || !Number.isFinite(x)) return "—";
  return "$" + x.toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 4 });
}

export function nyTime(iso: unknown): string {
  if (typeof iso !== "string" || !iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return (
    d.toLocaleString("en-US", {
      timeZone: "America/New_York",
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit",
    }) + " NY"
  );
}

export function clock(iso: unknown, seconds = false): string {
  if (typeof iso !== "string" || !iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d
    .toLocaleTimeString("en-US", { timeZone: "America/New_York", hour: "numeric", minute: "2-digit", ...(seconds ? { second: "2-digit" } : {}) })
    .replace(" AM", " am")
    .replace(" PM", " pm");
}

export function cents(x: unknown): string {
  if (typeof x !== "number" || !Number.isFinite(x)) return "—";
  return `${Number.isInteger(x) ? x : x.toFixed(2)}¢`;
}

export function centsMoney(x: unknown): string {
  return typeof x === "number" ? money(x / 100) : "—";
}

export function localToRfc3339(v: string): string | null {
  if (!v) return null;
  const d = new Date(v);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}
