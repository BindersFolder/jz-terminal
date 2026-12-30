import { get, post, errorOf } from "../api";
import { h, num, note, clear, hint } from "../ui";
import { nyTime } from "../fmt";

export const TIME_FRAMES = ["", "10 sec", "1 min", "5 min"];
export const GRADES = ["", "A", "B", "C", "D"];
export const LETTER_GRADES = ["A", "B", "C", "D"];
export const NO_SCAN = "no scan at entry";

export const dollars = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `${x < 0 ? "-" : "+"}$${Math.abs(x).toFixed(2)}` : "—");
export const centsWords = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `${x < 0 ? "-" : "+"}${Math.abs(x).toFixed(0)}¢` : "—");
export const plain = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `$${Math.abs(x).toFixed(2)}` : "—");
export const plainCents = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `${Math.abs(x).toFixed(0)}¢` : "—");
export const rWords = (x: unknown): string => (typeof x === "number" && Number.isFinite(x) ? `${x < 0 ? "-" : "+"}${Math.abs(x).toFixed(2)}R` : "—");
export const holdWords = (s: unknown): string => {
  if (typeof s !== "number" || !Number.isFinite(s) || s < 0) return "—";
  const m = Math.floor(s / 60);
  return m ? `${m} min ${s % 60} sec` : `${s} sec`;
};

function f(k: string, v: Node | string, cls = ""): HTMLElement {
  return h("div", { class: "f" }, h("span", { class: "k" }, k), h("span", { class: `v ${cls}` }, v));
}

export function scanFacts(scan: unknown): HTMLElement[] {
  if (!scan || typeof scan === "string") return [f("Meets 5 pillars", NO_SCAN, "dim"), f("Gain on the day", "—"), f("Relative volume", "—"), f("Float", "—"), f("News", "—")];
  const s = scan as any;
  const fl = s.float ?? {};
  const news = s.news?.state;
  return [
    f("Meets 5 pillars", `${s.meets_all ? "YES" : "NO"} · ${s.shown ?? ""}`, s.meets_all ? "ok" : "bad"),
    f("Gain on the day", typeof s.change_pct === "number" ? `${s.change_pct >= 0 ? "+" : ""}${s.change_pct.toFixed(1)}%` : "—"),
    f("Relative volume", typeof s.relvol === "number" ? `${s.relvol.toFixed(1)}x` : "—"),
    f("Float", typeof fl.shares === "number" ? `${(fl.shares / 1e6).toFixed(1)}M${fl.state === "ceiling" ? " (at most)" : ""}` : "unknown"),
    f("News", news === "found" ? "YES" : news === "none_found" ? "NONE" : "NOT CHECKED"),
  ];
}

export function weekStrip(w: any): HTMLElement {
  const stat = (k: string, v: string, cls = "") => h("div", { class: "stat" }, h("div", { class: "k" }, k), h("div", { class: `v ${cls}` }, v));
  return h(
    "div",
    { class: "week" },
    stat("Avg winner", plain(w?.avg_winner_usd), "ok"),
    stat("Avg winner ¢", plainCents(w?.avg_winner_cents), "ok"),
    stat("Avg loser", plain(w?.avg_loser_usd), "bad"),
    stat("Avg loser ¢", plainCents(w?.avg_loser_cents), "bad"),
    stat("P/L ratio", typeof w?.pl_ratio === "number" ? w.pl_ratio.toFixed(2) : "—"),
    stat("W / L", String(w?.win_loss ?? "—")),
    stat("Accuracy", typeof w?.accuracy_pct === "number" ? `${w.accuracy_pct.toFixed(0)}%` : "—"),
    stat("Total profit", dollars(w?.total_usd ?? 0), (w?.total_usd ?? 0) < 0 ? "bad" : "ok"),
  );
}

export function gradeMonthView(month: string, rows: any[], src: string | undefined, onMonth: (m: string) => void): HTMLElement {
  const pick = h("input", { type: "month", value: month, "aria-label": "Grade month", class: "tl-in" }) as HTMLInputElement;
  pick.addEventListener("change", () => pick.value && onMonth(pick.value));
  const body = (rows ?? []).map((b) => {
    const rCls = typeof b.avg_r === "number" ? (b.avg_r >= 0 ? "ok" : "bad") : "dim";
    const pCls = (b.total_usd ?? 0) < 0 ? "bad" : b.count > 0 ? "ok" : "dim";
    return h(
      "tr",
      { "data-grade": String(b.grade) },
      h("td", { class: "sym" }, String(b.grade)),
      h("td", { class: "num" }, num(String(b.count ?? 0), src)),
      h("td", { class: "num" }, typeof b.win_rate_pct === "number" ? num(`${b.win_rate_pct.toFixed(0)}%`, src) : "—"),
      h("td", { class: `num ${rCls}` }, typeof b.avg_r === "number" ? num(rWords(b.avg_r), src) : "—"),
      h("td", { class: `num ${pCls}` }, b.count > 0 ? num(dollars(b.total_usd), src) : "—"),
    );
  });
  return h(
    "div",
    { class: "tl-grades" },
    h(
      "div",
      { class: "row" },
      h("strong", {}, "Results by grade"),
      pick,
      hint("Monthly trades grouped by grade. Avg R uses trades with a stop price.", "results by grade"),
    ),
    h(
      "table",
      { class: "dense" },
      h("thead", {}, h("tr", {}, h("th", {}, "GRADE"), h("th", { class: "num" }, "TRADES"), h("th", { class: "num" }, "WIN RATE"), h("th", { class: "num" }, "AVG R"), h("th", { class: "num" }, "P/L"))),
      h("tbody", {}, ...body),
    ),
  );
}

function beforeEntryBox(recent: any[], onSaved: () => void, msg: HTMLElement): HTMLElement {
  const sym = h("input", { type: "text", maxlength: "12", placeholder: "SYMBOL", "aria-label": "Symbol to grade before entry", class: "tl-in" }) as HTMLInputElement;
  const grade = h("select", { "aria-label": "Grade before entry" }, ...LETTER_GRADES.map((g) => h("option", { value: g }, g))) as HTMLSelectElement;
  const stop = h("input", { type: "number", step: "any", min: "0", placeholder: "stop $", "aria-label": "Planned stop price", class: "tl-in" }) as HTMLInputElement;
  const btn = h("button", { type: "button", class: "mini" }, "Save grade");
  btn.addEventListener("click", async () => {
    const s = sym.value.trim().toUpperCase();
    const sp = stop.value.trim() ? Number(stop.value) : undefined;
    const body: any = { symbol: s, grade: grade.value };
    if (sp !== undefined) body.stop_price = sp;
    const a = await post("/api/tradelog/grade", body);
    const e = errorOf(a);
    if (e) return clear(msg, note(e, "bad"));
    clear(msg, note(`${s}: grade ${grade.value} saved before entry.`, "good"));
    sym.value = "";
    stop.value = "";
    onSaved();
  });
  const tags = (recent ?? []).slice(0, 6).map((x) => h("span", { class: "badge", title: nyTime(x.created_at) }, `${x.symbol} ${x.grade}${typeof x.stop_price === "number" ? ` · stop $${x.stop_price.toFixed(2)}` : ""}`));
  return h(
    "div",
    { class: "grade-bar" },
    h("div", { class: "row" }, h("span", { class: "dim" }, "Grade before entry"), sym, grade, stop, btn, hint("Optional pre-entry grade and stop; carried onto the trade log row. Never blocks orders.", "grade before entry")),
    tags.length ? h("div", { class: "row dim small" }, "Saved: ", ...tags) : null,
  );
}

function tradeCard(r: any, msg: HTMLElement, onSaved: () => void): HTMLElement {
  const initGrade = String(r.grade ?? "");
  const initStop = typeof r.stop_price === "number" ? String(r.stop_price) : "";
  const grade = h("select", { "aria-label": "Grade" }, ...GRADES.map((g) => h("option", { value: g, selected: g === initGrade }, g || "—"))) as HTMLSelectElement;
  const stop = h("input", { type: "number", step: "any", min: "0", value: initStop, placeholder: "stop $", "aria-label": "Stop price", class: "tl-in" }) as HTMLInputElement;
  const frame = h("select", { "aria-label": "Time frame of the trade" }, ...TIME_FRAMES.map((t) => h("option", { value: t, selected: t === r.time_frame }, t || "—"))) as HTMLSelectElement;
  const pattern = h("input", { value: r.candle_pattern ?? "", maxlength: "80", placeholder: "candle pattern", "aria-label": "Candle pattern" }) as HTMLInputElement;
  const notes = h("textarea", { rows: "2", maxlength: "4000", placeholder: "notes", "aria-label": "Notes" }, r.notes ?? "") as HTMLTextAreaElement;
  const save = h("button", { type: "button", class: "mini" }, "Save");
  save.addEventListener("click", async () => {
    const body: any = { id: r.id, time_frame: frame.value, candle_pattern: pattern.value, notes: notes.value };
    if (grade.value !== initGrade) body.grade = grade.value;
    const rawStop = stop.value.trim();
    if (rawStop !== initStop) {
      if (!rawStop) body.clear_stop = true;
      else body.stop_price = Number(rawStop);
    }
    const a = await post("/api/tradelog/edit", body);
    const e = errorOf(a);
    if (e) return clear(msg, note(e, "bad"));
    clear(msg, note(`Row ${r.id} saved.`, "good"));
    onSaved();
  });
  const win = r.pnl_usd >= 0 ? "ok" : "bad";
  const rCls = typeof r.r_multiple === "number" ? (r.r_multiple >= 0 ? "ok" : "bad") : "dim";
  return h(
    "div",
    { class: "tl-card", "data-id": String(r.id) },
    h(
      "div",
      { class: "grid" },
      h(
        "div",
        {},
        f("Date & time", num(nyTime(r.entry_at), r.src)),
        f("Stock · entry price", h("span", {}, h("span", { class: "sym" }, r.symbol), ` · $${Number(r.entry_price).toFixed(2)}`)),
        f("Profit / loss $", num(dollars(r.pnl_usd), r.src), win),
        f("Profit / loss per share", num(centsWords(r.cents_per_share), r.src), win),
        f("Result in R", typeof r.r_multiple === "number" ? num(rWords(r.r_multiple), r.src) : "—", rCls),
        f("Hold time", holdWords(r.hold_secs)),
        f("Time frame of trade", frame),
        f("Book", `${r.strategy} · ${String(r.mode).toUpperCase()}`),
      ),
      h(
        "div",
        {},
        ...scanFacts(r.scan_at_entry),
        f("Grade", grade),
        f("Stop price", stop),
        f("Candle pattern", pattern),
      ),
    ),
    h("div", { class: "f" }, h("span", { class: "k" }, "Notes"), h("span", { class: "v" }, notes)),
    h(
      "div",
      { class: "row" },
      save,
      h(
        "a",
        {
          class: "button mini",
          "data-nav": "1",
          href:
            "/replay?" +
            new URLSearchParams(
              typeof r.replay_from === "string" && typeof r.replay_to === "string"
                ? { symbol: r.symbol, from: r.replay_from, to: r.replay_to, trade_id: String(r.id) }
                : { symbol: r.symbol, trade_id: String(r.id), bounds_error: "1" },
            ),
        },
        "Replay",
      ),
    ),
  );
}

function fillsForm(onDone: () => void, msg: HTMLElement): HTMLElement {
  const host = h("div", {});
  const box = h("details", { class: "tl-add" }, h("summary", {}, "Add from fills"), host);
  let loaded = false;
  box.addEventListener("toggle", async () => {
    if (!(box as HTMLDetailsElement).open || loaded) return;
    loaded = true;
    const r = await get("/api/tradelog/fills");
    const e = errorOf(r);
    if (e) return clear(host, note(e, "bad"));
    const fills: any[] = r.data.fills ?? [];
    if (!fills.length) return clear(host, h("p", { class: "dim" }, "No fills."));
    const picks = new Map<number, HTMLSelectElement>();
    const rows = fills.map((x) => {
      const sel = h("select", { "aria-label": `Fill ${x.id}`, disabled: x.in_log }, h("option", { value: "" }, x.in_log ? "in the log" : "—"), ...(x.in_log ? [] : [h("option", { value: "entry" }, "entry"), h("option", { value: "exit" }, "exit")])) as HTMLSelectElement;
      picks.set(x.id, sel);
      const quick = h("select", { "aria-label": `Grade fill ${x.id}`, disabled: x.in_log }, ...GRADES.map((g) => h("option", { value: g, selected: g === (x.grade ?? "") }, g ? `Grade ${g}` : "grade —"))) as HTMLSelectElement;
      quick.addEventListener("change", async () => {
        const a = await post("/api/tradelog/grade", { fill_id: x.id, grade: quick.value });
        const err = errorOf(a);
        clear(msg, err ? note(err, "bad") : note(quick.value ? `Fill ${x.id}: grade ${quick.value} saved.` : `Fill ${x.id}: grade cleared.`, "good"));
      });
      return h("tr", {}, h("td", {}, sel), h("td", {}, quick), h("td", { class: "dim" }, nyTime(x.filled_at)), h("td", { class: "sym" }, x.symbol), h("td", {}, `${x.side} ${x.shares} @ $${Number(x.price).toFixed(2)}`), h("td", { class: "dim" }, `${x.strategy} ${String(x.mode).toUpperCase()}`));
    });
    const newGrade = h("select", { "aria-label": "Grade for new trade" }, ...GRADES.map((g) => h("option", { value: g }, g ? `Grade ${g}` : "Grade —"))) as HTMLSelectElement;
    const newStop = h("input", { type: "number", step: "any", min: "0", placeholder: "stop $", "aria-label": "Stop price for new trade", class: "tl-in" }) as HTMLInputElement;
    const add = h("button", { type: "button", class: "mini" }, "Add trade");
    add.addEventListener("click", async () => {
      const ids = (w: string) => [...picks].filter(([, s]) => s.value === w).map(([id]) => id);
      const body: any = { entry_fill_ids: ids("entry"), exit_fill_ids: ids("exit") };
      if (newGrade.value) body.grade = newGrade.value;
      if (newStop.value.trim()) body.stop_price = Number(newStop.value);
      const a = await post("/api/tradelog/add", body);
      const e2 = errorOf(a);
      if (e2) return clear(msg, note(e2, "bad"));
      clear(msg, note(`Row ${a.data.row.id} added.`, "good"));
      loaded = false;
      onDone();
    });
    clear(host, h("div", { class: "scroll" }, h("table", { class: "dense" }, h("tbody", {}, ...rows))), h("div", { class: "row" }, newGrade, newStop, add));
  });
  return box;
}

export function tradeLogPanel(): HTMLElement {
  const beforeHost = h("div", {});
  const list = h("div", {});
  const msg = h("div", { "aria-live": "polite" });
  const strip = h("div", {});
  const gradesHost = h("div", {});
  let chosenMonth = "";
  const load = async () => {
    const q = chosenMonth ? `/api/tradelog?days=7&grade_month=${encodeURIComponent(chosenMonth)}` : "/api/tradelog?days=7";
    const r = await get(q);
    const e = errorOf(r);
    if (e) return clear(list, note(e, "bad"));
    const rows: any[] = r.data.rows ?? [];
    clear(beforeHost, beforeEntryBox(r.data.entry_grades ?? [], () => void load(), msg));
    clear(list, ...(rows.length ? rows.map((x) => tradeCard(x, msg, () => void load())) : [h("p", { class: "dim" }, "No trades in the log this week.")]));
    clear(strip, weekStrip(r.data.week));
    if (Array.isArray(r.data.by_grade)) {
      const m = String(r.data.grade_month ?? chosenMonth);
      clear(gradesHost, gradeMonthView(m, r.data.by_grade, r.data.by_grade_src, (next) => {
        chosenMonth = next;
        void load();
      }));
    } else clear(gradesHost);
  };
  void load();
  return h(
    "section",
    { class: "panel" },
    h("h2", {}, "Trade log", hint("Round-trip trades from fills with optional A–D grades and entry scan snapshot. Never blocks orders.", "the trade log")),
    beforeHost,
    list,
    fillsForm(() => void load(), msg),
    msg,
    strip,
    gradesHost,
  );
}
