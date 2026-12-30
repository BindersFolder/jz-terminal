import { afterEach, describe, expect, it, vi } from "vitest";
import { cssPathOf, describeElement, mountDevPin } from "../src/devpin";

describe("Point & Tell corner pin tool", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    document.body.innerHTML = "";
  });

  it("describes widgets cleanly and captures element + note via POST /api/dev/pins", async () => {
    const posted: any[] = [];
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).includes("/api/dev/pins")) {
        const body = JSON.parse(String(init.body));
        posted.push(body);
        return new Response(
          JSON.stringify({
            pin: {
              id: 7,
              created_at: "2026-12-29T03:00:00Z",
              ...body,
              resolved: false,
            },
          }),
          { status: 200 },
        );
      }
      return new Response(JSON.stringify({ pins: [] }), { status: 200 });
    });

    const card = document.createElement("section");
    card.className = "wpanel area-chart";
    const strip = document.createElement("div");
    strip.className = "wp-strip";
    const h2 = document.createElement("h2");
    h2.textContent = "CHART · SNTI";
    strip.append(h2);
    const btn = document.createElement("button");
    btn.textContent = "Preview";
    card.append(strip, btn);
    document.body.append(card);

    expect(describeElement(btn)).toBe("CHART · SNTI · button: Preview");
    expect(cssPathOf(strip)).toContain("wp-strip");

    const host = document.createElement("div");
    document.body.append(host);
    const pin = mountDevPin(host);
    await new Promise((r) => setTimeout(r, 15));

    // Enter point & click mode and click the target button
    const fab = host.querySelector<HTMLButtonElement>(".devpin-fab")!;
    fab.click();
    // Simulate elementFromPoint returning our button
    (document as any).elementFromPoint = () => btn;
    btn.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, clientX: 20, clientY: 20 }));

    const ta = host.querySelector<HTMLTextAreaElement>(".devpin-ta");
    expect(ta).not.toBeNull();
    ta!.value = "Top title bar is clipped here";
    const saveBtn = [...host.querySelectorAll("button")].find((b) => b.textContent === "Save Pin")!;
    saveBtn.click();
    await new Promise((r) => setTimeout(r, 20));

    expect(posted).toHaveLength(1);
    expect(posted[0].note).toBe("Top title bar is clipped here");
    expect(posted[0].element_label).toBe("CHART · SNTI · button: Preview");
    expect(host.querySelector(".devpin-count")?.textContent).toBe("1");

    pin.unmount();
  });
});
