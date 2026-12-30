/** A line may break after "…": a word joiner, which shows as nothing, keeps the digits with it. */
const whole = (s: string) => s.replace(/…(?=\w)/g, "…\u2060");

/** A Webull account as the picker names it, always with the last 4 of its id: a list position or a type alone can move to another account. */
export function webullName(v: any, id: unknown): string {
  const s = String(id ?? "");
  if (!s) return "";
  const a = ((Array.isArray(v?.accounts) ? v.accounts : []) as any[]).find((x) => String(x.account_id) === s);
  const named = a?.label ? String(a.label) : a?.account_type ? String(a.account_type) : "";
  return whole(named ? `${named} (…${s.slice(-4)})` : `…${s.slice(-4)}`);
}
