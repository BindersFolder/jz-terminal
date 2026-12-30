// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { REGISTRY, projectWorkspaceBudget, validateActivePanelsBudget, type ActivePanelSpec, type ServerBudget } from "../src/layouts";

describe("Desk data budget accounting and shared Schwab quote overlap", () => {
  it("does not double-count global schwab:quote-batch:0 against serverBudget.schwab.quote_used", () => {
    const watch: ActivePanelSpec = { areaId: "a1", panel: "watchlist", state: { list: 1 } };
    const chart: ActivePanelSpec = { areaId: "a2", panel: "chart", state: { symbol: "XLY", range: "1D", size: "1m" } };
    const srv: ServerBudget = {
      schwab: { signed_in: true, used: 40, quote_used: 40, panel_ceiling: 75 },
      ibkr: { used: 0, panel_ceiling: 30 },
    };
    const ctx = { schwabSignedIn: true, chartSource: "schwab" as const, watchSource: "schwab_ibkr" as const };
    // Previously serverUsed (40) + newKeyCost (43) = 83 > 75 triggered a false pause on Desk.
    expect(validateActivePanelsBudget([watch], [watch, chart], ctx, srv)).toBeNull();

    // If bars + other REST calls already consumed 33/min on top of 40 quote reads (73 total), adding +3 goes past the share (76/75).
    const nearCeilingSrv: ServerBudget = {
      schwab: { signed_in: true, used: 73, quote_used: 40, panel_ceiling: 75 },
      ibkr: { used: 0, panel_ceiling: 30 },
    };
    const refused = validateActivePanelsBudget([watch], [watch, chart], ctx, nearCeilingSrv);
    // The server paces Schwab itself: no panel is refused for it.
    expect(refused).toBeNull();
  });

  it("charges 0 Schwab reads when Moomoo or Webull is the active chart and watchlist source", () => {
    const watch: ActivePanelSpec = { areaId: "a1", panel: "watchlist", state: { list: 1 } };
    const chart: ActivePanelSpec = { areaId: "a2", panel: "chart", state: { symbol: "ONDS", range: "1D", size: "1m" } };
    const fullSchwabSrv: ServerBudget = {
      schwab: { signed_in: true, used: 75, quote_used: 40, panel_ceiling: 75 },
      ibkr: { used: 0, panel_ceiling: 30 },
      webull: { configured: true, http_used: 0, panel_ceiling: 150 },
    };

    expect(REGISTRY.chart.cost(chart.state, { schwabSignedIn: true, chartSource: "moomoo" })).toEqual([]);
    expect(REGISTRY.watchlist.cost(watch.state, { schwabSignedIn: true, watchSource: "moomoo" })).toEqual([]);
    expect(validateActivePanelsBudget([], [watch, chart], { schwabSignedIn: true, chartSource: "moomoo", watchSource: "moomoo" }, fullSchwabSrv)).toBeNull();

    const wbCosts = REGISTRY.chart.cost(chart.state, { schwabSignedIn: true, chartSource: "webull" });
    expect(wbCosts.every((c) => c.broker === "webull")).toBe(true);
    expect(validateActivePanelsBudget([], [watch, chart], { schwabSignedIn: true, chartSource: "webull", watchSource: "webull" }, fullSchwabSrv)).toBeNull();

    const projected = projectWorkspaceBudget([watch, chart], { schwabSignedIn: true, chartSource: "moomoo", watchSource: "moomoo" }, fullSchwabSrv, false);
    expect(projected.schwab.projected).toBe(0);
    expect(projected.schwab.items).toHaveLength(0);
  });
});
