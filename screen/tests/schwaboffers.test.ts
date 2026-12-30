import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, SAFE, fakeTimers, mount, reset, server } from "./schwabstub";

afterEach(reset);

describe("what Schwab offers", () => {
  it("a probe that lands while the chart is open opens its ranges within a minute", async () => {
    fakeTimers();
    let st = SAFE;
    server({ status: () => st });
    const { v, host } = mount(SAFE);
    await v.show("SPY");
    await vi.advanceTimersByTimeAsync(50);
    const range = (r: string) => [...host.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === r) as HTMLButtonElement;
    expect(range("1D").disabled).toBe(true);
    st = PROBED;
    await vi.advanceTimersByTimeAsync(61_000);
    expect(range("1D").disabled).toBe(false);
    v.dispose();
  });
});
