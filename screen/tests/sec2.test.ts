import { describe, expect, it } from "vitest";
import { exhibitBody, filingBody } from "../src/news";

function mount(els: HTMLElement[]): HTMLElement {
  const root = document.createElement("div");
  root.append(...els);
  return root;
}

describe("The reader: an SEC filing's details", () => {
  it("shows a Form 4 as a table of every row, its footnotes, and never markup", () => {
    const root = mount(
      filingBody(
        {
          kind: "insider",
          line: "NVDA insider: Jane Doe (CFO) SOLD 10,000 shares at $141.20 = $1,412,000; holds 85,300 shares of Common Stock after",
          table: {
            issuer: "Example Chips Corp",
            symbol: "NVDA",
            plan: "no",
            owners: [{ name: "<img src=x onerror=alert(1)>", role: "CFO" }],
            rows: [
              { table: "shares", date: "2026-11-25", what: "sold (S)", side: "disposed", code_text: "Open market or private sale", shares: "10,000", price: "$141.20", total: "$1,412,000", after: "85,300", direct: "direct", notes: ["F1"] },
              { table: "options and other derivatives", security: "Stock Option", date: "2026-11-20", what: "option exercised or converted (M)", shares: "2,000", price: "not given", total: "not given", after: "0", direct: "direct", notes: [] },
            ],
            footnotes: [{ id: "F1", text: "<b>weighted</b> average" }],
          },
          docs: [{ seq: 1, type: "4", name: "form4.xml", press: false, reads: false, link: "https://www.sec.gov/Archives/edgar/data/1/000000000126000001/form4.xml" }],
        },
        () => {},
      ),
    );
    const cells = [...root.querySelectorAll("table.nform4 tbody tr")].map((r) => [...r.querySelectorAll("td")].map((c) => c.textContent));
    expect(cells[0]).toEqual(["2026-11-25", "sold (S), disposed [F1]", "10,000", "$141.20", "$1,412,000", "85,300", "direct"]);
    expect(cells[1][1]).toBe("option exercised or converted (M) · Stock Option");
    expect(cells[1][3]).toBe("not given");
    expect(root.querySelector("img")).toBeNull();
    expect(root.querySelector("b")).toBeNull();
    expect(root.textContent).toContain("[F1] <b>weighted</b> average");
    expect(root.querySelector(".nfiling-line")?.textContent).toContain("SOLD 10,000 shares");
  });

  it("says how many people and footnotes of a Form 4 it shows", () => {
    const root = mount(
      filingBody(
        {
          kind: "insider",
          table: {
            owners: [{ name: "X", role: "director" }],
            owners_cut: "30 people filed it, the first 20 shown",
            rows: [],
            footnotes: [{ id: "F1", text: "n" }],
            footnotes_cut: "150 footnotes, the first 100 shown: the rest are in the filing at sec.gov.",
          },
          docs: [],
        },
        () => {},
      ),
    );
    expect(root.textContent).toContain("X (director) (30 people filed it, the first 20 shown)");
    expect(root.textContent).toContain("150 footnotes, the first 100 shown: the rest are in the filing at sec.gov.");
  });

  it("says how many lines of a long Form 4 it shows", () => {
    const row = { table: "shares", date: "2026-11-25", what: "sold (S)", shares: "1", price: "$1.00", total: "$1", after: "1", direct: "direct", notes: [] };
    const root = mount(
      filingBody(
        {
          kind: "insider",
          table: { owners: [], rows: Array(100).fill(row), cut_words: "200 transactions, the first 100 shown: the rest are in the filing at sec.gov." },
          docs: [],
        },
        () => {},
      ),
    );
    expect(root.querySelectorAll("table.nform4 tbody tr").length).toBe(100);
    expect(root.textContent).toContain("200 transactions, the first 100 shown: the rest are in the filing at sec.gov.");
  });

  it("lists an 8-K's items, then its documents: an exhibit 99 reads on a click, a pdf opens at sec.gov", () => {
    const asked: number[] = [];
    const root = mount(
      filingBody(
        {
          kind: "event",
          items: ["Item 2.02, results of operations (earnings)"],
          docs: [
            { seq: 1, type: "8-K", name: "aapl-20261202.htm", press: false, reads: false, link: "https://www.sec.gov/Archives/edgar/data/320193/000032019326000130/aapl-20261202.htm" },
            { seq: 2, type: "EX-99.1", name: "ex991.htm", press: true, reads: true, link: "https://www.sec.gov/Archives/edgar/data/320193/000032019326000130/ex991.htm" },
            { seq: 3, type: "EX-99.2", name: "slides.pdf", press: true, reads: false, link: "https://www.sec.gov/Archives/edgar/data/320193/000032019326000130/slides.pdf" },
          ],
        },
        (seq) => asked.push(seq),
      ),
    );
    expect([...root.querySelectorAll("ul.nitems li")].map((l) => l.textContent)).toEqual(["Item 2.02, results of operations (earnings)"]);
    const lines = [...root.querySelectorAll("ul.ndocs > li")];
    expect(lines).toHaveLength(3);
    expect(lines[0].querySelector("button")).toBeNull();
    (lines[1].querySelector("button") as HTMLButtonElement).click();
    expect(asked).toEqual([2]);
    const a = lines[2].querySelector("a") as HTMLAnchorElement;
    expect(a.textContent).toBe("Open");
    expect(a.target).toBe("_blank");
  });

  it("puts an exhibit's text in as text under its label, and says when it was cut", () => {
    const root = mount(
      exhibitBody({
        label: "the company's own press release, from the SEC filing",
        text: "<script>alert(1)</script> record quarter",
        cut: "cut: open it at sec.gov",
        link: "https://www.sec.gov/Archives/edgar/data/320193/000032019326000130/ex991.htm",
      }),
    );
    expect(root.textContent).toContain("the company's own press release, from the SEC filing:");
    expect(root.querySelector("script")).toBeNull();
    expect(root.querySelector(".nstory")?.textContent).toBe("<script>alert(1)</script> record quarter");
    expect(root.textContent).toContain("cut: open it at sec.gov");
    const unread = mount(exhibitBody({ unread: "This exhibit is not text (a pdf or an image): open it at sec.gov." }));
    expect(unread.textContent).toContain("not text");
  });

  it("says why nothing was read, with the line kept", () => {
    const root = mount(filingBody({ kind: "holder", unread: "No numbers read (filed before structured data (Dec 18, 2024)): see the filing.", docs: [] }, () => {}));
    expect(root.textContent).toContain("see the filing");
  });
});
