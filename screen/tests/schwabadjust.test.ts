import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, mount, reset, server } from "./schwabstub";

afterEach(reset);

describe("adjusted or as traded", () => {
  it("on Schwab the chart says Schwab does not state it; on IBKR it does not say so", async () => {
    server();
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    const count = () => host.querySelector(".cv-count")?.textContent ?? "";
    expect(count()).toContain("Adjustment not stated");
    v.dispose();
    const m = mount({ ...SAFE, signed_in: false });
    await m.v.show("SPY");
    expect(m.host.querySelector(".cv-count")?.textContent ?? "").not.toContain("Adjustment not stated");
    m.v.dispose();
  });
});
