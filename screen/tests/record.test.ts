import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** A made-up chart with the recorder of a real one. */
function chart(symbol: string, o: { bars?: boolean } = {}) {
  let on = false;
  let hear: (on: boolean, saved?: Promise<void>) => void = () => {};
  const said = document.createElement("span");
  const c = {
    el: document.createElement("div"),
    disposed: false,
    opts: null as any,
    shown: [] as string[],
    done: () => {},
    symbol: () => symbol,
    state: () => ({ range: "1D", size: "10s", type: "line", inds: ["vwap"], ext: true, source: "alpaca" }),
    show: async (s: string) => void ((symbol = s), c.shown.push(s)),
    dispose: () => void (c.disposed = true),
    recorder: {
      said,
      on: () => on,
      hear: (fn: typeof hear) => void (hear = fn),
      toggle: () => {
        if (o.bars === false) return void (said.textContent = "No bars to record");
        on = !on;
        if (on) return hear(true);
        hear(false, new Promise<void>((ok) => (c.done = () => ((said.innerHTML = `Saved ${symbol} 10s replay #12 — <a href="/replay?id=12">Open</a>`), ok()))));
      },
    },
  };
  return c;
}

let made: ReturnType<typeof chart>[];
let next: { bars?: boolean };
let inUse: ReturnType<typeof chart> | null;
let mod: typeof import("../src/record");
const line = document.createElement("span");
const settle = () => vi.advanceTimersByTimeAsync(10);
const put = (place: "rail" | "bar" = "rail", rest = false) => {
  const b = mod.recordButton(place, rest);
  document.body.append(b);
  return b;
};
const press = (b: HTMLElement) => (b.click(), settle());

beforeEach(async () => {
  vi.resetModules();
  vi.useFakeTimers();
  document.body.replaceChildren(line);
  line.replaceChildren();
  localStorage.clear();
  made = [];
  next = {};
  inUse = null;
  const no = async () => ({ usable: false });
  vi.doMock("../src/chart", () => ({
    getActiveChart: () => inUse,
    chartView: (opts: any) => {
      const c = chart("", next);
      c.opts = opts;
      made.push(c);
      return c;
    },
    schwabStatus: no,
    webullStatus: no,
    moomooStatus: no,
    alpacaStatus: no,
  }));
  mod = await import("../src/record");
  mod.tellRecording(mod.sayFor(line));
});
afterEach(() => {
  vi.doUnmock("../src/chart");
  vi.useRealTimers();
});

describe("the record button", () => {
  it("records the stock of the chart in use with a chart nobody sees, and one more tap saves it", async () => {
    inUse = chart("QMVR");
    document.body.append(inUse.el);
    const b = put();
    expect(b.textContent).toBe("Record");
    await press(b);
    expect(made[0].opts).toMatchObject({ unseen: true, defaultSource: "alpaca", state: { size: "10s", ext: true, inds: [] } });
    expect(made[0].shown).toEqual(["QMVR"]);
    expect(document.querySelector(".rec-host")!.getAttribute("aria-hidden")).toBe("true");
    expect([b.textContent, b.getAttribute("aria-pressed"), mod.recordingNow()]).toEqual(["QMVR", "true", "QMVR"]);
    await press(b);
    expect([b.textContent, line.textContent, made[0].disposed]).toEqual(["Record", "Saving QMVR…", false]);
    made[0].done();
    await settle();
    expect(line.textContent).toBe("Saved QMVR 10s replay #12 — Open");
    expect(line.querySelector("a")!.getAttribute("href")).toBe("/replay?id=12");
    expect([made[0].disposed, document.querySelector(".rec-host")]).toEqual([true, null]);
    await vi.advanceTimersByTimeAsync(61_000);
    expect(line.textContent).toBe("");
  });

  it("goes on over a page that is drawn anew and another stock, and the new page's button stops it", async () => {
    inUse = chart("QMVR");
    document.body.append(inUse.el);
    await press(put());
    inUse = chart("GRTW");
    document.body.replaceChildren(line, inUse.el, document.querySelector(".rec-host")!);
    const b = put("bar");
    expect([b.textContent, made[0].disposed]).toEqual(["QMVR", false]);
    await press(b);
    expect(made.length).toBe(1);
    expect(mod.recordingNow()).toBeNull();
  });

  it("with no chart on the page it takes the stock last shown on Trade, and says when there is none", async () => {
    const b = put();
    await press(b);
    expect([made.length, line.textContent]).toEqual([0, "Pick a stock first"]);
    localStorage.setItem("ws.symbol", "PLMF");
    inUse = chart("QMVR");
    await press(b);
    expect(made[0].shown).toEqual(["PLMF"]);
  });

  it("says why when there is nothing to record, and is free again", async () => {
    localStorage.setItem("ws.symbol", "PLMF");
    next = { bars: false };
    const b = put();
    await press(b);
    expect([line.textContent, b.textContent, made[0].disposed]).toEqual(["No bars to record", "Record", true]);
  });

  it("a recording that ends by itself after its hour is saved and said, and logging out saves first", async () => {
    localStorage.setItem("ws.symbol", "PLMF");
    const b = put();
    await press(b);
    made[0].recorder.toggle();
    made[0].done();
    await settle();
    expect([b.textContent, line.textContent!.slice(0, 10)]).toEqual(["Record", "Saved PLMF"]);
    await press(b);
    let out = false;
    void mod.endRecording()!.then(() => (out = true));
    await settle();
    expect(out).toBe(false);
    made[1].done();
    await settle();
    expect(out).toBe(true);
    expect(mod.endRecording()).toBeNull();
  });

  it("on Replay it shows only while it records", async () => {
    localStorage.setItem("ws.symbol", "PLMF");
    const [b, resting] = [put(), put("rail", true)];
    expect(resting.hidden).toBe(true);
    await press(b);
    expect(resting.hidden).toBe(false);
    await press(resting);
    expect([b.textContent, resting.hidden]).toEqual(["Record", true]);
  });

  it("the dot beside a stock records that stock, and only one is recorded at a time", async () => {
    inUse = chart("QMVR");
    document.body.append(inUse.el);
    const rail = put();
    rail.dispatchEvent(new Event("pointerenter"));
    expect(rail.title).toBe("Record QMVR");
    const [a, b] = [mod.recordDot("ZLTX"), mod.recordDot("QMVR")];
    // The second belongs to a chart that is off the page for now.
    document.body.append(a);
    const on = () => [a, b].map((x) => x.getAttribute("aria-pressed"));
    expect([a.title, on()]).toEqual(["Record ZLTX", ["false", "false"]]);

    await press(a);
    expect([made[0].shown, made[0].opts.state, mod.recordingNow(), rail.textContent, on()]).toEqual([["ZLTX"], undefined, "ZLTX", "ZLTX", ["true", "false"]]);
    expect(a.title).toMatch(/^Recording ZLTX since .+ Tap to stop and save\.$/);

    // Another stock's dot: the first is saved, the second runs, by the bars of the chart that shows it.
    await press(b);
    expect([made[0].recorder.on(), made[1].shown, made[1].opts.state.size, mod.recordingNow(), on()]).toEqual([false, ["QMVR"], "10s", "QMVR", ["false", "true"]]);
    made[0].done();
    await settle();
    expect([line.textContent!.slice(0, 10), mod.recordingNow()]).toEqual(["Saved ZLTX", "QMVR"]);

    // The dot follows its chart's stock; the recording does not.
    mod.recordAbout(b, "PLMF");
    expect([b.title, mod.recordingNow(), on()]).toEqual(["Record PLMF", "QMVR", ["false", "false"]]);
    mod.recordAbout(b, "QMVR");
    await press(b);
    expect([mod.recordingNow(), on()]).toEqual([null, ["false", "false"]]);
  });
});
