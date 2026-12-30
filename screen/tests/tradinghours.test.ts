import { describe, expect, it } from "vitest";
import { detectInstrumentKind, instrumentHoursStatus, tradingHoursBadge } from "../src/tradinghours";

describe("tradinghours per-instrument detection and hours", () => {
  it("detects stock, crypto, future, and option symbols accurately", () => {
    expect(detectInstrumentKind("AAPL")).toBe("stock");
    expect(detectInstrumentKind("BTC/USD")).toBe("crypto");
    expect(detectInstrumentKind("SOL-USD")).toBe("crypto");
    expect(detectInstrumentKind("BTCUSD")).toBe("crypto");
    expect(detectInstrumentKind("/ES")).toBe("future");
    expect(detectInstrumentKind("ESH26")).toBe("future");
    expect(detectInstrumentKind("NVDA261218C00150000")).toBe("option");
    expect(detectInstrumentKind("SPY", "crypto")).toBe("crypto");
  });

  it("reports US equity pre-market, regular, after-hours, overnight, weekend, holiday, and early close states", () => {
    // Wed Dec 16, 2026 (EST = UTC-5)
    const pre = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 16, 12, 0, 0)) }); // 07:00 ET
    expect(pre.state).toBe("pre");
    expect(pre.operational).toBe(true);
    expect(pre.badge).toBe("◐ PRE-MKT");

    const open = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 16, 16, 0, 0)) }); // 11:00 ET
    expect(open.state).toBe("open");
    expect(open.operational).toBe(true);
    expect(open.badge).toBe("● OPEN");

    const post = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 16, 22, 30, 0)) }); // 17:30 ET
    expect(post.state).toBe("post");
    expect(post.operational).toBe(true);
    expect(post.badge).toBe("◐ AFTER-HRS");

    const sunPause = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 21, 1, 30, 0)) }); // Sun Dec 20 20:30 ET
    expect(sunPause.state).toBe("maint");
    expect(sunPause.operational).toBe(false);
    expect(sunPause.badge).toBe("○ PAUSE");
    expect(sunPause.hours).toContain("21:00");

    const wedPause = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 17, 1, 30, 0)) }); // Wed Dec 16 20:30 ET
    expect(wedPause.state).toBe("maint");
    expect(wedPause.operational).toBe(false);
    expect(wedPause.badge).toBe("○ PAUSE");

    const nightOpen = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 17, 2, 5, 0)) }); // Dec 16 21:05 ET
    expect(nightOpen.state).toBe("overnight");
    expect(nightOpen.operational).toBe(true);
    expect(nightOpen.badge).toBe("☾ OVERNIGHT");
    expect(nightOpen.hours).toContain("21:00–04:00 ET");

    const night = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 17, 3, 0, 0)) }); // Dec 16 22:00 ET
    expect(night.state).toBe("overnight");
    expect(night.operational).toBe(true);
    expect(night.badge).toBe("☾ OVERNIGHT");

    const sat = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 19, 16, 0, 0)) }); // Sat 11:00 ET
    expect(sat.state).toBe("closed");
    expect(sat.operational).toBe(false);

    const xmas = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 25, 16, 0, 0)) }); // Christmas Day
    expect(xmas.state).toBe("closed");
    expect(xmas.operational).toBe(false);

    const earlyClosePost = instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2026, 11, 24, 18, 15, 0)) }); // Dec 24 13:15 ET
    expect(earlyClosePost.state).toBe("post");
    expect(earlyClosePost.hours).toContain("13:00");

    // 2028: Independence Day is a holiday and the day before it closes at 13:00.
    expect(instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2028, 6, 4, 15, 0, 0)) }).state).toBe("closed");
    expect(instrumentHoursStatus("NVDA", { now: new Date(Date.UTC(2028, 6, 3, 17, 15, 0)) }).state).toBe("post");
  });

  it("handles 24/7 crypto, Globex futures maintenance/weekend, and regular-only options", () => {
    const xmasCrypto = instrumentHoursStatus("BTC/USD", { now: new Date(Date.UTC(2026, 11, 25, 16, 0, 0)) });
    expect(xmasCrypto.state).toBe("open");
    expect(xmasCrypto.operational).toBe(true);
    expect(xmasCrypto.badge).toBe("● OPEN 24/7");

    const futMaint = instrumentHoursStatus("/ES", { now: new Date(Date.UTC(2026, 11, 16, 22, 15, 0)) }); // Wed 17:15 ET
    expect(futMaint.state).toBe("maint");
    expect(futMaint.operational).toBe(false);
    expect(futMaint.badge).toBe("○ MAINT");

    const futOpen = instrumentHoursStatus("/ES", { now: new Date(Date.UTC(2026, 11, 16, 16, 0, 0)) });
    expect(futOpen.state).toBe("open");
    expect(futOpen.operational).toBe(true);

    const futWknd = instrumentHoursStatus("/ES", { now: new Date(Date.UTC(2026, 11, 19, 16, 0, 0)) });
    expect(futWknd.state).toBe("closed");

    const optPre = instrumentHoursStatus("NVDA261218C00150000", { now: new Date(Date.UTC(2026, 11, 16, 12, 0, 0)) });
    expect(optPre.state).toBe("closed");
    expect(optPre.operational).toBe(false);

    const optReg = instrumentHoursStatus("NVDA261218C00150000", { now: new Date(Date.UTC(2026, 11, 16, 16, 0, 0)) });
    expect(optReg.state).toBe("open");
    expect(optReg.operational).toBe(true);
  });

  it("renders, updates, and disposes tradingHoursBadge cleanly", () => {
    const badge = tradingHoursBadge(() => "AAPL", { compact: true });
    expect(badge.el.className).toContain("mkt-badge");
    badge.update("BTC/USD");
    expect(badge.el.textContent).toContain("● OPEN 24/7");
    expect(badge.el.textContent).toContain("24/7");
    badge.dispose();
  });
});
