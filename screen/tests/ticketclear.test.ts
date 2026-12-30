// @vitest-environment jsdom
import { expect, it, vi } from "vitest";
import { orderText, partly, shortRow, shortWords } from "../src/ticketclear";

const said: [string, string][] = [];
vi.mock("../src/notices", async (real) => ({ ...(await real<object>()), say: (key: string, words: string) => void said.push([key, words]) }));

it("the order column says a working order in few words, with its symbol only when that is another one", () => {
  expect(shortWords("SELL 250 ABCD, LIMIT 5.20, DAY, Alpaca paper", "ABCD")).toBe("SELL 250 at 5.20");
  expect(shortWords("SELL 250 ABCD, LIMIT 5.20, DAY, Alpaca paper", "WXYZ")).toBe("SELL 250 ABCD at 5.20");
  expect(shortWords("BUY $100.00 of ABCD, MARKET, DAY, Webull LIVE", "ABCD")).toBe("BUY $100.00 at market");
  // Words it does not know stay whole.
  expect(shortWords("Something else", "ABCD")).toBe("Something else");
});

it("an order that is not sure to be working is amber and says its state; the whole of it is in the title", () => {
  const row = (o: any) => shortRow("ap-row", { id: 7, words: "SELL 250 ABCD, LIMIT 5.20, DAY, Alpaca paper", src: "s", ...o }, "ABCD", null, []);
  expect(row({ working: true, status: "sent", state: "new" }).textContent).toBe("WorkingSELL 250 at 5.20");
  // "Working" says that nothing else is known of it: any other state is said.
  const says = (state: string) => row({ working: true, status: "sent", state }).firstChild!.textContent;
  expect(["accepted", "SUBMITTED", "working"].map(says)).toEqual(["Working", "Working", "Working"]);
  expect(["cancel asked", "accepted by Webull's gateway", "pending_new", "PENDING_CANCEL", "", "unknown: ODD"].map(says)).toEqual([
    "Cancel asked",
    "Accepted by Webull's gateway",
    "Pending new",
    "Pending cancel",
    "Sent",
    "Unknown: ODD",
  ]);
  expect(["partially_filled", "PARTIAL_FILLED"].map(says)).toEqual(["Partly filled", "Partly filled"]);
  const unsure = row({ working: true, status: "unclear", state: "" });
  expect([unsure.textContent, unsure.querySelector(".warn") !== null]).toEqual(["UnclearSELL 250 at 5.20", true]);
  expect(unsure.title).toContain("SELL 250 ABCD, LIMIT 5.20, DAY, Alpaca paper");
});

it("an order's line keeps its words and its source; only what is not sure is amber", () => {
  const el = orderText("s", "BUY 5 ABCD · ", { warn: "unclear" }, "", { warn: "" });
  expect([el.textContent, el.dataset.src, el.getAttribute("aria-label")]).toEqual(["BUY 5 ABCD · unclear", "s", "BUY 5 ABCD · unclear, from s"]);
  expect([...el.querySelectorAll(".warn")].map((x) => x.textContent)).toEqual(["unclear"]);
});

it("a read that is not whole stays in view over an order or a position, and is said once with neither", () => {
  expect(partly("Alpaca", null, true)).toBeNull();
  expect(partly("Alpaca", "orders: not read", true)!.className).toContain("warn");
  expect(said).toEqual([]);
  expect(partly("Alpaca", "orders: not read", false)).toBeNull();
  expect(said).toEqual([["ticket.alpaca-partly", "Alpaca: orders: not read"]]);
});
