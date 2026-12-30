import { get, post, errorOf } from "../api";
import { h, num, note, clear, hint } from "../ui";

export const DEFAULT_CHECKLIST_ITEMS = [
  "Daily chart resistance",
  "200 EMA",
  "Gaps",
  "Recent IPO / reverse split",
  "Country",
  "Borrow if known",
  "News freshness",
];

export interface ChecklistHandle {
  el: HTMLElement;
  show(symbol: string): Promise<void>;
}

export function checklistPanel(onChanged?: () => void): ChecklistHandle {
  const ticksHost = h("div", {});
  const editorHost = h("div", {});
  const msg = h("div", { "aria-live": "polite" });
  let currentSym = "";
  let currentDay = "";

  const renderEditor = (rawItems: string[], custom: boolean) => {
    const area = h("textarea", { rows: "5", maxlength: "1800", "aria-label": "Checklist items, one per line" }, rawItems.join("\n")) as HTMLTextAreaElement;
    const save = h("button", { type: "button", class: "mini" }, "Save items");
    const reset = h("button", { type: "button", class: "mini" }, "Reset defaults");
    save.addEventListener("click", async () => {
      const items = area.value
        .split("\n")
        .map((s) => s.trim())
        .filter((s) => s.length > 0);
      const a = await post("/api/scanner/checklist/items", { items });
      const e = errorOf(a);
      if (e) return clear(msg, note(e, "bad"));
      clear(msg, note("Checklist items saved.", "good"));
      await show(currentSym);
      onChanged?.();
    });
    reset.addEventListener("click", async () => {
      const a = await post("/api/scanner/checklist/items", { reset: true });
      const e = errorOf(a);
      if (e) return clear(msg, note(e, "bad"));
      clear(msg, note("Checklist reset to defaults.", "good"));
      await show(currentSym);
      onChanged?.();
    });
    clear(
      editorHost,
      h(
        "details",
        { class: "chk-edit" },
        h("summary", {}, "Edit checklist items"),
        area,
        h("div", { class: "row" }, save, custom ? reset : null),
      ),
    );
  };

  const paintTicks = (d: any) => {
    currentDay = String(d.day ?? "");
    const sym = typeof d.symbol === "string" ? d.symbol : "";
    const items: { label: string; checked: boolean }[] = d.items ?? [];
    renderEditor(d.raw_items ?? items.map((x) => x.label), d.custom === true);
    if (!sym) {
      clear(ticksHost, h("p", { class: "dim" }, "Click a scanner row to check it."));
      return;
    }
    const countNode = h("span", {});
    const updateCount = (c: number, t: number, src?: string) => {
      clear(countNode, num(`${c} / ${t} checked`, src));
    };
    updateCount(Number(d.checked_count ?? 0), Number(d.total_count ?? items.length), d.src);

    const boxes: { label: string; box: HTMLInputElement }[] = [];
    const list = items.map((it) => {
      const box = h("input", { type: "checkbox", checked: it.checked === true, "aria-label": `Check ${it.label}` }) as HTMLInputElement;
      box.checked = it.checked === true;
      boxes.push({ label: String(it.label), box });
      box.addEventListener("change", async () => {
        const checked = boxes.filter((b) => b.box.checked).map((b) => b.label);
        const a = await post("/api/scanner/checklist", { symbol: sym, day: currentDay || undefined, checked });
        const e = errorOf(a);
        if (e) return clear(msg, note(e, "bad"));
        const next = a.data?.checklist;
        updateCount(Number(next?.checked_count ?? checked.length), Number(next?.total_count ?? items.length), next?.src ?? d.src);
        onChanged?.();
      });
      return h("label", { class: "chk-row" }, box, " ", String(it.label));
    });

    clear(
      ticksHost,
      h("div", { class: "row", style: "margin-bottom:4px" }, h("span", { class: "sym" }, sym), h("span", { class: "dim" }, currentDay), countNode),
      h("div", { class: "chk-list" }, ...list),
    );
  };

  const show = async (symbol: string) => {
    currentSym = symbol.trim().toUpperCase();
    const url = currentSym ? `/api/scanner/checklist?symbol=${encodeURIComponent(currentSym)}` : "/api/scanner/checklist";
    const r = await get(url);
    const e = errorOf(r);
    if (e) {
      clear(ticksHost, currentSym ? note(e, "bad") : h("p", { class: "dim" }, "Click a scanner row to check it."));
      return;
    }
    paintTicks(r.data ?? {});
  };

  void show(currentSym);
  const el = h(
    "section",
    { class: "panel chk-panel" },
    h("h2", {}, "Pre-market checklist", hint("Per-candidate daily-chart and catalyst checks for the clicked scanner row. Ticks are saved per symbol per day and never block, size or send any order.", "the pre-market checklist")),
    ticksHost,
    msg,
    editorHost,
  );
  return { el, show };
}
