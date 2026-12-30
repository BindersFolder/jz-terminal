import { get, post, errorOf } from "../api";
import { modeSwitch } from "../live";
import { instructionPanel } from "../pages/strategies";
import { chip, pct, ruleRow } from "../pages/research";
import { h, clear, note, num } from "../ui";

export type BotCmdMode = "live" | "research";

export function botCmdPanel(
  root: HTMLElement,
  opts: { initialMode?: BotCmdMode; onMode?: (m: BotCmdMode) => void } = {},
) {
  let mode: BotCmdMode = opts.initialMode === "research" ? "research" : "live";
  let stopped = false;
  let pollTimer: number | undefined;
  let researchKind: "idea" | "question" = "idea";
  let currentItem: any = null;
  const openInstr = new Set<string>();

  const liveBtn = h(
    "button",
    {
      type: "button",
      class: `mini${mode === "live" ? " on" : ""}`,
      onclick: () => setMode("live"),
    },
    "Live Bots",
  ) as HTMLButtonElement;
  const resBtn = h(
    "button",
    {
      type: "button",
      class: `mini${mode === "research" ? " on" : ""}`,
      onclick: () => setMode("research"),
    },
    "Research",
  ) as HTMLButtonElement;
  const refreshBtn = h(
    "button",
    {
      type: "button",
      class: "mini",
      title: "Refresh",
      onclick: () => void reload(),
    },
    "↻",
  ) as HTMLButtonElement;

  const bodyEl = h("div", { class: "botcmd-body" });
  clear(
    root,
    h(
      "div",
      { class: "botcmd-wrap" },
      h(
        "div",
        { class: "botcmd-bar" },
        h("span", { class: "seg" }, liveBtn, resBtn),
        h("span", { class: "spacer" }),
        refreshBtn,
        h("a", { class: "mini", href: "/strategies", "data-nav": "1" }, "Full Strategies ↗"),
      ),
      bodyEl,
    ),
  );

  function setMode(m: BotCmdMode) {
    mode = m;
    liveBtn.classList.toggle("on", m === "live");
    resBtn.classList.toggle("on", m === "research");
    window.clearTimeout(pollTimer);
    opts.onMode?.(m);
    void reload();
  }

  async function reload() {
    if (stopped) return;
    if (mode === "live") await renderLive();
    else await renderResearch();
  }

  async function renderLive() {
    clear(bodyEl, note("Reading bots…"));
    const [r, d, lv] = await Promise.all([get("/api/strategies"), get("/api/desk"), get("/api/live")]);
    if (stopped || mode !== "live") return;
    const err = errorOf(r);
    if (err) return clear(bodyEl, note(err, "bad"));
    const plans: any[] = d.data?.plans ?? [];
    const modes = lv.data?.modes ?? {};
    const loginSet = !!lv.data?.login_set;
    const strategies: any[] = r.data?.strategies ?? [];

    const cards = strategies.map((s) => {
      const m = modes[s.name];
      const sw = m
        ? modeSwitch(s.name, m.mode, m.src, loginSet, m.switching ?? undefined, !!m.not_taken, {
            who: s.name,
            done: () => void reload(),
          })
        : h("span", { class: "chip" }, "PAPER");
      const plan = plans.find((p) => p.strategy === s.name);
      const instrCount = (plan?.instructions ?? []).length;
      const canSteer = s.name === "bot1" || s.name === "bot1_ai";
      const instrHost = h("div", { class: "botcmd-instr", hidden: !openInstr.has(s.name) });
      if (canSteer && openInstr.has(s.name)) {
        clear(
          instrHost,
          instructionPanel(s.name, (plan?.instructions ?? []) as any[], (s.sleeves_held ?? []) as string[]),
        );
      }
      const steerBtn = canSteer
        ? (h(
            "button",
            {
              type: "button",
              class: `mini${openInstr.has(s.name) ? " on" : ""}`,
              onclick: () => {
                if (openInstr.has(s.name)) {
                  openInstr.delete(s.name);
                  instrHost.hidden = true;
                } else {
                  openInstr.add(s.name);
                  instrHost.hidden = false;
                  if (!instrHost.firstChild) {
                    clear(
                      instrHost,
                      instructionPanel(s.name, (plan?.instructions ?? []) as any[], (s.sleeves_held ?? []) as string[]),
                    );
                  }
                }
                steerBtn?.classList.toggle("on", openInstr.has(s.name));
              },
            },
            instrCount ? `Steer (${instrCount})` : "Steer",
          ) as HTMLButtonElement)
        : null;

      const intentCount = (plan?.intents ?? []).length;
      const statusText =
        s.tested_version !== undefined
          ? s.running_version === s.tested_version && s.config_version === s.tested_version && s.trading
            ? "Trading tested"
            : s.refused ?? "Paused"
          : s.trading
            ? "Active"
            : "Standby";
      const liveAuto = s.autonomy?.live ?? "alerts";
      const paperAuto = s.autonomy?.paper ?? "alerts";
      const tickers = (s.tickers ?? []).slice(0, 8).join(" ");

      return h(
        "div",
        { class: "botcmd-card" },
        h(
          "div",
          { class: "botcmd-row" },
          h("strong", { class: "botcmd-name" }, s.name),
          h("span", { class: "dim small" }, `${statusText} · P:${paperAuto} / L:${liveAuto}`),
          intentCount ? h("span", { class: "chip" }, `${intentCount} intents`) : null,
          h("span", { class: "spacer" }),
          steerBtn,
          sw,
        ),
        tickers ? h("div", { class: "dim small botcmd-tickers" }, `Reads: ${tickers}`) : null,
        instrHost,
      );
    });

    const summary = h(
      "div",
      { class: "botcmd-summary" },
      h("span", { class: "dim small" }, `${strategies.length} bots · Live login ${loginSet ? "ready" : "off"}`),
      h("a", { class: "mini", href: "/limits", "data-nav": "1" }, "Limits & Caps ↗"),
    );
    clear(bodyEl, summary, ...(cards.length ? cards : [note("No bots configured.", "info")]));
  }

  async function renderResearch() {
    clear(bodyEl, note("Reading research…"));
    const words = h("textarea", {
      rows: "2",
      class: "botcmd-input",
      placeholder:
        researchKind === "idea"
          ? "Rule idea: e.g. Buy QQQ on dip below 2-day RSI 15…"
          : "Research question: e.g. How did SPY behave after Fed pauses?",
    }) as HTMLTextAreaElement;
    const msg = h("div", {});
    const detail = h("div", { class: "botcmd-detail" });
    const listBox = h("div", { class: "botcmd-list" });
    const go = h("button", { type: "button", class: "primary mini" }, researchKind === "idea" ? "Draft Rule" : "Ask") as HTMLButtonElement;
    const kIdea = h("button", { type: "button", class: `mini${researchKind === "idea" ? " on" : ""}` }, "Rule / Backtest") as HTMLButtonElement;
    const kQ = h("button", { type: "button", class: `mini${researchKind === "question" ? " on" : ""}` }, "Question") as HTMLButtonElement;

    const setKind = (k: "idea" | "question") => {
      researchKind = k;
      kIdea.classList.toggle("on", k === "idea");
      kQ.classList.toggle("on", k === "question");
      go.textContent = k === "idea" ? "Draft Rule" : "Ask";
      words.placeholder =
        k === "idea"
          ? "Rule idea: e.g. Buy QQQ on dip below 2-day RSI 15…"
          : "Research question: e.g. How did SPY behave after Fed pauses?";
    };
    kIdea.addEventListener("click", () => setKind("idea"));
    kQ.addEventListener("click", () => setKind("question"));

    const showItem = (t: any) => {
      currentItem = t;
      clear(msg);
      if (!t) return clear(detail);
      if (t.refused) return clear(msg, note(t.refused, "bad"));
      if (t.kind === "question") {
        return clear(
          detail,
          h("div", { class: "botcmd-card" }, h("div", { class: "botcmd-row" }, h("strong", {}, t.words ?? "Report"), chip(t)), t.report ? h("div", { class: "rs-report small" }, t.report) : null),
        );
      }
      const rows = (t.rows ?? []) as any[][];
      const draft = t.state === "draft";
      const ret = t.result?.windows?.in_sample?.return_per_year ?? t.result?.return_per_year;
      const sent = t.idea_id != null;
      const act = async (path: string) => {
        const r = await post(path, {});
        const e = errorOf(r);
        if (e) return clear(msg, note(e, "bad"));
        if (r.data?.id) showItem(r.data);
        await loadList();
      };
      clear(
        detail,
        h(
          "div",
          { class: "botcmd-card" },
          h("div", { class: "botcmd-row" }, h("strong", {}, t.words ?? t.ticker ?? "Rule"), chip(t)),
          rows.length
            ? h("ul", { class: "rs-rule small" }, ...rows.slice(0, 6).map((r) => ruleRow(r, t.src ?? "research_tries", null)))
            : null,
          typeof ret === "number" ? h("div", { class: "dim small" }, "Annualized: ", num(pct(ret), "in-sample")) : null,
          h(
            "div",
            { class: "actions" },
            draft ? h("button", { type: "button", class: "go mini", onclick: () => void act(`/api/research/${t.id}/run`) }, "Run Backtest") : null,
            t.state === "passed" || t.state === "failed"
              ? h("button", { type: "button", class: "go mini", disabled: sent, onclick: () => void act(`/api/research/${t.id}/send`) }, sent ? "In Ideas" : "Send to Ideas")
              : null,
            h("button", { type: "button", class: "mini", onclick: () => showItem(null) }, "Close"),
          ),
        ),
      );
    };

    go.addEventListener("click", async () => {
      const text = words.value.trim();
      if (!text) return words.focus();
      go.disabled = true;
      clear(msg, note(researchKind === "idea" ? "Parsing rule…" : "Queuing question…", "info"));
      const r = await post(researchKind === "idea" ? "/api/research/rule" : "/api/research/question", { words: text });
      go.disabled = false;
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      showItem(r.data);
      await loadList();
    });

    const loadList = async () => {
      if (stopped || mode !== "research") return;
      const r = await get("/api/research");
      if (stopped || mode !== "research") return;
      const err = errorOf(r);
      if (err) return clear(listBox, note(err, "bad"));
      const d = r.data ?? {};
      const items = [...(d.ideas ?? []), ...(d.questions ?? [])].slice(0, 14);
      clear(
        listBox,
        h(
          "div",
          { class: "dim small botcmd-summary" },
          h("span", {}, `${d.tried ?? 0} tried · ${d.passed ?? 0} passed`),
          h("a", { class: "mini", href: "/research", "data-nav": "1" }, "Full Lab ↗"),
        ),
        ...items.map((t: any) =>
          h(
            "div",
            { class: "botcmd-try" },
            h(
              "button",
              {
                type: "button",
                class: "link small",
                onclick: async () => {
                  const res = await get(`/api/research/${t.id}`);
                  if (!errorOf(res)) showItem(res.data);
                },
              },
              t.family ? `${t.ticker} ${String(t.family).toLowerCase()}` : String(t.words ?? `#${t.id}`).slice(0, 56),
            ),
            chip(t),
          ),
        ),
      );
      const busy = items.some((t: any) => t.state === "queued" || t.state === "running");
      window.clearTimeout(pollTimer);
      if (busy && !stopped && root.isConnected) {
        pollTimer = window.setTimeout(() => {
          void loadList();
          if (currentItem?.id && (currentItem.state === "queued" || currentItem.state === "running")) {
            void get(`/api/research/${currentItem.id}`).then((x) => {
              if (!errorOf(x)) showItem(x.data);
            });
          }
        }, 2000);
      }
    };

    clear(
      bodyEl,
      h(
        "div",
        { class: "botcmd-form" },
        h("div", { class: "botcmd-row" }, h("span", { class: "seg" }, kIdea, kQ), h("span", { class: "spacer" }), go),
        words,
        msg,
      ),
      detail,
      listBox,
    );
    await loadList();
  }

  void reload();

  return {
    show(_sym: string) {
      // Bot Command operates across strategy sleeves / research ideas; keep symbol link no-op cleanly.
    },
    setMode,
    stop() {
      stopped = true;
      window.clearTimeout(pollTimer);
    },
  };
}
