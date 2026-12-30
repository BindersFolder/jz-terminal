import { h, num, hint } from "./ui";

const text = (x: unknown): string | null => (typeof x === "string" && x.trim() ? x : null);

/** The Preview's fee line, its parts on hover, then each line the broker's account read gives, each with its source. Shown only; a line not whole is left out. */
export function feeLines(d: any): HTMLElement[] {
  const out: HTMLElement[] = [];
  const f = d?.fees;
  const line = text(f?.line);
  if (line) out.push(feeLine(line, text(f?.parts), text(f?.src)));
  if (Array.isArray(d?.limits))
    for (const l of d.limits) {
      const said = text(l?.line);
      if (said) out.push(h("p", { class: "small dim" }, num(said, text(l?.src))));
    }
  return out;
}

/** The line with its source on the number and its parts behind ?, on hover and on tap. */
function feeLine(line: string, parts: string | null, src: string | null): HTMLElement {
  return h("p", { class: "small dim fee-line" }, num(line, src), parts ? [" ", hint(parts, "the fees")] : null);
}

const cents = (x: number) => `$${x.toFixed(2)}`;
const isNum = (x: unknown): x is number => typeof x === "number" && Number.isFinite(x);
const feeMoney = (x: number) => (x === 0 ? "$0" : x < 0.005 ? "under $0.01" : cents(x));

/** Schwab's own commission and fees in one line; the terminal's estimate only when Schwab gave neither. */
export function schwabFeeLine(r: any): HTMLElement | null {
  const p = r?.preview ?? {};
  const c = isNum(p.commission) ? p.commission : null;
  const f = isNum(p.fees) ? p.fees : null;
  if (c !== null || f !== null) {
    const parts = `Commission ${c === null ? "not given" : cents(c)} · Fees ${f === null ? "not given" : cents(f)}, from Schwab's preview`;
    // A figure Schwab left out is said unknown, never added as zero.
    const line =
      c !== null && f !== null
        ? `Fees ${feeMoney(c + f)} · Schwab's`
        : c !== null
          ? `Commission ${feeMoney(c)} · fees not known · Schwab's`
          : `Fees ${feeMoney(f as number)} · commission not known · Schwab's`;
    return feeLine(line, parts, text(r?.src));
  }
  const est = r?.fees_est;
  const line = text(est?.line);
  return line ? feeLine(line, text(est?.parts), text(est?.src)) : null;
}
