import { afterEach, describe, expect, it, vi } from "vitest";
import { patternBotView } from "../src/patternbot";

describe("Post-scanner candlestick Paper Bot UI", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    document.body.innerHTML = "";
  });

  it("renders scorecard, open/closed paper trades, Webull/Alpaca Paper ticket links, and toggles ON", async () => {
    const posts: any[] = [];
    const payload = {
      config: {
        enabled: false,
        scanners: ["five_pillars", "top_gainers"],
        patterns: ["pullback_bull_flag", "hammer"],
        timeframe: "5m",
        brokers: ["wb", "alp"],
        size_dollars: 500,
        stop_mode: "pattern_low",
        stop_pct: 3,
        target_r: 2,
        max_open: 3,
        daily_loss_dollars: 200,
      },
      day_pnl: 42.5,
      open_trades: [
        {
          id: 11,
          day: "2026-12-28",
          symbol: "CRML",
          scanner: "five_pillars",
          pattern: "pullback_bull_flag",
          timeframe: "5m",
          broker_tag: "wb,alp",
          status: "open",
          shares: 140,
          entry_price: 3.5,
          stop_price: 3.4,
          target_price: 3.7,
          live_price: 3.62,
          unrealized_pnl: 16.8,
          mfe_pct: 3.4,
          mae_pct: -0.4,
          opened_at: "2026-12-28T17:20:00Z",
        },
      ],
      closed_trades: [
        {
          id: 10,
          day: "2026-12-28",
          symbol: "USAR",
          scanner: "top_gainers",
          pattern: "hammer",
          timeframe: "5m",
          broker_tag: "wb,alp",
          status: "won",
          shares: 75,
          entry_price: 6.68,
          stop_price: 6.5,
          target_price: 7.04,
          exit_price: 7.04,
          exit_reason: "TARGET",
          pnl_dollars: 27.0,
          r_multiple: 2.0,
          mfe_pct: 5.4,
          mae_pct: -0.2,
          opened_at: "2026-12-28T17:10:00Z",
          closed_at: "2026-12-28T17:25:00Z",
        },
      ],
      scorecard: {
        overall: { trades: 2, wins: 2, losses: 0, win_pct: 100, total_pnl: 42.5, avg_r: 2.0, profit_factor: 99, avg_mfe_pct: 4.5, avg_mae_pct: -0.3 },
        by_pattern: [{ key: "hammer", trades: 1, win_pct: 100, avg_r: 2.0, profit_factor: 99, avg_mfe_pct: 5.4, avg_mae_pct: -0.2, total_pnl: 27 }],
        by_scanner: [],
      },
    };

    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).includes("/api/pattern-bot/config")) {
        const body = JSON.parse(String(init.body));
        posts.push(body);
        payload.config = { ...payload.config, ...body };
        return new Response(JSON.stringify({ config: payload.config }), { status: 200 });
      }
      return new Response(JSON.stringify(payload), { status: 200 });
    });

    const host = document.createElement("div");
    document.body.append(host);
    const view = patternBotView(host);
    await new Promise((r) => setTimeout(r, 20));

    expect(host.textContent).toContain("ACCURACY SCORECARD");
    expect(host.textContent).toContain("CRML");
    expect(host.textContent).toContain("USAR");
    const links = [...host.querySelectorAll<HTMLAnchorElement>("a")].map((a) => a.getAttribute("href") ?? "");
    expect(links.some((u) => u.includes("broker=webull") && u.includes("mode=paper") && u.includes("symbol=CRML"))).toBe(true);
    expect(links.some((u) => u.includes("broker=alpaca") && u.includes("mode=paper") && u.includes("symbol=CRML"))).toBe(true);

    const toggle = host.querySelector<HTMLButtonElement>(".pb-power")!;
    expect(toggle.textContent).toBe("Paper Bot: OFF");
    toggle.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(posts).toHaveLength(1);
    expect(posts[0].enabled).toBe(true);
    expect(host.querySelector(".pb-power")?.textContent).toBe("Paper Bot: ON");

    view.stop();
  });
});
