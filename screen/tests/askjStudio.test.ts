import { afterEach, describe, expect, it, vi } from "vitest";
import { PAGES, pageFor } from "../src/nav";
import { pageRail, pageTabs } from "../src/rail";
import { parseCommand } from "../src/command";
import { modelName } from "../src/claude";
import { askjPage } from "../src/pages/askj";

const settle = async (n = 10) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
  localStorage.clear();
  history.replaceState(null, "", "/");
});

describe("AskJ navigation & multi-provider model labels", () => {
  it("lists /askj in PAGES, left rail with unique icon, tab row, and command parser", () => {
    expect(PAGES.map((p) => p.path)).toContain("/askj");
    expect(pageFor("/askj").name).toBe("AskJ");
    expect(parseCommand("askj")).toEqual({ kind: "page", path: "/askj" });
    const nav = pageRail("/askj", document.createElement("button"));
    const link = nav.querySelector<HTMLAnchorElement>('a[href="/askj"]')!;
    expect(link).not.toBeNull();
    expect(link.textContent).toBe("AskJ");
    expect(link.getAttribute("aria-current")).toBe("page");
    const paths = [...nav.querySelectorAll("a svg path")].map((p) => p.getAttribute("d"));
    expect(new Set(paths).size).toBe(paths.length);
    expect(pageTabs("/askj").querySelector('[aria-current="page"]')?.textContent).toBe("AskJ");
  });

  it("formats Claude, OpenAI, Gemini, Groq, and Ollama model names cleanly", () => {
    expect(modelName("claude-sonnet-5-5")).toBe("Sonnet 5.5");
    expect(modelName("claude-fable-5-2")).toBe("Fable 5.2");
    expect(modelName("claude-opus-5")).toBe("Opus 5");
    expect(modelName("gpt-5.1")).toBe("GPT-5.1");
    expect(modelName("gpt-5-mini")).toBe("GPT-5 Mini");
    expect(modelName("gpt-5-nano")).toBe("GPT-5 Nano");
    expect(modelName("gpt-5.4-nano")).toBe("GPT-5.4 Nano");
    expect(modelName("gpt-5.4-mini")).toBe("GPT-5.4 Mini");
    expect(modelName("gpt-5.4-pro")).toBe("GPT-5.4 Pro");
    expect(modelName("gpt-6.2-sol")).toBe("GPT-6.2 Sol");
    expect(modelName("gpt-6.3-astra")).toBe("GPT-6.3 Astra");
    expect(modelName("o4-mini")).toBe("o4-mini");
    expect(modelName("gemini-3.5-flash-lite")).toBe("Gemini 3.5 Flash Lite");
    expect(modelName("gemini-3-flash-preview")).toBe("Gemini 3 Flash Preview");
    expect(modelName("groq:openai/gpt-oss-120b")).toBe("Groq GPT-OSS 120B");
    expect(modelName("ollama:qwen3:8b")).toBe("Ollama qwen3:8b");
    expect(modelName("venice:qwen-4-max")).toBe("Venice qwen-4-max");
  });
});

describe("AskJ Studio page", () => {
  const PROVIDERS = {
    providers: [
      { id: "anthropic", label: "Anthropic (Claude)", env_var: "ANTHROPIC_API_KEY", configured: true, is_url: false },
      { id: "openai", label: "OpenAI", env_var: "OPENAI_API_KEY", configured: false, is_url: false },
      { id: "gemini", label: "Google Gemini", env_var: "GEMINI_API_KEY", configured: true, is_url: false },
      { id: "groq", label: "Groq (optional)", env_var: "GROQ_API_KEY", configured: false, is_url: false },
      { id: "ollama", label: "Ollama (local)", env_var: "OLLAMA_BASE_URL", configured: false, is_url: true },
    ],
    models: ["claude-sonnet-5-5", "claude-opus-5-5", "gemini-3.5-flash-lite", "gemini-3-flash-preview", "gemini-3.1-flash-lite", "gpt-5-mini"],
    efforts: ["low", "medium", "high"],
    settings: { quick_model: "claude-sonnet-5-5", quick_effort: "medium", deep_model: "claude-opus-5-5", deep_effort: "high", live_model: "gemini-3.5-flash-lite", auto_fallback: true, lean_mode: false, pack_tokens: 60000, keep_warm_minutes: 30, daily_budget: 6.5, daily_limit: 25, monthly_credit: 200 },
  };

  it("renders persistent hero logo, 5 tabs, the replay coach, test an idea, playbook extract, and provider test", async () => {
    const calls: { url: string; body?: any }[] = [];
    let memItems: any[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
      const body = init.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ url, body });
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (url === "/api/askj/providers") return ok(PROVIDERS);
      if (url === "/api/askj/providers/key") return ok({ saved: true, provider: body.provider, configured: !body.remove });
      if (url === "/api/askj/providers/test") return ok({ ok: true, provider: body.provider, model: "gemini-3.5-flash-lite", latency_ms: 210, detail: "Connected (gemini-3.5-flash-lite) in 210 ms." });
      if (url === "/api/claude") return ok({ ready: true, spent_today: 0.42, budget: 6.5, cap: 25, messages: [], tool_calls: [], drafts: [], gears: { quick: { model: "claude-sonnet-5-5" }, deep: { model: "claude-opus-5-5" }, live: { model: "gemini-3.5-flash-lite" } } });
      if (url.startsWith("/api/askj/telemetry")) {
        return ok({
          symbol: "NVDA",
          microstructure: {
            symbol: "NVDA",
            state: "ABSORPTION",
            last: 142.5,
            micro_price: 142.512,
            spread_bps: 7.0,
            obi_1: 0.42,
            obi_5: 0.31,
            obi_10: 0.18,
            vwap: 141.0,
            dist_vwap_pct: 1.06,
            schwab_stream_connected: true,
            book_src: "Schwab Streamer (NASDAQ + NYSE Level 2)",
            top_bids: [{ price: 142.49, size: 1200, count: 3 }],
            top_asks: [{ price: 142.51, size: 800, count: 2 }],
            tape: { delta_15s: 6400, prints_per_s_15s: 14.2, cvd_trend: "rising_confirming" },
            anomalies: [{ kind: "ASK_WALL", note: "Ask wall 5000 sh @ 142.60" }],
          },
          hod_alerts: [{ symbol: "MOMO" }],
          recent_replays: [{ id: 7, symbol: "NVDA", title: "Morning break", grade: "A", bar_count: 30, tick_count: 150, execution_count: 2, started_at: "2026-12-18T14:30:00Z" }],
        });
      }
      if (url === "/api/askj/digest") return ok({ text: "NVDA tape shows rising delta with ask wall at 142.60.", model: "gemini-3.5-flash-lite", provider: "gemini", latency_ms: 280, cost_usd: 0.0004, symbol: "NVDA", state: "ABSORPTION", anomalies: [], answered: "Answered by Gemini · gemini-3.5-flash-lite (Claude didn't answer)" });
      if (url === "/api/research") return ok({ tries: [{ id: 11, ticker: "QQQM", family: "DIP-BUY", state: "passed", words: "RSI dip" }] });
      if (url === "/api/research/rule") return ok({ id: 12 });
      if (url === "/api/research/12") return ok({ try: { id: 12, ticker: "QQQM", family: "DIP-BUY", state: "draft" }, rows: [] });
      if (url === "/api/askj/memory" && init.method === "POST") {
        const it = { id: memItems.length + 1, ...body, active: body.active !== false };
        memItems.push(it);
        return ok({ item: it });
      }
      if (url === "/api/askj/memory") return ok({ items: memItems, replay_grades: { A: 3, D: 1 }, replay_count: 4, latest_report_card: { process_goal: "Wait for tape confirmation" } });
      if (url === "/api/askj/memory/extract") return ok({ proposals: [{ title: "Skip wide spreads", setup_tag: "HOD", rules: "Avoid entries >40 bps spread.", traps: "Chasing open", regime: "any" }], model: "claude-sonnet-5-5", cost_usd: 0.01 });
      if (url === "/api/setup/claude") return ok({ changed: 1 });
      return ok({});
    });

    history.replaceState(null, "", "/askj");
    const root = document.createElement("div");
    document.body.append(root);
    await askjPage(root);
    await settle();

    // Persistent hero logo always visible
    const heroImg = root.querySelector(".askj-hero-logo") as HTMLImageElement;
    expect(heroImg).not.toBeNull();
    expect(heroImg.getAttribute("src")).toBe("/askj-logo.svg");
    expect(root.textContent).toContain("AskJ Studio");
    expect(root.querySelectorAll('[role="tab"]')).toHaveLength(5);

    const clickTab = (label: string) => {
      const btn = [...root.querySelectorAll('[role="tab"]')].find((b) => b.textContent === label) as HTMLButtonElement;
      expect(btn).toBeDefined();
      btn.click();
    };

    // The old "Bot Builder"
    clickTab("Test an idea");
    expect(root.textContent).not.toContain("Bot Builder");
    await settle();
    const tplBtn = [...root.querySelectorAll(".askj-tpl-card")].find((b) => b.textContent?.includes("DIP-BUY")) as HTMLButtonElement;
    tplBtn.click();
    const translateBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Translate to Bot Rules") as HTMLButtonElement;
    translateBtn.click();
    await settle();
    expect(calls.some((c) => c.url === "/api/research/rule")).toBe(true);

    // Playbook & Training tab
    clickTab("Playbook & Training");
    await settle();
    expect(root.textContent).toContain("Wait for tape confirmation");
    // The coach for saved replays moved here from the old tab "Live Feed & L2", whose stock has a page of its own.
    expect(root.textContent).toContain("NVDA · Morning break");
    const coachBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Coach Replay") as HTMLButtonElement;
    coachBtn.click();
    await settle();
    expect(calls.find((c) => c.url === "/api/askj/digest")!.body).toEqual({ replay_id: 7 });
    expect(root.textContent).toContain("NVDA tape shows rising delta with ask wall at 142.60.");
    expect(root.querySelector(".answered")!.textContent).toBe("Answered by Gemini · gemini-3.5-flash-lite (Claude didn't answer)");
    const extractBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Extract Lessons from Replays & Report Cards") as HTMLButtonElement;
    extractBtn.click();
    await settle();
    expect(root.textContent).toContain("Skip wide spreads");
    const approveBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Approve & Save") as HTMLButtonElement;
    approveBtn.click();
    await settle();
    expect(memItems.some((m) => m.title === "Skip wide spreads")).toBe(true);

    // Providers tab
    clickTab("Providers & Models");
    await settle();
    const testBtns = [...root.querySelectorAll("button")].filter((b) => b.textContent === "Test Connection") as HTMLButtonElement[];
    testBtns[2].click(); // Gemini
    await settle();
    expect(root.textContent).toContain("Connected (gemini-3.5-flash-lite) in 210 ms.");
  });

  it("applies the Lean / Low-Cost preset and displays the LEAN hero chip", async () => {
    const calls: { url: string; body?: any }[] = [];
    let currentSettings = { ...PROVIDERS.settings };
    vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
      const body = init.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ url, body });
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (url === "/api/askj/providers") return ok({ ...PROVIDERS, settings: currentSettings });
      if (url === "/api/claude") {
        return ok({
          ready: true,
          spent_today: 0.01,
          budget: currentSettings.daily_budget,
          cap: currentSettings.daily_limit,
          lean_mode: currentSettings.lean_mode,
          messages: [],
          tool_calls: [],
          drafts: [],
          gears: {
            quick: { model: currentSettings.quick_model },
            deep: { model: currentSettings.deep_model },
            live: { model: currentSettings.live_model },
          },
        });
      }
      if (url === "/api/setup/claude") {
        currentSettings = { ...currentSettings, ...body };
        return ok({ changed: 1, settings: currentSettings });
      }
      return ok({});
    });

    history.replaceState(null, "", "/askj?tab=providers");
    const root = document.createElement("div");
    document.body.append(root);
    await askjPage(root);
    await settle();

    expect(root.querySelector(".askj-hero-chips")?.textContent).not.toContain("LEAN");

    const presetBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Apply Lean / Low-Cost Preset") as HTMLButtonElement;
    expect(presetBtn).toBeDefined();
    presetBtn.click();
    await settle();

    const saveCall = calls.find((c) => c.url === "/api/setup/claude");
    expect(saveCall?.body).toEqual({
      quick_model: "gemini-3.5-flash-lite",
      quick_effort: "low",
      deep_model: "gemini-3-flash-preview",
      deep_effort: "medium",
      live_model: "gemini-3.5-flash-lite",
      auto_fallback: true,
      lean_mode: true,
      pack_tokens: 4000,
      keep_warm_minutes: 0,
      daily_budget: 0.5,
      daily_limit: 1,
      monthly_credit: 200,
    });
    expect(root.textContent).toContain("Lean / Low-Cost preset applied & saved.");
    expect(root.querySelector(".askj-hero-chips")?.textContent).toContain("LEAN");
  });

  it("exposes inline Copilot Chat model switcher and puts Model Routing before AI Providers", async () => {
    const calls: { url: string; body?: any }[] = [];
    let currentSettings = { ...PROVIDERS.settings };
    vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
      const body = init.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ url, body });
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (url === "/api/askj/providers") return ok({ ...PROVIDERS, settings: currentSettings });
      if (url === "/api/claude") {
        return ok({
          ready: true,
          spent_today: 0.01,
          budget: currentSettings.daily_budget,
          cap: currentSettings.daily_limit,
          lean_mode: currentSettings.lean_mode,
          messages: [],
          tool_calls: [],
          drafts: [],
          gears: {
            quick: { model: currentSettings.quick_model },
            deep: { model: currentSettings.deep_model },
            live: { model: currentSettings.live_model },
          },
        });
      }
      if (url === "/api/setup/claude") {
        currentSettings = { ...currentSettings, ...body };
        return ok({ changed: 1, settings: currentSettings });
      }
      return ok({});
    });

    history.replaceState(null, "", "/askj");
    const root = document.createElement("div");
    document.body.append(root);
    await askjPage(root);
    await settle();

    const sel = root.querySelector("select.askj-model-sel") as HTMLSelectElement;
    expect(sel).not.toBeNull();
    expect(sel.hidden).toBe(false);
    expect(sel.value).toBe("claude-sonnet-5-5");

    sel.value = "gemini-3.5-flash-lite";
    sel.dispatchEvent(new Event("change"));
    await settle();

    const saveCall = calls.find((c) => c.url === "/api/setup/claude");
    expect(saveCall?.body?.quick_model).toBe("gemini-3.5-flash-lite");
    expect(root.textContent).toContain("Saved");

    const quickChip = [...root.querySelectorAll(".askj-hero-chips button")].find((b) => b.textContent?.startsWith("QUICK:")) as HTMLButtonElement;
    expect(quickChip).toBeDefined();
    quickChip.click();
    await settle();

    const pop = root.querySelector(".askj-hero-pop") as HTMLElement;
    expect(pop.hidden).toBe(false);
    const moreBtn = [...pop.querySelectorAll("button")].find((b) => b.textContent === "More settings →") as HTMLButtonElement;
    expect(moreBtn).toBeDefined();
    moreBtn.click();
    await settle();

    const provText = root.textContent ?? "";
    expect(provText.indexOf("Model Routing & Spend Guards")).toBeGreaterThan(-1);
    expect(provText.indexOf("AI Providers (Keys stay strictly in .env)")).toBeGreaterThan(-1);
    expect(provText.indexOf("Model Routing & Spend Guards")).toBeLessThan(provText.indexOf("AI Providers (Keys stay strictly in .env)"));
  });

  it("supports thread switching/creation, draft dismiss, dismissible budget warning, favorites, sync & Model Lab", async () => {
    const calls: { url: string; body?: any }[] = [];
    let threads = [
      { id: 1, title: "NVDA scalp", custom_title: false, message_count: 2, preview: "Check L2", updated_at: "2026-12-19T20:00:00Z" },
      { id: 2, title: "Gold review", custom_title: false, message_count: 1, preview: "GLDM levels", updated_at: "2026-12-19T19:00:00Z" },
    ];
    let drafts = [{ id: 9, side: "BUY", shares: 1, symbol: "NVDA", order_type: "limit", limit_price: 137.5 }];
    let favs = ["gemini-3.5-flash-lite"];
    let evalRuns: any[] = [];
    let evalBoard: any[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
      const body = init.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ url, body });
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (url === "/api/askj/providers") {
        return ok({
          ...PROVIDERS,
          favorites: favs,
          discovered_models: [
            { id: "gpt-5.4-mini", provider: "openai", label: "GPT-5.4 Mini", group: "OpenAI" },
            { id: "venice:openai-gpt-54-mini", provider: "venice", label: "Venice GPT-5.4 Mini", group: "OpenAI (via Venice)" },
          ],
        });
      }
      if (url === "/api/askj/favorites") {
        favs = body.pinned ? [...new Set([...favs, body.model])] : favs.filter((f) => f !== body.model);
        return ok({ favorites: favs });
      }
      if (url === "/api/askj/catalog/sync") {
        return ok({ provider: body.provider, count: 2, models: ["gemini-3.5-flash-lite", "gemini-3-flash-preview"] });
      }
      if (url.startsWith("/api/claude?")) return ok({ ready: true, conversation: Number(new URLSearchParams(url.split("?")[1]).get("conversation") || 1), threads, spent_today: 0.3, budget: 0.5, budget_pct: 60, cap: 1.0, cap_reached: false, messages: [{ id: 1, role: "user", text: "hi" }], tool_calls: [], drafts, gears: { quick: { model: "gemini-3.5-flash-lite" }, deep: { model: "gemini-3-flash-preview" }, live: { model: "gemini-3.5-flash-lite" } } });
      if (url === "/api/claude") return ok({ ready: true, conversation: 1, threads, spent_today: 0.3, budget: 0.5, budget_pct: 60, cap: 1.0, cap_reached: false, messages: [{ id: 1, role: "user", text: "hi" }], tool_calls: [], drafts, gears: { quick: { model: "gemini-3.5-flash-lite" }, deep: { model: "gemini-3-flash-preview" }, live: { model: "gemini-3.5-flash-lite" } } });
      if (url === "/api/claude/new") {
        threads = [{ id: 3, title: "New thread", custom_title: false, message_count: 0, preview: "", updated_at: "2026-12-19T21:00:00Z" }, ...threads];
        return ok({ conversation: 3 });
      }
      if (url === "/api/ticket/drafts/9/dismiss") {
        drafts = [];
        return ok({ dismissed: true });
      }
      if (url === "/api/askj/evals") {
        return ok({
          presets: [{ id: "live_l2", role: "live", title: "Live L2", symbol: "SPY", with_tools: false, prompt: "Read L2" }],
          runs: evalRuns,
          leaderboard: evalBoard,
        });
      }
      if (url === "/api/askj/evals/run") {
        evalRuns = [{ id: 50, role: "live", prompt_title: "Live L2", context_symbol: "SPY", model: "gemini-3.5-flash-lite", ok: true, ttft_ms: 120, latency_ms: 280, input_tokens: 180, output_tokens: 55, cost_usd: 0.0001, tool_calls_ok: 0, tool_calls_err: 0, response_text: "Tight spread.", rating: null, tags: "", notes: "" }];
        evalBoard = [{ role: "live", model: "gemini-3.5-flash-lite", runs: 1, ok_rate: 1, avg_ttft_ms: 120, avg_latency_ms: 280, avg_cost_usd: 0.0001, avg_rating: null, rated_count: 0 }];
        return ok({ batch_id: "b1", runs: evalRuns, leaderboard: evalBoard });
      }
      if (url === "/api/askj/evals/50/rate") {
        evalBoard = [{ ...evalBoard[0], avg_rating: 5, rated_count: 1 }];
        return ok({ item: { ...evalRuns[0], rating: 5 }, leaderboard: evalBoard });
      }
      if (url === "/api/setup/claude") return ok({ changed: 1 });
      return ok({});
    });

    history.replaceState(null, "", "/askj");
    const root = document.createElement("div");
    document.body.append(root);
    await askjPage(root);
    await settle();

    // Thread sidebar + soft budget dismiss + draft dismiss
    expect(root.querySelectorAll(".askj-thread-item")).toHaveLength(2);
    expect(root.querySelector(".cbudget-warn")).not.toBeNull();
    (root.querySelector(".cbudget-x") as HTMLButtonElement).click();
    expect(root.querySelector(".cbudget-warn")).toBeNull();
    (root.querySelector(".draft-dismiss") as HTMLButtonElement).click();
    await settle();
    expect(calls.some((c) => c.url === "/api/ticket/drafts/9/dismiss")).toBe(true);
    expect(root.querySelector(".drafts")).toBeNull();

    (root.querySelector(".askj-new-thread") as HTMLButtonElement).click();
    await settle();
    expect(calls.some((c) => c.url === "/api/claude/new")).toBe(true);
    expect(root.querySelectorAll(".askj-thread-item")).toHaveLength(3);

    // Model Lab bake-off -> rate -> promote
    const labTab = [...root.querySelectorAll('[role="tab"]')].find((b) => b.textContent === "Model Lab") as HTMLButtonElement;
    labTab.click();
    await settle();
    ([...root.querySelectorAll("button")].find((b) => b.textContent === "Run Bake-Off") as HTMLButtonElement).click();
    await settle();
    expect(root.textContent).toContain("Tight spread.");
    const rateSel = root.querySelector('select[aria-label="Rating for run 50"]') as HTMLSelectElement;
    rateSel.value = "5";
    ([...root.querySelectorAll(".askj-lab-card button")].find((b) => b.textContent === "Save") as HTMLButtonElement).click();
    await settle();
    expect(calls.some((c) => c.url === "/api/askj/evals/50/rate" && c.body?.rating === 5)).toBe(true);
    ([...root.querySelectorAll(".askj-lab-table button")].find((b) => b.textContent === "→ LIVE") as HTMLButtonElement).click();
    await settle();
    expect(calls.some((c) => c.url === "/api/setup/claude" && c.body?.live_model === "gemini-3.5-flash-lite")).toBe(true);

    // Providers: pin favorite + sync live models
    const provTab = [...root.querySelectorAll('[role="tab"]')].find((b) => b.textContent === "Providers & Models") as HTMLButtonElement;
    provTab.click();
    await settle();
    const pinBtn = root.querySelector('button[aria-label="Pin venice:openai-gpt-54-mini"]') as HTMLButtonElement;
    expect(pinBtn).not.toBeNull();
    pinBtn.click();
    await settle();
    expect(calls.some((c) => c.url === "/api/askj/favorites" && c.body?.model === "venice:openai-gpt-54-mini" && c.body?.pinned === true)).toBe(true);
    const syncBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Sync Live Models") as HTMLButtonElement;
    syncBtn.click();
    await settle();
    expect(calls.some((c) => c.url === "/api/askj/catalog/sync")).toBe(true);
  });

  it("fills Proton Lumo preset and saves URL, API key, and custom model on the custom endpoint card", async () => {
    const calls: { url: string; body?: any }[] = [];
    vi.stubGlobal("fetch", async (url: string, init: RequestInit = {}) => {
      const body = init.body ? JSON.parse(String(init.body)) : undefined;
      calls.push({ url, body });
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (url === "/api/askj/providers") return ok(PROVIDERS);
      if (url === "/api/askj/providers/key") return ok({ saved: true, provider: body.provider, configured: true });
      if (url === "/api/claude") {
        return ok({
          ready: true,
          spent_today: 0,
          budget: 6.5,
          cap: 25,
          messages: [],
          tool_calls: [],
          drafts: [],
          gears: { quick: { model: "claude-sonnet-5-5" }, deep: { model: "claude-opus-5-5" }, live: { model: "gemini-3.5-flash-lite" } },
        });
      }
      return ok({});
    });

    history.replaceState(null, "", "/askj?tab=providers");
    const root = document.createElement("div");
    document.body.append(root);
    await askjPage(root);
    await settle();

    const fillBtn = [...root.querySelectorAll("button")].find((b) => b.textContent === "Fill Proton Lumo") as HTMLButtonElement;
    expect(fillBtn).toBeDefined();
    fillBtn.click();

    const card = fillBtn.closest(".askj-prov-card")!;
    const apiKeyIn = card.querySelector('input[type="password"]') as HTMLInputElement;
    apiKeyIn.value = "lumo-test-key";

    const saveBtn = [...card.querySelectorAll("button")].find((b) => b.textContent === "Save Endpoint") as HTMLButtonElement;
    saveBtn.click();
    await settle();

    const keyCall = calls.find((c) => c.url === "/api/askj/providers/key");
    expect(keyCall?.body).toEqual({
      provider: "ollama",
      key: "https://lumo-api.proton.me/v1",
      api_key: "lumo-test-key",
      model: "lumo-max",
    });
  });
});
