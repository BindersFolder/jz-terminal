import { get, post, errorOf } from "./api";
import { h, clear, note, num, panelHint } from "./ui";
import { tapButtons } from "./keys";

export function linesBody(f: FormData): Record<string, number> | string {
  const out: Record<string, number> = {};
  for (const k of ["order_pct", "day_pct", "order_second_pct", "day_second_pct"]) {
    const v = Number(f.get(k));
    if (!(v > 0 && v <= 100)) return "Each line: a percent above 0, up to 100.";
    out[k] = v;
  }
  if (out.order_pct > out.order_second_pct || out.day_pct > out.day_second_pct) return "A first line cannot be above its second line.";
  return out;
}

export async function optionLinesPanel(): Promise<HTMLElement> {
  const body = h("div", {});
  const box = panelHint(
    "Option lines · your book",
    "Option buy caps as % of daily book value. Over line 1 requires a ticket checkbox; over line 2 requires password/key. Sales to close are never blocked.",
    body,
  );
  async function paint(said?: HTMLElement) {
    const r = await get("/api/limits/options");
    if (errorOf(r)) return clear(body, note(errorOf(r)!, "bad"));
    const d = r.data;
    if (!(d.lines ?? []).length) return clear(body, num(d.lines_words ?? "The lines are not in the store now.", d.src), said ?? null);
    const msg = h("div", { "aria-live": "polite" });
    const inputs = (d.lines ?? []).map((l: any) =>
      h("label", { class: "row" }, h("input", { name: l.name, type: "number", min: "0.01", max: "100", step: "0.01", value: String(l.pct), "aria-label": l.words }), " ", num(l.words, d.src)),
    );
    const pw = d.live ? (h("input", { type: "password", autocomplete: "current-password", "aria-label": "Your screen password" }) as HTMLInputElement) : null;
    const form = h("form", {}, ...inputs, pw ? h("label", {}, "Password ", pw) : null, h("button", { type: "submit" }, "Save")) as HTMLFormElement;
    const save = async (proof?: Record<string, unknown>) => {
      const b = linesBody(new FormData(form));
      if (typeof b === "string") return clear(msg, note(b, "bad"));
      const v = await post("/api/limits/options", { ...b, ...(proof ?? {}) });
      if (errorOf(v)) return clear(msg, note(`Not changed: ${errorOf(v)}`, "bad"));
      await paint(note("Saved. In effect at the next Preview.", "good"));
    };
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      void save(pw && pw.value ? { password: pw.value } : undefined);
    });
    clear(body, num(d.value_words, d.src), form, d.live ? tapButtons(d.proof_action, (p) => save(p as any), msg) : null, msg, said ?? null);
  }
  await paint();
  return box;
}
