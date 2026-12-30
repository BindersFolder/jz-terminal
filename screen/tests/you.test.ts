import { describe, expect, it } from "vitest";
import { nameless } from "../src/you";

describe("stored words that name the user", () => {
  it("are shown as you", () => {
    const row = { by: "Jeszie (screen)", src: "table a, row 1 (set by Jeszie (screen) at 9:31)", n: 3, none: null, list: [{ what: "log in live (Jeszie, on the screen)" }] };
    expect(nameless(row)).toEqual({ by: "You", src: "table a, row 1 (set by you at 9:31)", n: 3, none: null, list: [{ what: "log in live (you, on the screen)" }] });
    expect(nameless("paper: con id 7: 3 of Jeszie's own")).toBe("paper: con id 7: 3 of your own");
    expect(nameless("set by the program from Jeszie's answer of Dec 2")).toBe("set by the program from your answer of Dec 2");
    expect(nameless("did not fill, by Jeszie (screen)'s word")).toBe("did not fill, by your word");
    expect(nameless("Jeszie answered NO")).toBe("you answered NO");
    expect(nameless("by Jeszie on the screen")).toBe("by you on the screen");
  });

  it("leave a compared key and the user's own text alone", () => {
    expect(nameless({ author: "jeszie", note: "Jeszie likes gaps" })).toEqual({ author: "jeszie", note: "Jeszie likes gaps" });
  });
});
