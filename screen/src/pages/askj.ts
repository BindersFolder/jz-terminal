import { askText } from "../asknow";
import { get, post, errorOf } from "../api";
import { money } from "../fmt";
import { h, clear, note, hint } from "../ui";
import { claudeView, modelName } from "../claude";
import { STUDIO_TAB } from "../nav";
import { LEAVE } from "../orderreq";
import { historyView, ruleRow, chip as rsChip } from "./research";

export type StudioTab = "chat" | "lab" | "bots" | "training" | "providers";

const TABS: [StudioTab, string][] = [
  ["chat", "Copilot Chat"],
  ["lab", "Model Lab"],
  ["bots", "Test an idea"],
  ["training", "Playbook & Training"],
  ["providers", "Providers & Models"],
];

const BOT_TEMPLATES: { family: string; title: string; starter: string }[] = [
  { family: "DIP-BUY", title: "DIP-BUY", starter: "Buy {SYM} when 2-day RSI drops below 10 while above its 200-day average; sell above its 5-day average or after 10 days, 5% stop." },
  { family: "BREAKOUT", title: "BREAKOUT", starter: "Buy {SYM} on a 20-day highest close while above its 200-day average; exit on a 10-day lowest close or below its 200-day average, 6% stop." },
  { family: "THREE-DOWN", title: "THREE-DOWN", starter: "Buy {SYM} after 3 lower closes in a row above its 200-day average; sell on the first up close or after 5 days, 5% stop." },
  { family: "IBS", title: "IBS", starter: "Buy {SYM} when it closes in the bottom 20% of the day's range above its 200-day average; exit above yesterday's high or after 5 days, 5% stop." },
  { family: "BAND-DIP", title: "BAND-DIP", starter: "Buy {SYM} when it closes 2 standard deviations below its 20-day average while above its 200-day average; exit above its 20-day average, 6% stop." },
  { family: "MOMENTUM", title: "MOMENTUM", starter: "Buy {SYM} when above its 50-day average and 50-day is above 200-day with positive 60-day momentum; sell below 50-day average, 8% stop." },
  { family: "CALM-BREAKOUT", title: "CALM-BREAKOUT", starter: "Buy {SYM} on a 20-day breakout above its 200-day average on a calm volatility day; exit on a 10-day low close, 6% stop." },
];

function initialTab(): StudioTab {
  const q = new URLSearchParams(location.search).get("tab");
  if (q && TABS.some(([id]) => id === q)) return q as StudioTab;
  try {
    const saved = localStorage.getItem(STUDIO_TAB);
    if (saved && TABS.some(([id]) => id === saved)) return saved as StudioTab;
  } catch {
  }
  return "chat";
}

function saveTab(tab: StudioTab) {
  try {
    localStorage.setItem(STUDIO_TAB, tab);
  } catch {
  }
  const u = new URL(location.href);
  u.searchParams.set("tab", tab);
  history.replaceState(null, "", `${u.pathname}${u.search}`);
}

export async function askjPage(root: HTMLElement) {
  let activeTab: StudioTab = initialTab();
  let disposed = false;
  let botTimer: ReturnType<typeof setTimeout> | null = null;
  let providersData: any = null;
  let coached: any[] = [];

  const cleanup = () => {
    disposed = true;
    if (botTimer !== null) clearTimeout(botTimer);
    botTimer = null;
    window.removeEventListener(LEAVE, cleanup);
  };
  window.addEventListener(LEAVE, cleanup);

  const heroPills = h("div", { class: "askj-hero-pills" });
  const heroChips = h("div", { class: "askj-hero-chips" });
  const heroPop = h("div", { class: "askj-hero-pop", hidden: true });
  let openHeroRole: "quick" | "deep" | "live" | null = null;
  const hero = h(
    "header",
    { class: "askj-hero" },
    h("div", { class: "askj-hero-emblem" }, h("img", { src: "/askj-logo.svg", alt: "AskJ", class: "askj-hero-logo" })),
    h(
      "div",
      { class: "askj-hero-meta" },
      h("div", { class: "askj-hero-title-row" }, h("h1", { class: "askj-hero-title" }, "AskJ Studio"), h("span", { class: "askj-hero-sub dim small" }, "Multi-provider AI copilot · Replay Coach · Model Lab · Test an idea · Playbook Memory")),
      heroPills,
      heroChips,
      heroPop,
    ),
  );

  const tabBar = h("div", { class: "askj-tabs", role: "tablist", "aria-label": "AskJ Studio views" });
  const panes: Record<StudioTab, HTMLElement> = {
    chat: h("div", { class: "askj-pane", role: "tabpanel" }),
    lab: h("div", { class: "askj-pane", role: "tabpanel" }),
    bots: h("div", { class: "askj-pane", role: "tabpanel" }),
    training: h("div", { class: "askj-pane", role: "tabpanel" }),
    providers: h("div", { class: "askj-pane", role: "tabpanel" }),
  };

  const tabBtns: Partial<Record<StudioTab, HTMLButtonElement>> = {};
  for (const [id, label] of TABS) {
    const b = h(
      "button",
      {
        type: "button",
        role: "tab",
        class: "askj-tab",
        "aria-selected": String(id === activeTab),
        onclick: () => switchTab(id),
      },
      label,
    ) as HTMLButtonElement;
    tabBtns[id] = b;
    tabBar.append(b);
  }
  // The phone has no top bar with these pages in it.
  const pill = (href: string, name: string) => h("a", { class: "askj-tab", href, "data-nav": "1" }, name);
  if (document.documentElement.classList.contains("phone")) tabBtns.chat!.after(pill("/inplay", "In play"), pill("/bots", "Bots"));

  // Inline QUICK model switcher (rendered in Copilot Console header)
  const chatModelSel = h("select", {
    class: "askj-model-sel",
    "aria-label": "Active QUICK model",
    title: "Switch AskJ model",
    hidden: true,
  }) as HTMLSelectElement;
  const chatModelMsg = h("span", { class: "small dim", "aria-live": "polite" });

  const syncChatModelSelect = () => {
    const models: string[] = Array.isArray(providersData?.models) ? providersData.models : [];
    const favs: string[] = Array.isArray(providersData?.favorites) ? providersData.favorites : [];
    const cur = String(providersData?.settings?.quick_model ?? "");
    const all = [...new Set([...(cur ? [cur] : []), ...favs, ...models])];
    chatModelSel.hidden = all.length === 0;
    if (all.length) {
      clear(chatModelSel, ...all.map((m) => h("option", { value: m, selected: m === cur }, `${favs.includes(m) ? "★ " : ""}${modelName(m) || m}`)));
      if (all.includes(cur)) chatModelSel.value = cur;
    }
    chatView.setProviders(providersData, () => {
      syncChatModelSelect();
      void paintHero();
    });
  };

  const promoteRoleModel = async (role: "quick" | "deep" | "live", nextModel: string, statusEl?: HTMLElement) => {
    const s = providersData?.settings ?? {};
    if (statusEl) statusEl.textContent = "Saving…";
    const payload = {
      quick_model: role === "quick" ? nextModel : String(s.quick_model ?? "gemini-3.5-flash-lite"),
      quick_effort: String(s.quick_effort ?? "low"),
      deep_model: role === "deep" ? nextModel : String(s.deep_model ?? "gemini-3-flash-preview"),
      deep_effort: String(s.deep_effort ?? "medium"),
      live_model: role === "live" ? nextModel : String(s.live_model ?? "gemini-3.5-flash-lite"),
      auto_fallback: s.auto_fallback !== false,
      lean_mode: Boolean(s.lean_mode),
      pack_tokens: Number(s.pack_tokens ?? 4000),
      keep_warm_minutes: Number(s.keep_warm_minutes ?? 0),
      daily_budget: Number(s.daily_budget ?? 0.5),
      daily_limit: Number(s.daily_limit ?? 1.0),
      monthly_credit: Number(s.monthly_credit ?? 200),
    };
    const res = await post("/api/setup/claude", payload);
    const err = errorOf(res);
    if (err) {
      if (statusEl) statusEl.textContent = err;
      return false;
    }
    if (providersData?.settings) {
      providersData.settings.quick_model = payload.quick_model;
      providersData.settings.deep_model = payload.deep_model;
      providersData.settings.live_model = payload.live_model;
    }
    if (statusEl) statusEl.textContent = `Saved · ${role.toUpperCase()} → ${modelName(nextModel) || nextModel}`;
    openHeroRole = null;
    heroPop.hidden = true;
    syncChatModelSelect();
    void paintHero();
    void chatView.refresh();
    return true;
  };

  const renderHeroPopover = (role: "quick" | "deep" | "live") => {
    const models: string[] = Array.isArray(providersData?.models) ? providersData.models : [];
    const favs: string[] = Array.isArray(providersData?.favorites) ? providersData.favorites : [];
    const cur = String(providersData?.settings?.[`${role}_model`] ?? "");
    const choices = [...new Set([...favs, ...(cur ? [cur] : []), ...models])].slice(0, 14);
    heroPop.hidden = false;
    clear(
      heroPop,
      h("span", { class: "label" }, `Switch ${role.toUpperCase()}:`),
      ...choices.map((m) =>
        h(
          "button",
          {
            type: "button",
            class: `mini askj-pop-btn${m === cur ? " active" : ""}`,
            onclick: () => void promoteRoleModel(role, m, chatModelMsg),
          },
          `${favs.includes(m) ? "★ " : ""}${modelName(m) || m}`,
        ),
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini askj-pop-more",
          onclick: () => {
            openHeroRole = null;
            heroPop.hidden = true;
            switchTab("providers");
          },
        },
        "More settings →",
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          "aria-label": "Close model switcher",
          onclick: () => {
            openHeroRole = null;
            heroPop.hidden = true;
          },
        },
        "×",
      ),
    );
  };

  // Build Hero updater
  const paintHero = async () => {
    const [pr, cl] = await Promise.all([get("/api/askj/providers"), get("/api/claude")]);
    if (disposed) return;
    if (pr.status === 200 && pr.data) providersData = pr.data;
    syncChatModelSelect();
    const provs: any[] = providersData?.providers ?? cl.data?.providers ?? [];
    clear(
      heroPills,
      ...provs.map((p) =>
        h(
          "span",
          { class: `askj-prov-pill ${p.configured ? "on" : "off"}`, title: `${p.label} (${p.env_var})` },
          h("span", { class: "askj-dot" }),
          p.id.toUpperCase(),
        ),
      ),
    );
    const gears = cl.data?.gears ?? {};
    const qm = gears.quick?.model ?? providersData?.settings?.quick_model ?? "";
    const dm = gears.deep?.model ?? providersData?.settings?.deep_model ?? "";
    const lm = gears.live?.model ?? providersData?.settings?.live_model ?? "";
    const spent = cl.data?.spent_today;
    const budget = cl.data?.budget ?? providersData?.settings?.daily_budget;
    const lean = Boolean(providersData?.settings?.lean_mode || cl.data?.lean_mode);
    const chipBtn = (role: "quick" | "deep" | "live", text: string, extraClass = "") =>
      h(
        "button",
        {
          type: "button",
          class: extraClass ? `chip ${extraClass}` : "chip",
          "aria-expanded": String(openHeroRole === role),
          title: `Click to quick-switch ${role.toUpperCase()} model`,
          onclick: () => {
            if (openHeroRole === role) {
              openHeroRole = null;
              heroPop.hidden = true;
              return;
            }
            openHeroRole = role;
            renderHeroPopover(role);
          },
        },
        text,
      );
    clear(
      heroChips,
      qm ? chipBtn("quick", `QUICK: ${modelName(qm)}`) : null,
      dm ? chipBtn("deep", `DEEP: ${modelName(dm)}`) : null,
      lm ? chipBtn("live", `LIVE: ${modelName(lm)}`, "askj-chip-live") : null,
      lean ? h("span", { class: "chip rs-g", title: "Lean / Tool-only mode skips the 60K daily data pack and cache warmups" }, "LEAN") : null,
      typeof spent === "number" && typeof budget === "number"
        ? h("span", { class: `chip ${spent >= budget ? "rs-r" : ""}` }, `TODAY ${money(spent)} / ${money(budget)}`)
        : null,
    );
  };

  // --- TAB 1: COPILOT CHAT ---
  const chatView = claudeView();
  const threadListEl = h("div", { class: "askj-thread-list" }, h("p", { class: "dim small" }, "Loading threads…"));
  const threadMsg = h("div", { class: "small dim", "aria-live": "polite" });
  const renderThreads = (threads: any[], activeId: number | null) => {
    if (!Array.isArray(threads) || !threads.length) {
      clear(threadListEl, h("p", { class: "dim small" }, "No saved threads yet."));
      return;
    }
    clear(
      threadListEl,
      ...threads.map((th) => {
        const isCur = th.id === activeId;
        return h(
          "div",
          { class: `askj-thread-item${isCur ? " active" : ""}` },
          h(
            "button",
            {
              type: "button",
              class: "askj-thread-btn",
              onclick: () => void chatView.selectThread(th.id),
            },
            h("span", { class: "askj-thread-title" }, String(th.title || `Thread #${th.id}`)),
            h("span", { class: "askj-thread-meta dim small" }, `${th.message_count ?? 0} msg${th.message_count === 1 ? "" : "s"}${th.preview ? ` · ${th.preview}` : ""}`),
          ),
          h(
            "span",
            { class: "askj-thread-acts" },
            h(
              "button",
              {
                type: "button",
                class: "mini askj-thread-ico",
                title: "Rename thread",
                "aria-label": `Rename thread ${th.title}`,
                onclick: async () => {
                  const next = await askText("Rename thread:", String(th.title || ""));
                  if (!next || !next.trim()) return;
                  const rr = await post(`/api/claude/threads/${th.id}/rename`, { title: next.trim() });
                  const err = errorOf(rr);
                  if (err) {
                    threadMsg.textContent = err;
                    return;
                  }
                  threadMsg.textContent = "";
                  renderThreads(rr.data?.threads ?? [], activeId);
                },
              },
              "✎",
            ),
            h(
              "button",
              {
                type: "button",
                class: "mini askj-thread-ico",
                title: "Delete thread",
                "aria-label": `Delete thread ${th.title}`,
                onclick: async () => {
                  const dr = await post(`/api/claude/threads/${th.id}/delete`, {});
                  const err = errorOf(dr);
                  if (err) {
                    threadMsg.textContent = err;
                    return;
                  }
                  threadMsg.textContent = "";
                  if (typeof dr.data?.conversation === "number") {
                    await chatView.selectThread(dr.data.conversation);
                  } else {
                    await chatView.refresh();
                  }
                },
              },
              "×",
            ),
          ),
        );
      }),
    );
  };
  chatView.onState((d) => {
    renderThreads(d.threads ?? [], typeof d.conversation === "number" ? d.conversation : null);
  });
  chatModelSel.addEventListener("change", () => {
    void promoteRoleModel("quick", chatModelSel.value, chatModelMsg);
  });
  const chatSymInput = h("input", { type: "text", placeholder: "Symbol (e.g. NVDA)", class: "askj-sym-in", "aria-label": "Context symbol", maxlength: "16" }) as HTMLInputElement;
  const quickPrompt = (label: string, makePrompt: (sym: string) => string) =>
    h(
      "button",
      {
        type: "button",
        class: "mini askj-prompt-chip",
        onclick: () => {
          const sym = chatSymInput.value.trim().toUpperCase() || "SPY";
          void chatView.ask(makePrompt(sym), true);
        },
      },
      label,
    );
  const promptStrip = h(
    "div",
    { class: "askj-prompt-strip" },
    chatSymInput,
    quickPrompt("Analyze L2 & Tape", (s) => `Call get_microstructure for ${s} and summarize OBI, tape delta/CVD trend, spread risk, and any walls or absorption.`),
    quickPrompt("Kalshi L2 Perps", () => "Call get_kalshi_markets (kind: perps) and summarize the top open perpetual contracts and funding rates."),
    quickPrompt("Scan HOD Momentum", () => "Call get_hod_events and summarize the top current High-of-Day momentum alerts and catalysts."),
    quickPrompt("Coach Last Replay", () => "Call get_replays (limit 1), then inspect that replay by id and give me one crisp process takeaway."),
    quickPrompt("Review Today's Risk", () => "Call get_books and get_limits_and_exclusions and summarize my exposure and risk limits."),
    quickPrompt("Check Playbook", () => "Call get_playbook and summarize my active setups and rules."),
    quickPrompt("/rules", () => "/rules"),
  );
  const threadRail = h(
    "aside",
    { class: "askj-thread-rail", "aria-label": "Conversation threads" },
    h(
      "button",
      {
        type: "button",
        class: "primary mini askj-new-thread",
        onclick: () => void chatView.newThread(),
      },
      "+ New Thread",
    ),
    threadMsg,
    threadListEl,
  );
  panes.chat.append(
    h(
      "section",
      { class: "panel askj-chat-panel" },
      h("div", { class: "askj-chat-head" }, h("strong", {}, "Copilot Console"), chatModelSel, chatModelMsg, chatView.strip),
      h(
        "div",
        { class: "askj-chat-shell" },
        threadRail,
        h("div", { class: "askj-chat-main" }, promptStrip, chatView.el),
      ),
    ),
  );

  // --- TAB 3: MODEL LAB (B3) ---
  let evalPresetsList: any[] = [];
  let evalRunsList: any[] = [];
  let evalBoardList: any[] = [];
  let labSelectedModels = new Set<string>();
  const labRoleSel = h(
    "select",
    { "aria-label": "Eval role" },
    ...["live", "quick", "deep", "replay", "custom"].map((r) => h("option", { value: r }, r.toUpperCase())),
  ) as HTMLSelectElement;
  const labPresetSel = h("select", { "aria-label": "Eval preset" }) as HTMLSelectElement;
  const labSymIn = h("input", { type: "text", value: "SPY", class: "askj-sym-in", "aria-label": "Eval symbol", maxlength: "24" }) as HTMLInputElement;
  const labToolsChk = h("input", { type: "checkbox", "aria-label": "Allow read-only tools" }) as HTMLInputElement;
  const labTitleIn = h("input", { type: "text", value: "Live L2 / Tape Triage", placeholder: "Prompt title", "aria-label": "Eval prompt title" }) as HTMLInputElement;
  const labPromptIn = h("textarea", { rows: "3", class: "askj-bot-text", placeholder: "Prompt to freeze and send identically to up to 5 models…" }) as HTMLTextAreaElement;
  const labModelPicker = h("div", { class: "askj-lab-models" });
  const labMsg = h("div", { "aria-live": "polite" });
  const labResultsHost = h("div", { class: "askj-lab-results" }, h("p", { class: "dim small" }, "Select 1–5 models and click Run Bake-Off to compare TTFT, latency, cost, tools, and response quality."));
  const labBoardHost = h("div", { class: "askj-lab-board" }, note("Loading leaderboard…"));

  const renderLabModelPicker = () => {
    const models: string[] = Array.isArray(providersData?.models) ? providersData.models : [];
    const favs: string[] = Array.isArray(providersData?.favorites) ? providersData.favorites : [];
    const all = [...new Set([...favs, ...models])];
    if (!labSelectedModels.size && all.length) {
      for (const m of all.slice(0, 2)) labSelectedModels.add(m);
    }
    clear(
      labModelPicker,
      ...all.slice(0, 24).map((m) => {
        const chk = h("input", { type: "checkbox", checked: labSelectedModels.has(m), "aria-label": `Select ${m}` }) as HTMLInputElement;
        chk.addEventListener("change", () => {
          if (chk.checked) {
            if (labSelectedModels.size >= 5) {
              chk.checked = false;
              clear(labMsg, note("Pick at most 5 models per bake-off.", "warn"));
              return;
            }
            labSelectedModels.add(m);
          } else {
            labSelectedModels.delete(m);
          }
        });
        return h("label", { class: `askj-lab-chip${favs.includes(m) ? " fav" : ""}` }, chk, ` ${favs.includes(m) ? "★ " : ""}${modelName(m) || m}`);
      }),
    );
  };

  const renderLabResults = () => {
    if (!evalRunsList.length) {
      clear(labResultsHost, h("p", { class: "dim small" }, "No eval runs recorded yet."));
      return;
    }
    clear(
      labResultsHost,
      h(
        "div",
        { class: "askj-lab-grid" },
        ...evalRunsList.slice(0, 15).map((run) => {
          const rateSel = h(
            "select",
            { "aria-label": `Rating for run ${run.id}` },
            h("option", { value: "" }, "Rate…"),
            ...[1, 2, 3, 4, 5].map((n) => h("option", { value: String(n), selected: run.rating === n }, `${"★".repeat(n)} (${n})`)),
          ) as HTMLSelectElement;
          const tagsIn = h("input", { type: "text", value: String(run.tags ?? ""), placeholder: "tags (fast, crisp)", "aria-label": `Tags for run ${run.id}` }) as HTMLInputElement;
          const notesIn = h("input", { type: "text", value: String(run.notes ?? ""), placeholder: "notes", "aria-label": `Notes for run ${run.id}` }) as HTMLInputElement;
          return h(
            "article",
            { class: `askj-lab-card${run.ok ? "" : " err"}` },
            h(
              "div",
              { class: "askj-lab-card-head" },
              h("strong", {}, modelName(run.model) || run.model),
              h("span", { class: "chip" }, String(run.role).toUpperCase()),
              h("span", { class: `chip ${run.ok ? "rs-g" : "rs-r"}` }, run.ok ? "OK" : "ERR"),
            ),
            h(
              "div",
              { class: "small dim" },
              `TTFT ${run.ttft_ms}ms · Total ${run.latency_ms}ms · ${run.input_tokens}/${run.output_tokens} tok · $${Number(run.cost_usd ?? 0).toFixed(4)} · tools ${run.tool_calls_ok}ok/${run.tool_calls_err}err`,
            ),
            run.prompt_title ? h("div", { class: "small cyan" }, `${run.prompt_title}${run.context_symbol ? ` · ${run.context_symbol}` : ""}`) : null,
            run.error ? note(String(run.error), "bad") : h("pre", { class: "askj-lab-text" }, String(run.response_text || "(empty)")),
            h(
              "div",
              { class: "askj-lab-rate" },
              rateSel,
              tagsIn,
              notesIn,
              h(
                "button",
                {
                  type: "button",
                  class: "mini primary",
                  onclick: async () => {
                    const rr = await post(`/api/askj/evals/${run.id}/rate`, {
                      rating: rateSel.value ? Number(rateSel.value) : null,
                      tags: tagsIn.value.trim(),
                      notes: notesIn.value.trim(),
                    });
                    const err = errorOf(rr);
                    clear(labMsg, err ? note(err, "bad") : note(`Saved rating for ${modelName(run.model) || run.model}.`, "good"));
                    if (!err) {
                      evalBoardList = rr.data?.leaderboard ?? evalBoardList;
                      renderLabBoard();
                    }
                  },
                },
                "Save",
              ),
              h(
                "button",
                {
                  type: "button",
                  class: "mini",
                  onclick: async () => {
                    await post(`/api/askj/evals/${run.id}/delete`, {});
                    await loadLab();
                  },
                },
                "Delete",
              ),
            ),
          );
        }),
      ),
    );
  };

  const renderLabBoard = () => {
    if (!evalBoardList.length) {
      clear(labBoardHost, h("p", { class: "dim small" }, "Run a bake-off to populate the leaderboard."));
      return;
    }
    clear(
      labBoardHost,
      h(
        "div",
        { class: "k-tw" },
        h(
          "table",
          { class: "askj-lab-table" },
          h(
            "thead",
            {},
            h("tr", {}, h("th", {}, "Role"), h("th", {}, "Model"), h("th", {}, "Runs"), h("th", {}, "OK %"), h("th", {}, "TTFT"), h("th", {}, "Latency"), h("th", {}, "Avg $"), h("th", {}, "Rating"), h("th", {}, "Promote")),
          ),
          h(
            "tbody",
            {},
            ...evalBoardList.map((row) =>
              h(
                "tr",
                {},
                h("td", {}, String(row.role).toUpperCase()),
                h("td", {}, h("strong", {}, modelName(row.model) || row.model), h("div", { class: "small dim" }, row.model)),
                h("td", { class: "num" }, String(row.runs)),
                h("td", { class: "num" }, `${Math.round(Number(row.ok_rate ?? 0) * 100)}%`),
                h("td", { class: "num" }, `${Math.round(Number(row.avg_ttft_ms ?? 0))}ms`),
                h("td", { class: "num" }, `${Math.round(Number(row.avg_latency_ms ?? 0))}ms`),
                h("td", { class: "num" }, `$${Number(row.avg_cost_usd ?? 0).toFixed(4)}`),
                h("td", { class: "num" }, row.avg_rating != null ? `${Number(row.avg_rating).toFixed(1)}★ (${row.rated_count})` : "—"),
                h(
                  "td",
                  {},
                  h(
                    "div",
                    { class: "askj-btn-row" },
                    ...(["live", "quick", "deep"] as const).map((role) =>
                      h(
                        "button",
                        {
                          type: "button",
                          class: "mini",
                          onclick: async () => {
                            const ok = await promoteRoleModel(role, String(row.model));
                            clear(labMsg, ok ? note(`Promoted ${modelName(row.model) || row.model} to ${role.toUpperCase()}.`, "good") : note("Promote failed.", "bad"));
                          },
                        },
                        `→ ${role.toUpperCase()}`,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  };

  labPresetSel.addEventListener("change", () => {
    const p = evalPresetsList.find((x) => x.id === labPresetSel.value);
    if (!p) return;
    labRoleSel.value = p.role;
    labTitleIn.value = p.title;
    labSymIn.value = p.symbol;
    labToolsChk.checked = Boolean(p.with_tools);
    labPromptIn.value = p.prompt;
  });

  const loadLab = async () => {
    if (!providersData) {
      const pr = await get("/api/askj/providers");
      if (pr.status === 200 && pr.data) providersData = pr.data;
    }
    const r = await get("/api/askj/evals");
    if (disposed) return;
    const err = errorOf(r);
    if (err) return clear(labMsg, note(err, "bad"));
    evalPresetsList = Array.isArray(r.data?.presets) ? r.data.presets : [];
    evalRunsList = Array.isArray(r.data?.runs) ? r.data.runs : [];
    evalBoardList = Array.isArray(r.data?.leaderboard) ? r.data.leaderboard : [];
    if (evalPresetsList.length && !labPresetSel.options.length) {
      clear(labPresetSel, ...evalPresetsList.map((p) => h("option", { value: p.id }, `${p.title} (${String(p.role).toUpperCase()})`)));
      const first = evalPresetsList[0];
      if (!labPromptIn.value.trim()) {
        labRoleSel.value = first.role;
        labTitleIn.value = first.title;
        labSymIn.value = first.symbol;
        labToolsChk.checked = Boolean(first.with_tools);
        labPromptIn.value = first.prompt;
      }
    }
    renderLabModelPicker();
    renderLabResults();
    renderLabBoard();
  };

  panes.lab.append(
    h(
      "section",
      { class: "panel" },
      h("h2", {}, "AskJ Model Lab — Side-by-Side Bake-Off", hint("Sends the identical frozen prompt & snapshot to 1–5 models, records TTFT, latency, token cost, and tool-call pass/fail into SQLite, and lets you rate & promote winners.", "model lab")),
      h("div", { class: "askj-mem-row" }, labPresetSel, labRoleSel, labSymIn, h("label", { class: "askj-inline-chk small" }, labToolsChk, " Allow tools")),
      labTitleIn,
      labPromptIn,
      h("div", { class: "small dim" }, "Pick 1–5 models to compare:"),
      labModelPicker,
      h(
        "div",
        { class: "askj-btn-row" },
        h(
          "button",
          {
            type: "button",
            class: "primary",
            onclick: async () => {
              const models = [...labSelectedModels];
              if (!models.length) return clear(labMsg, note("Select at least 1 model.", "warn"));
              if (!labPromptIn.value.trim()) return clear(labMsg, note("Enter a prompt first.", "warn"));
              clear(labMsg, note(`Running bake-off across ${models.length} model(s)…`, "info"));
              const rr = await post("/api/askj/evals/run", {
                role: labRoleSel.value,
                prompt_title: labTitleIn.value.trim() || "Custom Prompt",
                prompt: labPromptIn.value.trim(),
                models,
                symbol: labSymIn.value.trim().toUpperCase() || undefined,
                with_tools: labToolsChk.checked,
              });
              const err = errorOf(rr);
              if (err) return clear(labMsg, note(err, "bad"));
              clear(labMsg, note(`Completed batch ${rr.data?.batch_id ?? ""} (${(rr.data?.runs ?? []).length} run(s)).`, "good"));
              await loadLab();
              void paintHero();
            },
          },
          "Run Bake-Off",
        ),
        h("button", { type: "button", class: "mini", onclick: () => void loadLab() }, "Refresh"),
      ),
      labMsg,
    ),
    h("section", { class: "panel" }, h("h2", {}, "Rolling Leaderboard"), labBoardHost),
    h("section", { class: "panel" }, h("h2", {}, "Recent Eval Runs"), labResultsHost),
  );

  // --- TAB 4: BOT BUILDER ---
  const botSymSel = h(
    "select",
    { class: "askj-sym-in", "aria-label": "Bot symbol" },
    ...["QQQM", "GLDM", "SPY", "QQQ", "XLC", "XLY", "IWM"].map((s) => h("option", { value: s }, s)),
  ) as HTMLSelectElement;
  const botText = h("textarea", { rows: "3", class: "askj-bot-text", placeholder: "Describe a trading bot idea in plain English (or click a template below)…" }) as HTMLTextAreaElement;
  const botMsg = h("div", { "aria-live": "polite" });
  const botCurrent = h("div", { class: "askj-bot-current" });
  const botList = h("div", { class: "askj-bot-list" }, note("Loading bot tries…"));
  let currentTryId: number | null = null;

  const loadBotList = async () => {
    const r = await get("/api/research");
    if (disposed) return;
    if (errorOf(r)) return clear(botList, note(errorOf(r)!, "bad"));
    const tries: any[] = r.data?.tries ?? [];
    clear(
      botList,
      tries.length
        ? h(
            "div",
            { class: "askj-try-grid" },
            ...tries.slice(0, 12).map((t) =>
              h(
                "button",
                {
                  type: "button",
                  class: `askj-try-row${currentTryId === t.id ? " active" : ""}`,
                  onclick: () => void openBotTry(t.id),
                },
                h("strong", {}, t.family ? `${t.ticker} ${t.family}` : `#${t.id}`),
                " ",
                rsChip(t),
                h("span", { class: "dim small" }, ` ${String(t.words ?? "").slice(0, 60)}`),
              ),
            ),
          )
        : h("p", { class: "dim small" }, "No bot tries yet. Pick a template above and click Translate to Bot Rules."),
    );
  };

  const openBotTry = async (id: number) => {
    currentTryId = id;
    if (botTimer !== null) {
      clearTimeout(botTimer);
      botTimer = null;
    }
    const r = await get(`/api/research/${id}`);
    if (disposed) return;
    if (errorOf(r)) return clear(botCurrent, note(errorOf(r)!, "bad"));
    const t = r.data?.try ?? r.data;
    const rows: any[][] = r.data?.rows ?? t.rows ?? [];
    const src = `table research_tries, row id=${id}`;
    const setParam = async (key: string, value: string) => {
      const res = await post(`/api/research/${id}/set`, { key, value });
      if (errorOf(res)) return clear(botMsg, note(errorOf(res)!, "bad"));
      clear(botMsg, note(`Updated ${key}.`, "good"));
      void openBotTry(id);
    };
    clear(
      botCurrent,
      h("div", { class: "askj-bot-card-head" }, h("strong", {}, t.family ? `${t.ticker} · ${t.family}` : `Try #${id}`), rsChip(t)),
      rows.length
        ? h("ul", { class: "askj-rule-list" }, ...rows.map((parts) => ruleRow(parts, src, t.state === "running" ? null : setParam)))
        : h("p", { class: "dim small" }, t.stopped_at || t.words || ""),
      h(
        "div",
        { class: "askj-btn-row" },
        t.family && t.state !== "running"
          ? h(
              "button",
              {
                type: "button",
                class: "primary mini",
                onclick: async () => {
                  const rr = await post(`/api/research/${id}/run`, {});
                  if (errorOf(rr)) return clear(botMsg, note(errorOf(rr)!, "bad"));
                  clear(botMsg, note("Running 6-stage backtest…", "info"));
                  void openBotTry(id);
                },
              },
              "Run 6-Stage Backtest",
            )
          : null,
        t.result?.passed
          ? h(
              "button",
              {
                type: "button",
                class: "mini",
                onclick: async () => {
                  const sr = await post(`/api/research/${id}/send`, {});
                  if (errorOf(sr)) return clear(botMsg, note(errorOf(sr)!, "bad"));
                  clear(botMsg, note("Sent to Ideas for your confirmation.", "good"));
                },
              },
              "Send to Ideas",
            )
          : null,
        h("a", { href: "/ideas", "data-nav": "1", class: "button mini" }, "Ideas ↗"),
        h("a", { href: "/strategies", "data-nav": "1", class: "button mini" }, "Strategies ↗"),
        h("a", { href: "/research", "data-nav": "1", class: "button mini" }, "Full Research Desk ↗"),
      ),
      t.result ? historyView(t) : null,
    );
    if (t.state === "queued" || t.state === "running") {
      botTimer = setTimeout(() => void openBotTry(id), 1500);
    }
    void loadBotList();
  };

  const botTemplatesEl = h(
    "div",
    { class: "askj-tpl-grid" },
    ...BOT_TEMPLATES.map((tpl) =>
      h(
        "button",
        {
          type: "button",
          class: "askj-tpl-card",
          onclick: () => {
            botText.value = tpl.starter.replace("{SYM}", botSymSel.value || "QQQM");
            botText.focus();
          },
        },
        h("strong", {}, tpl.title),
        h("span", { class: "dim small" }, tpl.starter.replace("{SYM}", botSymSel.value || "QQQM")),
      ),
    ),
  );

  panes.bots.append(
    h(
      "section",
      { class: "panel" },
      h("h2", {}, "Test an idea", hint("AskJ translates your idea into a strict deterministic rule verified across 6 backtest stages (normal & double costs + 1,000 random entries). Nothing trades live automatically.", "testing an idea")),
      h("div", { class: "askj-btn-row" }, h("span", { class: "label" }, "Template Symbol"), botSymSel),
      botTemplatesEl,
      botText,
      h(
        "div",
        { class: "askj-btn-row" },
        h(
          "button",
          {
            type: "button",
            class: "primary",
            onclick: async () => {
              const words = botText.value.trim();
              if (!words) return clear(botMsg, note("Enter or pick a bot idea first.", "warn"));
              clear(botMsg, note("Translating idea into deterministic bot rules…", "info"));
              const r = await post("/api/research/rule", { words });
              const err = errorOf(r);
              if (err) return clear(botMsg, note(err, "bad"));
              if (r.data?.refused) return clear(botMsg, note(r.data.refused, "warn"));
              clear(botMsg, note("Rule built. Edit any number below, then run the 6-stage backtest.", "good"));
              if (r.data?.id) void openBotTry(r.data.id);
              void paintHero();
            },
          },
          "Translate to Bot Rules",
        ),
      ),
      botMsg,
      botCurrent,
    ),
    h("section", { class: "panel" }, h("h2", {}, "Recent Bot Tries"), botList),
  );

  // --- TAB 4: PLAYBOOK & TRAINING ---
  const memKindSel = h("select", { "aria-label": "Memory kind" }, ...["playbook", "lesson", "prompt"].map((k) => h("option", { value: k }, k.toUpperCase()))) as HTMLSelectElement;
  const memTitleIn = h("input", { type: "text", placeholder: "Title (e.g. LF HOD First Pullback)", "aria-label": "Memory title" }) as HTMLInputElement;
  const memTagIn = h("input", { type: "text", placeholder: "Setup tag (e.g. LF_HOD)", "aria-label": "Setup tag" }) as HTMLInputElement;
  const memRegimeIn = h("input", { type: "text", placeholder: "Regime (any, trend, small_cap_bull)", value: "any", "aria-label": "Regime" }) as HTMLInputElement;
  const memRulesIn = h("textarea", { rows: "2", placeholder: "Rules, edge, or style guidance for AskJ…", "aria-label": "Memory rules" }) as HTMLTextAreaElement;
  const memTrigIn = h("input", { type: "text", placeholder: "Entry triggers (optional)", "aria-label": "Triggers" }) as HTMLInputElement;
  const memTrapIn = h("input", { type: "text", placeholder: "D-grade traps to avoid (optional)", "aria-label": "Traps" }) as HTMLInputElement;
  const memMsg = h("div", { "aria-live": "polite" });
  const memStats = h("div", { class: "askj-mem-stats" });
  const memProposals = h("div", { class: "askj-mem-proposals" });
  const memList = h("div", { class: "askj-mem-list" }, note("Loading playbook & lessons…"));

  const loadMemory = async () => {
    const r = await get("/api/askj/memory");
    if (disposed) return;
    if (errorOf(r)) return clear(memList, note(errorOf(r)!, "bad"));
    const items: any[] = r.data?.items ?? [];
    const grades = r.data?.replay_grades ?? {};
    const card = r.data?.latest_report_card;
    clear(
      memStats,
      h("span", { class: "chip" }, `${r.data?.replay_count ?? 0} replays`),
      ...Object.entries(grades).map(([g, n]) => h("span", { class: "chip" }, `${g}: ${n}`)),
      card?.process_goal ? h("span", { class: "small dim" }, `Latest goal: "${card.process_goal}"`) : null,
    );
    clear(
      memList,
      items.length
        ? h(
            "div",
            { class: "askj-mem-grid" },
            ...items.map((it) =>
              h(
                "article",
                { class: `askj-mem-card${it.active ? "" : " muted"}` },
                h(
                  "div",
                  { class: "askj-mem-head" },
                  h("span", { class: "chip" }, String(it.kind).toUpperCase()),
                  h("strong", {}, it.title),
                  it.setup_tag ? h("span", { class: "dim small" }, `#${it.setup_tag}`) : null,
                  h("span", { class: "dim small" }, `regime: ${it.regime}`),
                ),
                h("p", { class: "askj-mem-rules" }, it.rules),
                it.triggers ? h("p", { class: "small good" }, `Triggers: ${it.triggers}`) : null,
                it.traps ? h("p", { class: "small down" }, `Avoid: ${it.traps}`) : null,
                h(
                  "div",
                  { class: "askj-btn-row" },
                  h(
                    "button",
                    {
                      type: "button",
                      class: "mini",
                      onclick: async () => {
                        await post("/api/askj/memory", {
                          id: it.id,
                          kind: it.kind,
                          title: it.title,
                          setup_tag: it.setup_tag,
                          rules: it.rules,
                          triggers: it.triggers,
                          traps: it.traps,
                          regime: it.regime,
                          active: !it.active,
                          source: it.source,
                        });
                        void loadMemory();
                      },
                    },
                    it.active ? "Disable" : "Enable",
                  ),
                  h(
                    "button",
                    {
                      type: "button",
                      class: "mini",
                      onclick: async () => {
                        await post(`/api/askj/memory/${it.id}/delete`, {});
                        void loadMemory();
                      },
                    },
                    "Delete",
                  ),
                ),
              ),
            ),
          )
        : h("p", { class: "dim small" }, "No Playbook entries yet. Add your setups above or extract candidate lessons from graded replays."),
    );
  };

  const memForm = h(
    "form",
    {
      class: "askj-mem-form",
      onsubmit: async (e: Event) => {
        e.preventDefault();
        const r = await post("/api/askj/memory", {
          kind: memKindSel.value,
          title: memTitleIn.value.trim(),
          setup_tag: memTagIn.value.trim(),
          regime: memRegimeIn.value.trim() || "any",
          rules: memRulesIn.value.trim(),
          triggers: memTrigIn.value.trim(),
          traps: memTrapIn.value.trim(),
          active: true,
        });
        const err = errorOf(r);
        if (err) return clear(memMsg, note(err, "bad"));
        memTitleIn.value = "";
        memTagIn.value = "";
        memRulesIn.value = "";
        memTrigIn.value = "";
        memTrapIn.value = "";
        clear(memMsg, note("Saved to AskJ Playbook Memory.", "good"));
        void loadMemory();
      },
    },
    h("div", { class: "askj-mem-row" }, memKindSel, memTitleIn, memTagIn, memRegimeIn),
    memRulesIn,
    h("div", { class: "askj-mem-row" }, memTrigIn, memTrapIn, h("button", { type: "submit", class: "primary mini" }, "Save Entry")),
  );

  // The coach for saved replays, and what it said.
  const coachMsg = h("div", { "aria-live": "polite" });
  const coachLog = h("div", { class: "askj-digest-log" });
  const replayHost = h("div", { class: "askj-replay-list" }, note("Loading replays…"));

  const coachReplay = async (id: number) => {
    clear(coachMsg, note(`Coaching Replay #${id}…`, "info"));
    const r = await post("/api/askj/digest", { replay_id: id });
    const err = errorOf(r);
    if (err) return clear(coachMsg, note(err, r.status === 429 ? "warn" : "bad"));
    clear(coachMsg);
    coached = [{ ...r.data, at: new Date().toLocaleTimeString() }, ...coached].slice(0, 12);
    clear(
      coachLog,
      ...coached.map((item) =>
        h(
          "article",
          { class: "askj-digest-card" },
          h(
            "div",
            { class: "askj-digest-meta small dim" },
            h("strong", { class: "violet" }, `REPLAY #${item.replay_id} · ${item.symbol}`),
            ` · ${modelName(item.model)} · ${item.latency_ms} ms · $${Number(item.cost_usd ?? 0).toFixed(4)}`,
            ` · ${item.at}`,
          ),
          h("p", { class: "askj-digest-text" }, item.text || "(empty reply)"),
          item.answered ? h("div", { class: "dim small answered" }, item.answered) : null,
        ),
      ),
    );
    void paintHero();
  };

  const loadReplays = async () => {
    const r = await get("/api/askj/telemetry");
    if (disposed) return;
    const err = errorOf(r);
    if (err) return clear(replayHost, note(err, "bad"));
    const replays: any[] = r.data?.recent_replays ?? [];
    clear(
      replayHost,
      replays.length
        ? h(
            "div",
            { class: "askj-replay-grid" },
            ...replays.slice(0, 10).map((rep) =>
              h(
                "div",
                { class: "askj-replay-row" },
                h("div", {},
                  h("strong", {}, `${rep.symbol}`),
                  ` · ${rep.title || `Replay #${rep.id}`}`,
                  rep.grade ? h("span", { class: "chip" }, ` ${rep.grade}`) : null,
                  h("div", { class: "dim small" }, `${rep.bar_count} bars · ${rep.tick_count} ticks · ${rep.execution_count} fills · ${String(rep.started_at ?? "").slice(0, 16)}`),
                ),
                h("button", { type: "button", class: "mini", onclick: () => void coachReplay(rep.id) }, "Coach Replay"),
              ),
            ),
          )
        : h("p", { class: "dim small" }, "No saved Chart Replays yet. Save a recording on the Replay page to coach it here."),
    );
  };

  panes.training.append(
    h(
      "section",
      { class: "panel" },
      h("h2", {}, "Playbook, Desk Lessons & Training", hint("Personalize AskJ safely without fine-tuning: active entries are included in AskJ's reference context and live L2 coach prompts. Extracted lessons never apply until you click Approve.", "playbook memory")),
      memStats,
      memForm,
      h(
        "div",
        { class: "askj-btn-row" },
        h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: async () => {
              clear(memMsg, note("Analyzing graded replays, trades & report cards…", "info"));
              const r = await post("/api/askj/memory/extract", {});
              const err = errorOf(r);
              if (err) return clear(memMsg, note(err, "bad"));
              const props: any[] = r.data?.proposals ?? [];
              if (!props.length) {
                clear(memMsg, note(r.data?.note ?? "No candidate lessons returned.", "info"));
                return;
              }
              clear(memMsg, note(`Found ${props.length} candidate lesson(s) via ${modelName(r.data?.model)} — approve any you want AskJ to keep.`, "good"));
              clear(
                memProposals,
                ...props.map((p) => {
                  const cardEl = h(
                    "div",
                    { class: "askj-mem-card proposed" },
                    h("strong", {}, String(p.title ?? "Lesson")),
                    " ",
                    p.setup_tag ? h("span", { class: "chip" }, String(p.setup_tag)) : null,
                    h("p", { class: "askj-mem-rules" }, String(p.rules ?? "")),
                    p.traps ? h("p", { class: "small down" }, `Avoid: ${p.traps}`) : null,
                    h(
                      "div",
                      { class: "askj-btn-row" },
                      h(
                        "button",
                        {
                          type: "button",
                          class: "primary mini",
                          onclick: async () => {
                            const sr = await post("/api/askj/memory", {
                              kind: "lesson",
                              title: String(p.title ?? "Desk Lesson"),
                              setup_tag: String(p.setup_tag ?? ""),
                              rules: String(p.rules ?? ""),
                              traps: String(p.traps ?? ""),
                              regime: String(p.regime ?? "any"),
                              active: true,
                              source: "reflection",
                            });
                            if (errorOf(sr)) return clear(memMsg, note(errorOf(sr)!, "bad"));
                            cardEl.remove();
                            void loadMemory();
                          },
                        },
                        "Approve & Save",
                      ),
                      h("button", { type: "button", class: "mini", onclick: () => cardEl.remove() }, "Dismiss"),
                    ),
                  );
                  return cardEl;
                }),
              );
              void paintHero();
            },
          },
          "Extract Lessons from Replays & Report Cards",
        ),
      ),
      memMsg,
      memProposals,
      memList,
    ),
    h("section", { class: "panel" }, h("h2", {}, "Saved Chart Replays — One-Click Coach"), coachMsg, coachLog, replayHost),
  );

  // --- TAB 6: PROVIDERS & MODELS ---
  const provGrid = h("div", { class: "askj-prov-grid" }, note("Loading providers…"));
  const pickerHost = h("div", { class: "askj-model-picker" });
  const routingHost = h("div", {});
  const provMsg = h("div", { "aria-live": "polite" });
  let pickerQuery = "";
  let pickerProv = "all";
  let syncedModels: { provider: string; id: string; label?: string }[] = [];
  const pickerSearchIn = h("input", {
    type: "search",
    placeholder: "Search models (e.g. gpt-5.4, gemini, claude, venice, qwen, lumo)…",
    "aria-label": "Search model catalog",
    class: "askj-picker-search",
  }) as HTMLInputElement;
  const pickerFiltersHost = h("div", { class: "askj-btn-row" });
  const pickerCountEl = h("div", { class: "small dim" });
  const pickerListHost = h("div", { class: "askj-picker-list" });
  pickerHost.append(pickerSearchIn, pickerFiltersHost, pickerCountEl, pickerListHost);

  const renderModelPicker = () => {
    const favs: string[] = Array.isArray(providersData?.favorites) ? providersData.favorites : [];
    const discovered: any[] = Array.isArray(providersData?.discovered_models) ? providersData.discovered_models : [];
    const baseModels: string[] = Array.isArray(providersData?.models) ? providersData.models : [];
    const seen = new Set<string>();
    const items: { id: string; provider: string; label: string; group: string }[] = [];
    const pushItem = (id: string, provider: string, label: string, group: string) => {
      if (!id || seen.has(id)) return;
      seen.add(id);
      items.push({ id, provider, label: label || modelName(id) || id, group });
    };
    for (const d of discovered) pushItem(String(d.id ?? ""), String(d.provider ?? "other"), String(d.label ?? d.name ?? d.id ?? ""), String(d.group ?? d.provider ?? ""));
    for (const s of syncedModels) pushItem(s.id, s.provider, s.label ?? s.id, `${s.provider} (live)`);
    for (const m of baseModels) {
      const prov = m.includes(":") ? m.split(":")[0] : m.startsWith("gpt-") || m.startsWith("o") ? "openai" : m.startsWith("gemini-") ? "gemini" : "anthropic";
      pushItem(m, prov, modelName(m) || m, prov);
    }
    const q = pickerQuery.trim().toLowerCase();
    const provs = ["all", ...new Set(items.map((x) => x.provider))];
    const filtered = items
      .filter((x) => (pickerProv === "all" || x.provider === pickerProv) && (!q || x.id.toLowerCase().includes(q) || x.label.toLowerCase().includes(q) || x.group.toLowerCase().includes(q)))
      .sort((a, b) => Number(favs.includes(b.id)) - Number(favs.includes(a.id)) || a.id.localeCompare(b.id));

    clear(
      pickerFiltersHost,
      ...provs.map((p) =>
        h(
          "button",
          {
            type: "button",
            class: `mini${pickerProv === p ? " primary" : ""}`,
            onclick: () => {
              pickerProv = p;
              renderModelPicker();
            },
          },
          p.toUpperCase(),
        ),
      ),
    );
    pickerCountEl.textContent = `${filtered.length} model(s) shown · ${favs.length} pinned`;
    clear(
      pickerListHost,
      ...filtered.slice(0, 60).map((it) => {
        const pinned = favs.includes(it.id);
        return h(
          "div",
          { class: `askj-picker-row${pinned ? " pinned" : ""}` },
          h(
            "button",
            {
              type: "button",
              class: `mini askj-star-btn${pinned ? " on" : ""}`,
              title: pinned ? "Unpin favorite" : "Pin to 1-click switcher",
              "aria-label": `${pinned ? "Unpin" : "Pin"} ${it.id}`,
              onclick: async () => {
                const rr = await post("/api/askj/favorites", { model: it.id, pinned: !pinned });
                const err = errorOf(rr);
                if (err) return clear(provMsg, note(err, "bad"));
                if (providersData) {
                  providersData.favorites = rr.data?.favorites ?? [];
                  if (!providersData.models?.includes(it.id)) providersData.models = [...(providersData.models ?? []), it.id];
                }
                syncChatModelSelect();
                renderModelPicker();
              },
            },
            pinned ? "★" : "☆",
          ),
          h("div", { class: "askj-picker-meta" }, h("strong", {}, it.label), " ", h("span", { class: "small dim" }, `${it.id} · ${it.group}`)),
          h(
            "div",
            { class: "askj-btn-row" },
            ...(["quick", "deep", "live"] as const).map((role) =>
              h(
                "button",
                {
                  type: "button",
                  class: "mini",
                  onclick: async () => {
                    const ok = await promoteRoleModel(role, it.id);
                    clear(provMsg, ok ? note(`Set ${role.toUpperCase()} to ${it.id}.`, "good") : note("Failed to update role.", "bad"));
                  },
                },
                `Use ${role.toUpperCase()}`,
              ),
            ),
          ),
        );
      }),
    );
  };
  pickerSearchIn.addEventListener("input", () => {
    pickerQuery = pickerSearchIn.value;
    renderModelPicker();
  });

  const loadProviders = async () => {
    const r = await get("/api/askj/providers");
    if (disposed) return;
    if (errorOf(r)) return clear(provGrid, note(errorOf(r)!, "bad"));
    const d = r.data;
    providersData = d;
    syncChatModelSelect();
    renderModelPicker();
    const provs: any[] = d.providers ?? [];

    clear(
      provGrid,
      ...provs.map((p) => {
        const isVenice = p.id === "venice";
        const keyIn = h("input", {
          type: p.is_url ? "text" : "password",
          value: p.is_url ? String(p.base_url ?? "") : "",
          placeholder: p.is_url ? "https://lumo-api.proton.me/v1 or OpenCode/Ollama URL" : `Paste ${p.env_var}`,
          autocomplete: "off",
          "aria-label": `${p.label} key`,
        }) as HTMLInputElement;
        const apiKeyIn = p.is_url
          ? (h("input", {
              type: "password",
              placeholder: p.has_api_key ? "API key set (paste to replace)" : "Optional Bearer API key (OpenCode / Lumo)",
              autocomplete: "off",
              "aria-label": `${p.label} API key`,
            }) as HTMLInputElement)
          : null;
        const modelIn = p.is_url || isVenice
          ? (h("input", {
              type: "text",
              value: String(p.custom_model ?? ""),
              placeholder: isVenice ? "Optional Venice model ID (default: z-ai-glm-5-3-flash)" : "Model ID (e.g. lumo-max, qwen3:8b)",
              autocomplete: "off",
              "aria-label": `${p.label} model`,
            }) as HTMLInputElement)
          : null;
        const out = h("div", { class: "small", "aria-live": "polite" });
        return h(
          "article",
          { class: `askj-prov-card${p.configured ? " configured" : ""}` },
          h(
            "div",
            { class: "askj-prov-head" },
            h("strong", {}, p.label),
            h("span", { class: `chip ${p.configured ? "rs-g" : "dim"}` }, p.configured ? "KEY SET" : "NOT SET"),
          ),
          h("div", { class: "dim small" }, p.env_var),
          h("div", { class: "askj-prov-form" }, keyIn, apiKeyIn, modelIn),
          h(
            "div",
            { class: "askj-btn-row" },
            h(
              "button",
              {
                type: "button",
                class: "primary mini",
                onclick: async () => {
                  const payload: Record<string, string> = { provider: p.id, key: keyIn.value.trim() };
                  if (apiKeyIn && apiKeyIn.value.trim()) payload.api_key = apiKeyIn.value.trim();
                  if (modelIn && modelIn.value.trim()) payload.model = modelIn.value.trim();
                  const res = await post("/api/askj/providers/key", payload);
                  const e = errorOf(res);
                  if (e) return clear(out, note(e, "bad"));
                  if (!p.is_url) keyIn.value = "";
                  if (apiKeyIn) apiKeyIn.value = "";
                  clear(out, note("Saved to .env (never displayed).", "good"));
                  void loadProviders();
                  void paintHero();
                  void chatView.refresh();
                },
              },
              p.is_url ? "Save Endpoint" : "Save Key",
            ),
            p.is_url
              ? h(
                  "button",
                  {
                    type: "button",
                    class: "mini",
                    onclick: () => {
                      keyIn.value = "https://lumo-api.proton.me/v1";
                      if (modelIn && !modelIn.value.trim()) modelIn.value = "lumo-max";
                    },
                  },
                  "Fill Proton Lumo",
                )
              : null,
            h(
              "button",
              {
                type: "button",
                class: "mini",
                onclick: async () => {
                  clear(out, note("Testing…", "info"));
                  const res = await post("/api/askj/providers/test", { provider: p.id });
                  const e = errorOf(res);
                  if (e) return clear(out, note(e, "bad"));
                  clear(out, note(res.data.detail, res.data.ok ? "good" : "bad"));
                },
              },
              "Test Connection",
            ),
            p.configured
              ? h(
                  "button",
                  {
                    type: "button",
                    class: "mini",
                    onclick: async () => {
                      clear(out, note("Syncing live models…", "info"));
                      const res = await post("/api/askj/catalog/sync", { provider: p.id });
                      const e = errorOf(res);
                      if (e) return clear(out, note(e, "bad"));
                      const list: string[] = Array.isArray(res.data?.models) ? res.data.models : [];
                      for (const id of list) {
                        const fullId = ["venice", "groq", "ollama"].includes(p.id) && !id.includes(":") ? `${p.id}:${id}` : id;
                        if (!syncedModels.some((x) => x.id === fullId)) syncedModels.push({ provider: p.id, id: fullId });
                      }
                      renderModelPicker();
                      clear(out, note(`Synced ${res.data?.count ?? list.length} live model(s).`, "good"));
                    },
                  },
                  "Sync Live Models",
                )
              : null,
            p.configured
              ? h(
                  "button",
                  {
                    type: "button",
                    class: "mini",
                    onclick: async () => {
                      const res = await post("/api/askj/providers/key", { provider: p.id, remove: true });
                      const e = errorOf(res);
                      if (e) return clear(out, note(e, "bad"));
                      void loadProviders();
                      void paintHero();
                    },
                  },
                  "Remove",
                )
              : null,
          ),
          out,
        );
      }),
    );

    const models: string[] = d.models ?? [];
    const efforts: string[] = d.efforts ?? ["low", "medium", "high"];
    const s = d.settings ?? {};
    const sel = (name: string, opts: string[], cur: string, label: string) =>
      h("label", { class: "row" }, `${label} `, h("select", { name, "aria-label": label }, ...opts.map((o) => h("option", { value: o, selected: o === cur }, `${modelName(o) || o} (${o})`))));
    const effSel = (name: string, cur: string, label: string) =>
      h("label", { class: "row" }, `${label} `, h("select", { name, "aria-label": label }, ...efforts.map((o) => h("option", { value: o, selected: o === cur }, o))));
    const form = h(
      "form",
      { class: "ticket" },
      sel("quick_model", models, s.quick_model ?? "claude-sonnet-5-5", "QUICK Chat model"),
      effSel("quick_effort", s.quick_effort ?? "medium", "QUICK effort"),
      sel("deep_model", models, s.deep_model ?? "claude-opus-5-5", "DEEP / Bots model"),
      effSel("deep_effort", s.deep_effort ?? "high", "DEEP effort"),
      sel("live_model", models, s.live_model ?? "gemini-3.5-flash-lite", "LIVE Feed / Replay model"),
      h("label", { class: "row" }, h("input", { type: "checkbox", name: "auto_fallback", checked: s.auto_fallback !== false }), " Auto-failover across configured providers on billing/auth/rate-limit errors"),
      h("label", { class: "row" }, h("input", { type: "checkbox", name: "lean_mode", checked: Boolean(s.lean_mode) }), " Lean / Tool-only mode (skip daily data pack, 8-turn window, capped output, no warmups)"),
      h("label", { class: "row" }, "Data pack size (tokens) ", h("input", { name: "pack_tokens", type: "number", min: "2000", max: "200000", step: "1000", value: String(s.pack_tokens ?? 60000) })),
      h("label", { class: "row" }, "Keep context ready (min, 0: off) ", h("input", { name: "keep_warm_minutes", type: "number", min: "0", max: "240", step: "1", value: String(s.keep_warm_minutes ?? 30) })),
      h("label", { class: "row" }, "Daily budget $ ", h("input", { name: "daily_budget", type: "number", step: "0.01", value: Number(s.daily_budget ?? 6.5).toFixed(2) })),
      h("label", { class: "row" }, "Daily limit $ ", h("input", { name: "daily_limit", type: "number", step: "0.01", value: Number(s.daily_limit ?? 25).toFixed(2) })),
      h("label", { class: "row" }, "Monthly credit $ ", h("input", { name: "monthly_credit", type: "number", step: "0.01", value: Number(s.monthly_credit ?? 200).toFixed(2) })),
      h(
        "div",
        { class: "askj-btn-row" },
        h("button", { type: "submit", class: "primary" }, "Save Routing"),
        h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: async () => {
              const configured = new Set(provs.filter((p) => p.configured).map((p) => String(p.id)));
              const picked = configured.has("gemini")
                ? { quick_model: "gemini-3.5-flash-lite", deep_model: "gemini-3-flash-preview", live_model: "gemini-3.5-flash-lite" }
                : configured.has("groq")
                  ? { quick_model: "groq:openai/gpt-oss-120b", deep_model: "groq:openai/gpt-oss-120b", live_model: "groq:openai/gpt-oss-20b" }
                  : configured.has("venice")
                    ? { quick_model: "venice:z-ai-glm-5-3-flash", deep_model: "venice:qwen-4-max", live_model: "venice:z-ai-glm-5-3-flash" }
                    : configured.has("openai")
                      ? { quick_model: "gpt-5.4-mini", deep_model: "gpt-5.4", live_model: "gpt-5.4-nano" }
                      : configured.has("ollama")
                        ? { quick_model: "ollama:qwen3:8b", deep_model: "ollama:qwen3:8b", live_model: "ollama:qwen3:8b" }
                        : { quick_model: "claude-haiku-5-5", deep_model: "claude-sonnet-5-5", live_model: "claude-haiku-5-5" };
              const res = await post("/api/setup/claude", {
                ...picked,
                quick_effort: "low",
                deep_effort: "medium",
                auto_fallback: true,
                lean_mode: true,
                pack_tokens: 4000,
                keep_warm_minutes: 0,
                daily_budget: 0.50,
                daily_limit: 1.00,
                monthly_credit: Number(s.monthly_credit ?? 200),
              });
              const err = errorOf(res);
              clear(provMsg, err ? note(err, "bad") : note("Lean / Low-Cost preset applied & saved.", "good"));
              if (!err) {
                await loadProviders();
                void paintHero();
                void chatView.refresh();
              }
            },
          },
          "Apply Lean / Low-Cost Preset",
        ),
      ),
    ) as HTMLFormElement;
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      const f = new FormData(form);
      const res = await post("/api/setup/claude", {
        quick_model: String(f.get("quick_model")),
        quick_effort: String(f.get("quick_effort")),
        deep_model: String(f.get("deep_model")),
        deep_effort: String(f.get("deep_effort")),
        live_model: String(f.get("live_model")),
        auto_fallback: f.get("auto_fallback") === "on",
        lean_mode: f.get("lean_mode") === "on",
        pack_tokens: Number(f.get("pack_tokens")),
        keep_warm_minutes: Number(f.get("keep_warm_minutes")),
        daily_budget: Number(f.get("daily_budget")),
        daily_limit: Number(f.get("daily_limit")),
        monthly_credit: Number(f.get("monthly_credit")),
      });
      const err = errorOf(res);
      clear(provMsg, err ? note(err, "bad") : note(res.data?.changed ? "Routing saved." : "Nothing changed.", "good"));
      void paintHero();
      void chatView.refresh();
    });
    clear(routingHost, form);
  };

  panes.providers.append(
    h("section", { class: "panel" }, h("h2", {}, "Model Routing & Spend Guards"), provMsg, routingHost),
    h(
      "section",
      { class: "panel" },
      h("h2", {}, "Model Picker & Pinned Favorites", hint("Search models across configured providers (including opencode.json names) and star favorites for 1-click switching in the hero chips and chat composer bar.", "model picker")),
      pickerHost,
    ),
    h(
      "section",
      { class: "panel" },
      h("h2", {}, "AI Providers (Keys stay strictly in .env)", hint("No Groq subscription needed: Anthropic + OpenAI + Gemini already cover fast live commentary, interactive chat, and deep reasoning. Keys are saved atomically with 0600 permissions and never sent back to the browser.", "AI providers")),
      provGrid,
    ),
  );

  function switchTab(next: StudioTab) {
    activeTab = next;
    saveTab(next);
    for (const [id] of TABS) {
      tabBtns[id]?.setAttribute("aria-selected", String(id === next));
      panes[id].hidden = id !== next;
    }
    if (next === "chat") void chatView.refresh();
    if (next === "lab") void loadLab();
    if (next === "bots") void loadBotList();
    if (next === "training") {
      void loadMemory();
      void loadReplays();
    }
    if (next === "providers") void loadProviders();
  }

  root.replaceChildren(
    h("div", { class: "askj-studio" }, hero, tabBar, panes.chat, panes.lab, panes.bots, panes.training, panes.providers),
  );
  void paintHero();
  switchTab(activeTab);
  // Asked in the command box of a page without AskJ.
  const asked = sessionStorage.getItem("ws.pending");
  if (!asked) return;
  sessionStorage.removeItem("ws.pending");
  const p = JSON.parse(asked);
  void (p.kind === "scan" ? chatView.scan(p.target) : chatView.ask(p.text));
}
