import { describe, expect, it } from "vitest";
import { splitSources, citedText, sourcesBox, siteOf } from "../src/sources";

const answer = "Weak today. Bitcoin is near $59,000[1]. ETFs saw outflows[1][2].\n\nSources:\n1. Bitcoin pares losses — https://www.yahoo.com/btc\n2. Bitcoin falls below $60,000 — https://www.msn.com/x";

describe("ASKJ's sources", () => {
  it("cites inline as small numbered links and hides the list behind SOURCES n", () => {
    const { body, sources } = splitSources(answer);
    expect(body).toBe("Weak today. Bitcoin is near $59,000[1]. ETFs saw outflows[1][2].");
    expect(sources.map((s) => [s.n, s.title, s.site])).toEqual([
      [1, "Bitcoin pares losses", "yahoo.com"],
      [2, "Bitcoin falls below $60,000", "msn.com"],
    ]);
    const p = document.createElement("p");
    p.append(...citedText(body, sources));
    const sups = p.querySelectorAll("sup.cite");
    expect(sups).toHaveLength(2);
    expect(sups[1].textContent).toBe("1,2");
    const a = sups[0].querySelector("a")!;
    expect(a.getAttribute("href")).toBe("https://www.yahoo.com/btc");
    expect(a.getAttribute("target")).toBe("_blank");
    expect(a.getAttribute("rel")).toContain("noopener");
    expect(p.textContent).not.toContain("[1]");
    const box = sourcesBox(sources)!;
    const btn = box.querySelector("button")!;
    const list = box.querySelector("ol")!;
    expect(btn.textContent).toBe("SOURCES 2");
    expect(list.hidden).toBe(true);
    btn.click();
    expect(list.hidden).toBe(false);
    expect(btn.textContent).toBe("HIDE SOURCES");
    const li = list.querySelectorAll("li")[0];
    expect(li.textContent).toBe("1 Bitcoin pares losses yahoo.com");
    expect(li.querySelector("a")!.getAttribute("target")).toBe("_blank");
    btn.click();
    expect(btn.textContent).toBe("SOURCES 2");
  });

  it("folds an older answer's plain Sources block, and makes no link that is not http", () => {
    const old = "Gold is flat.\n\n**Sources:**\n- Reuters: Gold steadies (https://www.reuters.com/gold)\n- [Kitco gold](https://kitco.com/a)\n- Bad one javascript:alert(1) http://ok.example/p";
    const { body, sources } = splitSources(old);
    expect(body).toBe("Gold is flat.");
    expect(sources.map((s) => [s.n, s.title, s.site])).toEqual([
      [1, "Reuters: Gold steadies", "reuters.com"],
      [2, "Kitco gold", "kitco.com"],
      [3, "Bad one javascript:alert 1", "ok.example"],
    ]);
    const box = sourcesBox(splitSources("x\nSources:\n1. Evil — javascript:alert(1)").sources)!;
    expect(box.querySelector("a")).toBeNull();
  });

  const mixed =
    "Bigdata.com says gold is firm [3]; the filing adds more [5]; the web says it slipped[6].\n\nSources:\n3. Bigdata.com: Gold outlook, Nov 27\n5. Filing — https://sec.example/f\n6. Gold slips — https://w.example/1\n\nMore live prices at https://kitco.example/live if you want them.";

  it("points each number at its own source in a mixed answer and keeps the closing words out of the fold", () => {
    const { body, sources } = splitSources(mixed);
    expect(sources.map((s) => [s.n, s.title, s.url])).toEqual([
      [3, "Bigdata.com: Gold outlook, Nov 27", ""],
      [5, "Filing", "https://sec.example/f"],
      [6, "Gold slips", "https://w.example/1"],
    ]);
    expect(body).toBe(
      "Bigdata.com says gold is firm [3]; the filing adds more [5]; the web says it slipped[6].\n\nMore live prices at https://kitco.example/live if you want them.",
    );
    const p = document.createElement("p");
    p.append(...citedText(body, sources));
    const sups = [...p.querySelectorAll("sup.cite")];
    expect(sups.map((s) => s.textContent)).toEqual(["3", "5", "6"]);
    expect(sups[0].querySelector("a")).toBeNull();
    expect(sups[1].querySelector("a")!.getAttribute("href")).toBe("https://sec.example/f");
    expect(sups[2].querySelector("a")!.getAttribute("href")).toBe("https://w.example/1");
    expect(sourcesBox(sources)!.querySelector("button")!.textContent).toBe("SOURCES 3");
  });

  it("links a number two lines share to neither", () => {
    const { body, sources } = splitSources("Up [1].\n\nSources:\n1. One — https://a.example/1\n1. Two — https://b.example/2");
    const p = document.createElement("p");
    p.append(...citedText(body, sources));
    expect(p.querySelector("sup.cite")!.textContent).toBe("1");
    expect(p.querySelector("a")).toBeNull();
  });

  it("shows a link to the terminal itself as text", () => {
    const own = [
      `https://${location.hostname}/ticket?symbol=GLD`,
      "https://terminal.example.ts.net/ticket?symbol=GLD",
      "http://localhost:8770/watches?symbol=GLD",
      "http://127.0.0.1:8770/",
      "http://127.1/",
      "http://[::1]:8770/",
      "https://TERMINAL.example.ts.net./limits",
    ];
    const text = `See [1].\n\nSources:\n${own.map((u, i) => `${i + 1}. Here — ${u}`).join("\n")}\n${own.length + 1}. Fed — https://www.federalreserve.gov/x`;
    const { sources } = splitSources(text);
    const box = sourcesBox(sources)!;
    const links = [...box.querySelectorAll("a")].map((a) => a.getAttribute("href"));
    expect(links).toEqual(["https://www.federalreserve.gov/x"]);
    expect(box.querySelectorAll("li")).toHaveLength(own.length + 1);
  });

  it("leaves an answer whole when its last block is not only sources, or [n] has no source", () => {
    const t = "Sources: x\nmore words";
    expect(splitSources(t)).toEqual({ body: t, sources: [] });
    const p = document.createElement("p");
    p.append(...citedText("an array a[1] here", []));
    expect(p.textContent).toBe("an array a[1] here");
    expect(p.querySelector("sup")).toBeNull();
    const live = document.createElement("p");
    live.append(...citedText("being written[^1]", [], true));
    expect(live.querySelector("sup")?.textContent).toBe("1");
  });

  it("names the site by its real host", () => {
    expect(siteOf("https://www.u.today/x")).toBe("u.today");
    expect(siteOf("nope")).toBe("");
    expect(siteOf("https://federalreserve.gov@other.example:8443/x")).toBe("other.example");
    expect(siteOf("https://WWW.Yahoo.com./a")).toBe("yahoo.com");
    expect(siteOf("https://[::1]:8770/limits")).toBe("::1");
  });
});

describe("an ASKJ reply in the panel", () => {
  it("shows its words with numbered links and the list folded", async () => {
    const { msgEl } = await import("../src/claude");
    const el = msgEl({ role: "assistant", text: answer, status: "done", gear: "quick", model: "claude-sonnet-5-5", cost_usd: 0.04, web_searches: 3 });
    expect(el.querySelector(".ctext")!.textContent).toBe("Weak today. Bitcoin is near $59,0001. ETFs saw outflows1,2.");
    expect(el.querySelector("button.srcbtn")!.textContent).toBe("SOURCES 2");
    expect((el.querySelector("ol.srcs") as HTMLElement).hidden).toBe(true);
    expect(el.textContent).not.toContain("https://");
  });

  it("a closing note written as a bullet after a blank line stays in the answer, not in SOURCES", () => {
    const { body, sources } = splitSources("Gold is firm [1].\n\nSources:\n- Gold outlook — https://a.example/1\n- Second look\n\n- This is not advice.");
    expect(sources.map((s) => s.title)).toEqual(["Gold outlook", "Second look"]);
    expect(body).toBe("Gold is firm [1].\n\n- This is not advice.");
    const two = splitSources("x [2]\n\nSources:\n1. A — https://a.example/1\n\n2. B — https://b.example/2");
    expect(two.sources).toHaveLength(2);
  });
});
