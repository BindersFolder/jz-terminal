import { afterEach, describe, expect, it, vi } from "vitest";
import { leftOrders, leftWords, sendingOrder } from "../src/leftorder";
import { ticket } from "../src/pages/ticket";

const flush = async () => {
  for (let i = 0; i < 4; i++) await new Promise((r) => setTimeout(r, 0));
};

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  history.replaceState(null, "", "/");
  sessionStorage.clear();
});

describe("an order being sent when the page was left", () => {
  it("the next page says it in full until dismissed; an answer that came in time leaves nothing", () => {
    const done = sendingOrder("BUY 3 GLDM LIMIT 31.80");
    const line = leftOrders() as HTMLElement;
    expect(line.firstElementChild?.textContent).toBe("An order was being sent when the page was left: BUY 3 GLDM LIMIT 31.80. Look at Orders.");
    expect(line.textContent).not.toMatch(/Sent:|Not sent|filled/);
    done();
    expect(leftOrders()?.firstElementChild?.textContent).toBe(leftWords("BUY 3 GLDM LIMIT 31.80"));
    document.body.append(line);
    (line.querySelector("button") as HTMLButtonElement).click();
    expect(line.isConnected).toBe(false);
    expect(leftOrders()).toBeNull();
    sendingOrder("SELL 2 SPY MARKET ON OPEN")();
    expect(leftOrders()).toBeNull();
  });

  it("the ticket's Send writes the order's words before its request leaves and clears them on its answer", async () => {
    let answer: () => void = () => {};
    const later = new Promise<void>((r) => (answer = r));
    let kept: string | null = "not read";
    vi.stubGlobal("fetch", async (path: string) => {
      if (path === "/api/ticket/send") {
        kept = sessionStorage.getItem("ticket.sending");
        await later;
      }
      const body =
        path === "/api/ticket/preview"
          ? { passed: true, value: 95.4, est_price: 31.8, price_src: "p", est_cost: 1, est_cost_src: "c", broker: { commission: 1, initial_margin_change: 0, src: "b" }, notices: [], book: { cash: 5000, held: 0, src: "b" }, mode: "paper" }
          : path === "/api/ticket/send"
            ? { sent: true, order_ref: "me-20261202-GLDM-BUY", status: "PreSubmitted" }
            : { drafts: [] };
      return new Response(JSON.stringify(body), { status: 200 });
    });
    history.replaceState(null, "", "/ticket?symbol=GLDM&shares=3");
    const root = document.createElement("div");
    document.body.append(root);
    ticket(root);
    await flush();
    const form = root.querySelector("form.ticket") as HTMLFormElement;
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    await flush();
    ([...root.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement).click();
    await flush();
    expect(kept).toBe('["BUY 3 GLDM MARKET ON OPEN"]');
    answer();
    await flush();
    expect(sessionStorage.getItem("ticket.sending")).toBeNull();
    expect(leftOrders()).toBeNull();
  });

  it("every page of the terminal, a window's too, shows the line first", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const main = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/main.ts`, "utf8") as string;
    expect(main).toContain("clear(app, row, moneySlot, leftOrders(), main)");
    expect(main).toContain("clear(app, rail, topBar(tabs, moneySlot, chipsSlot), leftOrders(), ticker, main, keyStrip(tape.el))");
  });
});
