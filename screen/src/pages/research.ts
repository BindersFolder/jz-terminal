import { get, post, errorOf } from "../api";
import { h, num, note, clear, hint } from "../ui";

export const HOW =
  "Describe a rule for ASKJ to backtest across all checks. Nothing trades here; the real test is paper trading. Steer running bots on Strategies.";

export const STAGES = ["fits", "profitable", "enough trades", "profit factor", "neighbors", "gate test"];

const SRC_ROWS = "the rule's numbers: table research_tries, column settings";

export function pct(x: unknown, sign = true): string {
  if (typeof x !== "number" || !Number.isFinite(x)) return "—";
  const v = (x * 100).toFixed(1);
  return (sign && x > 0 ? "+" : x < 0 ? "−" : "") + v.replace("-", "") + "%";
}

function beat(b: any): string {
  return b && typeof b.beat === "number" ? `${b.beat.toLocaleString("en-US")} of ${b.of.toLocaleString("en-US")}` : "—";
}

export function chip(t: any): HTMLElement {
  const s = String(t.state ?? "");
  const words: Record<string, [string, string]> = {
    queued: ["QUEUED", "dim"],
    running: [`RUNNING${t.step ? " · " + t.step : ""}`, "c"],
    passed: ["PASSED", "g"],
    failed: [`FAILED · ${STAGES[Number(t.stage ?? 0)] ?? "?"}`, "r"],
    not_finished: ["NOT FINISHED", "r"],
    error: ["ERROR", "r"],
    done: ["DONE", "g"],
    draft: ["NOT RUN", "dim"],
  };
  const [w, c] = words[s] ?? [s.toUpperCase(), "dim"];
  return h("span", { class: `chip rs-${c}` }, w);
}

function label(t: any): string {
  if (t.family) return `${t.ticker} ${String(t.family).toLowerCase()}`;
  return String(t.words ?? "");
}

export function ruleRow(parts: any[], src: string, onSet: ((key: string, value: string) => void) | null): HTMLElement {
  return h(
    "li",
    {},
    ...parts.map((p) => {
      if (typeof p.t === "string") return p.t;
      const filled = p.from === "sleeves" || p.from === "default";
      const editable = onSet && p.key;
      const b = editable
        ? (h("button", { type: "button", class: "link rs-num", "data-key": p.key, "data-src": `${src}, ${p.key}`, title: `Change ${p.key}` }, p.shown) as HTMLButtonElement)
        : num(String(p.shown), `${src}${p.key ? `, ${p.key}` : ""}`, "rs-num");
      if (editable)
        b.addEventListener("click", () => {
          const pctKey = p.key === "stop" || p.key === "ibs_below";
          const now = p.key === "ticker" ? String(p.value) : String(pctKey ? +(p.value * 100).toFixed(4) : p.value);
          const input = h("input", { class: "rs-edit", value: now, "aria-label": p.key, inputmode: p.key === "ticker" ? "text" : "decimal", size: "6" }) as HTMLInputElement;
          const ok = h("button", { type: "button", class: "mini" }, "OK");
          const box = h("span", {}, input, ok);
          ok.addEventListener("click", () => onSet!(p.key, pctKey ? String(Number(input.value) / 100) : input.value));
          input.addEventListener("keydown", (e) => e.key === "Enter" && ok.click());
          b.replaceWith(box);
          input.focus();
        });
      return h("span", { class: filled ? "rs-filled" : "" }, b, filled ? hint(p.why ?? "", p.key) : null);
    }),
  );
}

export function historyView(t: any): HTMLElement {
  const r = t.result ?? {};
  const g = r.gate ?? {};
  const src = (path: string) => `${t.src}, column result: ${path}`;
  const w = r.windows ?? {};
  const row = (name: string, a: [string, string], b: [string, string], cls = "") =>
    h("tr", {}, h("td", { class: "dim" }, name), h("td", { class: `n ${cls}` }, num(a[0], a[1])), h("td", { class: `n ${cls}` }, num(b[0], b[1])));
  const table = (m: any, d: any, mp: string, dp: string, rn: any, rd: any, rp: string) =>
    h(
      "table",
      { class: "rs-table" },
      h("tr", {}, h("th", {}, ""), h("th", { class: "n" }, "Normal costs"), h("th", { class: "n" }, "Double costs")),
      row("Trades", [String(m?.trades ?? "—"), src(`${mp}.trades`)], [String(d?.trades ?? "—"), src(`${dp}.trades`)]),
      row("Return a year", [pct(m?.return_per_year), src(`${mp}.return_per_year`)], [pct(d?.return_per_year), src(`${dp}.return_per_year`)]),
      row("Worst drop", [pct(m?.max_drawdown === undefined ? undefined : -m.max_drawdown), src(`${mp}.max_drawdown`)], [pct(d?.max_drawdown === undefined ? undefined : -d.max_drawdown), src(`${dp}.max_drawdown`)]),
      row("Winning trades", [pct(m?.win_rate, false), src(`${mp}.win_rate`)], [pct(d?.win_rate, false), src(`${dp}.win_rate`)]),
      row("Profit factor", [m?.profit_factor == null ? "—" : Number(m.profit_factor).toFixed(2), src(`${mp}.profit_factor`)], [d?.profit_factor == null ? "—" : Number(d.profit_factor).toFixed(2), src(`${dp}.profit_factor`)]),
      row("Beat random entries", [beat(rn), src(`${rp}`)], [beat(rd), src(`${rp}_double`)]),
    );
  const stage = Number(g.stage ?? t.stage ?? 0);
  const checks = h(
    "ul",
    { class: "rs-checks" },
    ...STAGES.map((s, i) => {
      const n = i + 1;
      const state = stage >= n ? "passed" : n === stage + 1 ? "failed" : "not reached";
      return h("li", { class: state === "passed" ? "rs-g" : state === "failed" ? "rs-r" : "dim" }, state === "failed" ? `✗ ${g.stopped_at ?? t.stopped_at ?? s}` : `${state === "passed" ? "✓" : "·"} ${s}`);
    }),
  );
  const gate = g.gate ?? null;
  const verdict = r.passed
    ? "Passed all six checks. The real test is paper trading: nothing trades from this page."
    : `Failed at ${g.stopped_at ?? t.stopped_at ?? STAGES[stage] ?? "?"}`;
  return h(
    "div",
    {},
    h("p", { class: "rs-step" }, `3 · WHAT HISTORY SAYS · ${w.data_start ? w.data_start.slice(0, 4) : ""} warm-up, training ${w.training?.start ?? ""} to ${w.training?.end ?? ""}, gate test to ${w.gate_test?.end ?? ""}; the final-test window (from ${w.locked_start ?? ""}) untouched`),
    h("p", { class: "dim small" }, "Training"),
    table(g.training, g.training_double, "gate.training", "gate.training_double", r.random_training, r.random_training_double, "random_training"),
    gate
      ? h("div", {}, h("p", { class: "dim small" }, "Gate test"), table(gate.normal_costs, gate.double_costs, "gate.gate.normal_costs", "gate.gate.double_costs", r.random_gate, r.random_gate_double, "random_gate"))
      : null,
    checks,
    h("p", { class: "dim small" }, "Project funnel, beside the checks: stage ", num(String(r.funnel_stage ?? "—"), src("funnel_stage")), ` of 5 (${r.funnel_stopped_at ?? ""})`),
    h("div", { class: `rs-verdict${r.passed ? "" : " bad"}` }, verdict),
  );
}

export function tradesTable(trades: any[], src: string): HTMLElement {
  return h(
    "table",
    { class: "rs-table" },
    h("tr", {}, h("th", {}, "In"), h("th", {}, "Out"), h("th", { class: "n" }, "Days"), h("th", { class: "n" }, "Return")),
    ...trades.map((x, i) =>
      h(
        "tr",
        {},
        h("td", {}, x.entry_date ?? ""),
        h("td", {}, `${x.exit_date ?? ""}${x.stopped ? " stop" : ""}${x.window === "gate test" ? " gate" : ""}`),
        h("td", { class: "n" }, num(String(x.days ?? ""), `${src}, column trades, item ${i + 1}, days`)),
        h("td", { class: "n" }, num(pct(x.ret), `${src}, column trades, item ${i + 1}`)),
      ),
    ),
  );
}

function byHandView(v: any): HTMLElement {
  const r = v.row ?? {};
  const f = (k: string) => (r[k] === "" || r[k] === undefined ? undefined : Number(r[k]));
  const s = (k: string) => `${v.src}, column ${k}`;
  const line = (name: string, a: [string, string], b: [string, string]) =>
    h("tr", {}, h("td", { class: "dim" }, name), h("td", { class: "n" }, num(a[0], a[1])), h("td", { class: "n" }, num(b[0], b[1])));
  const stage = Number(r.stage ?? 0);
  return h(
    "div",
    {},
    h("p", { class: "rs-step" }, `3 · WHAT HISTORY SAYS · ${r.name ?? ""}, tried by hand before the desk`),
    h("p", {}, r.rules ?? ""),
    h(
      "table",
      { class: "rs-table" },
      h("tr", {}, h("th", {}, ""), h("th", { class: "n" }, "Normal costs"), h("th", { class: "n" }, "Double costs")),
      line("Trades (training)", [String(r.train_trades ?? "—"), s("train_trades")], [String(r.train_trades ?? "—"), s("train_trades")]),
      line("Return a year", [pct(f("train_return_per_year")), s("train_return_per_year")], [pct(f("train_return_per_year_double_costs")), s("train_return_per_year_double_costs")]),
      line("Worst drop", [pct(-(f("train_max_drawdown") ?? NaN)), s("train_max_drawdown")], ["—", s("train_max_drawdown")]),
      line("Winning trades", [pct(f("train_win_rate"), false), s("train_win_rate")], ["—", s("train_win_rate")]),
    ),
    h("div", { class: `rs-verdict${stage === 6 ? "" : " bad"}` }, stage === 6 ? "Passed all six checks." : `Failed at ${r.stopped_at || STAGES[stage] || "?"}`),
  );
}

export async function researchPage(root: HTMLElement) {
  let kind: "idea" | "question" = "idea";
  let current: any = null;
  let showTrades = false;
  const words = h("textarea", { class: "rs-box", rows: "3", maxlength: "2000", "aria-label": "Your idea in plain words", placeholder: "Buy XLK when it dips hard but is still in an uptrend. Sell when it bounces, or after two weeks." }) as HTMLTextAreaElement;
  const msg = h("div", { "aria-live": "polite" });
  const step2 = h("div", {});
  const step3 = h("div", {});
  const tried = h("div", {});
  const reports = h("div", {});
  const ideaBtn = h("button", { type: "button", class: "on" }, "A TRADING IDEA");
  const questionBtn = h("button", { type: "button" }, "A QUESTION");
  const go = h("button", { type: "button", class: "go" }, "Turn into a rule") as HTMLButtonElement;
  const setKind = (k: "idea" | "question") => {
    kind = k;
    ideaBtn.classList.toggle("on", k === "idea");
    questionBtn.classList.toggle("on", k === "question");
    go.textContent = k === "idea" ? "Turn into a rule" : "Ask";
    words.placeholder = k === "idea" ? "Buy XLK when it dips hard but is still in an uptrend. Sell when it bounces, or after two weeks." : "How has XLC done the week after a Fed meeting?";
  };
  ideaBtn.addEventListener("click", () => setKind("idea"));
  questionBtn.addEventListener("click", () => setKind("question"));

  const show = (t: any) => {
    current = t;
    clear(msg);
    clear(step2);
    clear(step3);
    if (!t) return;
    if (t.by_hand) return clear(step3, byHandView(t));
    if (t.kind === "question") return clear(step3, reportView(t));
    if (t.refused) {
      return clear(msg, note(t.refused, "bad"), t.families?.length ? h("ul", { class: "small" }, ...t.families.map((f: string) => h("li", {}, f))) : null);
    }
    const draft = t.state === "draft";
    const rows = (t.rows ?? []) as any[][];
    clear(
      step2,
      h("p", { class: "rs-step" }, "2 · THE RULE, AS ASKJ READ IT"),
      h("ul", { class: "rs-rule" }, ...rows.map((r) => ruleRow(r, `${t.src}; ${SRC_ROWS}`, draft ? (k, v) => setNumber(t.id, k, v) : null))),
      draft
        ? h(
            "div",
            { class: "actions" },
            h("button", { type: "button", onclick: () => (words.value = t.words ?? "", show(null), words.focus()) }, "Change the words"),
            h("span", { class: "spacer" }),
            h("button", { type: "button", class: "go", onclick: () => act(`/api/research/${t.id}/run`) }, "Run the test"),
          )
        : null,
    );
    if (t.state === "queued" || t.state === "running") return clear(step3, chip(t));
    if (t.state === "not_finished" || t.state === "error")
      return clear(step3, note(t.stopped_at ?? "", "bad"), h("div", { class: "actions" }, h("button", { type: "button", class: "go", onclick: () => runAgain(t.id) }, "Run again")));
    if (t.state !== "passed" && t.state !== "failed") return;
    const sent = t.idea_id != null;
    clear(
      step3,
      historyView(t),
      h(
        "div",
        { class: "actions" },
        h("button", { type: "button", class: "go", disabled: sent, onclick: () => act(`/api/research/${t.id}/send`, true) }, sent ? "In Ideas" : "Send to Ideas"),
        h("button", { type: "button", onclick: () => ((showTrades = !showTrades), show(current)) }, showTrades ? "Hide the trades" : `See the ${(t.trades ?? []).length} trades`),
        h("button", { type: "button", onclick: () => act(`/api/research/${t.id}/change`) }, "Try a change"),
        h("span", { class: "spacer" }),
        h("button", { type: "button", onclick: () => show(null) }, "Drop"),
      ),
      showTrades ? tradesTable(t.trades ?? [], t.src) : null,
    );
  };

  const reportView = (t: any) =>
    h(
      "div",
      {},
      h("p", { class: "rs-step" }, `REPORT · ${t.words ?? ""}`),
      t.state === "done"
        ? h(
            "div",
            {},
            h("div", { class: "rs-report" }, t.report ?? ""),
            t.idea_id == null
              ? h(
                  "div",
                  {},
                  t.stopped_at ? note(t.stopped_at, "bad") : null,
                  h("div", { class: "actions" }, h("button", { type: "button", class: "go", onclick: () => act(`/api/research/${t.id}/send`, true) }, "Send to Ideas")),
                )
              : null,
          )
        : t.state === "queued" || t.state === "running"
          ? chip(t)
          : h("div", {}, note(t.stopped_at ?? "", "bad"), h("div", { class: "actions" }, h("button", { type: "button", class: "go", onclick: () => askAgain(t.words ?? "") }, "Ask again"))),
      h(
        "p",
        { class: "dim small" },
        "Cost ",
        num(`$${Number(t.cost_usd ?? 0).toFixed(2)}`, `${t.src}, column cost_usd (also in claude_usage, purpose research)`),
        " · ",
        num(String((t.sources ?? []).length), `${t.src}, column sources`),
        " sources",
        t.idea_id != null ? " · in Ideas" : "",
      ),
    );

  const runAgain = async (id: number) => {
    const c = await post(`/api/research/${id}/change`, {});
    const err = errorOf(c);
    if (err) return clear(msg, note(err, "bad"));
    act(`/api/research/${c.data.id}/run`);
  };
  const askAgain = async (text: string) => {
    const r = await post("/api/research/question", { words: text });
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    show(r.data);
    load();
  };

  const act = async (path: string, stay = false) => {
    const r = await post(path, {});
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    if (!stay && r.data?.id) show(r.data);
    else if (current?.id) open(current.id);
    load();
  };
  const setNumber = async (id: number, key: string, value: string) => {
    const body = key === "ticker" ? { ticker: value } : { key, value: Number(value) };
    const r = await post(`/api/research/${id}/set`, body);
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    show(r.data);
  };
  const open = async (id: number) => {
    const r = await get(`/api/research/${id}`);
    if (!errorOf(r)) show(r.data);
  };
  const openHand = async (n: number) => {
    const r = await get(`/api/research/byhand/${n}`);
    if (!errorOf(r)) show(r.data);
  };

  go.addEventListener("click", async () => {
    const text = words.value.trim();
    if (!text) return words.focus();
    go.disabled = true;
    clear(msg, h("span", { class: "dim" }, kind === "idea" ? "ASKJ is reading the words…" : "Queuing…"));
    const r = await post(kind === "idea" ? "/api/research/rule" : "/api/research/question", { words: text });
    go.disabled = false;
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    show(r.data);
    load();
  });

  let timer: number | undefined;
  const load = async () => {
    const r = await get("/api/research");
    const err = errorOf(r);
    if (err) return clear(tried, note(err, "bad"));
    const d = r.data;
    const list = [
      ...(d.ideas ?? []).map((t: any) => h("div", {}, h("button", { type: "button", class: "link", onclick: () => open(t.id) }, label(t)), chip(t))),
      ...(d.by_hand ?? []).map((b: any) =>
        h("div", {}, h("button", { type: "button", class: "link", onclick: () => openHand(b.n) }, b.name ?? ""), h("span", { class: `chip ${b.passed ? "rs-g" : "rs-r"}` }, b.passed ? "PASSED" : `FAILED · ${STAGES[Number(b.stage ?? 0)] ?? "?"}`), h("span", { class: "chip dim" }, "BY HAND")),
      ),
    ];
    clear(
      tried,
      h(
        "div",
        { class: "rs-count" },
        h("div", {}, num(String(d.tried), d.tried_src, "big"), h("span", {}, "ideas tried")),
        h("div", {}, num(String(d.passed), d.passed_src, "big rs-g"), h("span", {}, "passed")),
        h("div", {}, num(String(d.on_paper), d.on_paper_src, "big"), h("span", {}, "on paper")),
      ),
      h("div", { class: "rs-tried" }, ...list),
    );
    clear(
      reports,
      (d.questions ?? []).length
        ? h("div", { class: "rs-tried" }, ...(d.questions ?? []).map((q: any) => h("div", {}, h("button", { type: "button", class: "link", onclick: () => open(q.id) }, q.words ?? ""), chip(q))))
        : h("p", { class: "dim" }, "No questions yet."),
    );
    const busy = [...(d.ideas ?? []), ...(d.questions ?? [])].some((t: any) => t.state === "queued" || t.state === "running");
    window.clearTimeout(timer);
    if (busy && root.isConnected)
      timer = window.setTimeout(() => {
        load();
        if (current?.id && (current.state === "queued" || current.state === "running")) open(current.id);
      }, 2000);
  };

  clear(
    root,
    h(
      "div",
      { class: "rs-grid" },
      h(
        "section",
        { class: "panel" },
        h("h2", {}, "Research · new idea", hint(HOW, "how to program a bot")),
        h("p", { class: "rs-step" }, "1 · SAY IT IN PLAIN WORDS"),
        words,
        h("div", { class: "actions" }, ideaBtn, questionBtn, h("span", { class: "spacer" }), go),
        msg,
        step2,
        step3,
      ),
      h(
        "div",
        { class: "rs-side" },
        h("section", { class: "panel" }, h("h2", {}, "Tried so far", hint("All backtest runs, including failures.", "tried so far")), tried),
        h("section", { class: "panel" }, h("h2", {}, "Questions · reports", hint("DEEP research reports with sources and cost. Never acts automatically.", "questions")), reports),
      ),
    ),
  );
  load();
}
