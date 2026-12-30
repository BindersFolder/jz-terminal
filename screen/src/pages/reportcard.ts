import { get, post, errorOf } from "../api";
import { h, num, note, clear, hint } from "../ui";
import { dollars } from "./tradelog";

export const REPORT_GRADES = ["", "A", "B", "C", "D", "F"];
export const TIME_BLOCKS: [string, string][] = [
  ["grade_premarket", "Pre-market"],
  ["grade_open", "Open"],
  ["grade_midday", "Midday"],
  ["grade_afterhours", "After hours"],
  ["grade_overnight", "Overnight"],
];

export function dayPnlWords(card: any): Node {
  const trades = Number(card?.trades ?? 0);
  if (trades <= 0 || typeof card?.pnl_usd !== "number") return num("— (0 trades)", card?.pnl_src);
  const cls = card.pnl_usd < 0 ? "bad" : "ok";
  return num(`${dollars(card.pnl_usd)} (${trades} trade${trades === 1 ? "" : "s"})`, card?.pnl_src, cls);
}

export function reportCardPanel(): HTMLElement {
  const body = h("div", {});
  const history = h("div", {});
  const msg = h("div", { "aria-live": "polite" });
  let currentDay = "";

  const load = async (wantDay?: string) => {
    const q = wantDay ? `/api/report-card?day=${encodeURIComponent(wantDay)}` : "/api/report-card";
    const r = await get(q);
    const e = errorOf(r);
    if (e) return clear(body, note(e, "bad"));
    const d = r.data ?? {};
    const c = d.card ?? {};
    currentDay = String(d.day ?? c.day ?? "");

    const dayPick = h("input", { type: "date", value: currentDay, "aria-label": "Report card day", class: "tl-in" }) as HTMLInputElement;
    dayPick.addEventListener("change", () => dayPick.value && void load(dayPick.value));

    const goal = h("input", { type: "text", value: c.process_goal ?? "", maxlength: "300", placeholder: "one process goal for today", "aria-label": "Process goal", class: "rc-goal" }) as HTMLInputElement;
    const selects: Record<string, HTMLSelectElement> = {};
    const blocks = TIME_BLOCKS.map(([key, label]) => {
      const sel = h("select", { "aria-label": `${label} grade` }, ...REPORT_GRADES.map((g) => h("option", { value: g, selected: g === (c[key] ?? "") }, g || "—"))) as HTMLSelectElement;
      selects[key] = sel;
      return h("div", { class: "f" }, h("span", { class: "k" }, label), h("span", { class: "v" }, sel));
    });
    const notes = h("textarea", { rows: "2", maxlength: "4000", placeholder: "notes", "aria-label": "Report card notes" }, c.notes ?? "") as HTMLTextAreaElement;
    const save = h("button", { type: "button", class: "mini" }, "Save report card");
    save.addEventListener("click", async () => {
      const payload: any = { day: dayPick.value || currentDay, process_goal: goal.value, notes: notes.value };
      for (const [key] of TIME_BLOCKS) payload[key] = selects[key].value;
      const a = await post("/api/report-card", payload);
      const err = errorOf(a);
      if (err) return clear(msg, note(err, "bad"));
      clear(msg, note(`Report card for ${payload.day} saved.`, "good"));
      void load(payload.day);
    });

    clear(
      body,
      h("div", { class: "row" }, h("span", { class: "dim" }, "Day"), dayPick, h("span", { class: "dim", style: "margin-left:8px" }, "Day P&L (read-only)"), dayPnlWords(c)),
      h("div", { class: "f" }, h("span", { class: "k" }, "Process goal"), h("span", { class: "v" }, goal)),
      h("div", { class: "rc-blocks" }, ...blocks),
      h("div", { class: "f" }, h("span", { class: "k" }, "Notes"), h("span", { class: "v" }, notes)),
      h("div", { class: "row" }, save),
    );

    const rows: any[] = d.rows ?? [];
    if (!rows.length) {
      clear(history);
      return;
    }
    const trs = rows.map((x) => {
      const pickBtn = h("button", { type: "button", class: "link sym", onclick: () => void load(String(x.day)) }, String(x.day));
      return h(
        "tr",
        { "data-day": String(x.day) },
        h("td", {}, pickBtn),
        h("td", {}, String(x.process_goal || "—")),
        h("td", { class: "num" }, String(x.grade_premarket || "—")),
        h("td", { class: "num" }, String(x.grade_open || "—")),
        h("td", { class: "num" }, String(x.grade_midday || "—")),
        h("td", { class: "num" }, String(x.grade_afterhours || "—")),
        h("td", { class: "num" }, String(x.grade_overnight || "—")),
        h("td", { class: "num" }, typeof x.pnl_usd === "number" ? num(dollars(x.pnl_usd), x.pnl_src, x.pnl_usd < 0 ? "bad" : "ok") : "—"),
        h("td", { class: "dim" }, String(x.notes || "")),
      );
    });
    clear(
      history,
      h(
        "div",
        { class: "scroll", style: "margin-top:8px" },
        h(
          "table",
          { class: "dense" },
          h("thead", {}, h("tr", {}, h("th", {}, "DAY"), h("th", {}, "GOAL"), h("th", { class: "num" }, "PRE"), h("th", { class: "num" }, "OPEN"), h("th", { class: "num" }, "MID"), h("th", { class: "num" }, "AH"), h("th", { class: "num" }, "OVN"), h("th", { class: "num" }, "P&L"), h("th", {}, "NOTES"))),
          h("tbody", {}, ...trs),
        ),
      ),
    );
  };

  void load();
  return h(
    "section",
    { class: "panel rc-panel" },
    h("h2", {}, "Daily report card", hint("Daily process goal, session A–F grades, notes, and read-only trade log P&L.", "the daily report card")),
    body,
    msg,
    history,
  );
}
