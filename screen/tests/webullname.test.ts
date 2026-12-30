import { describe, expect, it } from "vitest";
import { webullName } from "../src/webullname";

describe("a Webull account's name", () => {
  const view = { accounts: [{ account_id: "WBMARGIN0002", account_type: "MARGIN", label: "MARGIN · …0002" }, { account_id: "WBCASH0001", account_type: "CASH" }] };
  // A line may break after "…": a word joiner there keeps the digits with it.
  it("keeps its dots and digits on one line, in its label and in its id", () => {
    expect(webullName(view, "WBMARGIN0002")).toBe("MARGIN · …\u20600002 (…\u20600002)");
    expect(webullName(view, "WBCASH0001")).toBe("CASH (…\u20600001)");
    expect(webullName(null, "WBCASH0001")).toBe("…\u20600001");
    expect(webullName(view, "")).toBe("");
  });
});
