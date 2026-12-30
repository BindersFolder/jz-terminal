import { post, errorOf } from "../api";
import { h, clear } from "../ui";
import { LINK_COLOR } from "../windows";
import {
  ALWAYS_SHOWN,
  BODY_MAX,
  BUILT_IN_NAMES,
  BUILT_INS,
  DESC_MAX,
  HOME,
  LAYOUTS_MAX,
  REGISTRY,
  activeTabOf,
  codePoints,
  counts,
  isBuiltIn,
  marksOf,
  nameProblem,
  orderedNames,
  parseLayoutJson,
  placeUnder,
  plainText,
  type LayoutDoc,
  type Marks,
  type Saved,
} from "../layouts";

export const BOX_BUSY = "An order box is open: close it first.";

export interface LayoutHost {
  control: HTMLElement;
  said: HTMLElement;
  current(): { name: string; dirty: boolean; builtIn: boolean; resized: boolean };
  list(): { saved: Saved[]; marks: Marks | null; ok: boolean };
  boxOpen(): boolean;
  use(name: string): Promise<string | null>;
  docOf(name: string): LayoutDoc | null;
  snapshot(): LayoutDoc;
  savedAs(name: string, posted: LayoutDoc | null): Promise<void>;
  renamed(from: string, to: string): Promise<void>;
  deleted(name: string): Promise<string | void>;
  reset(): Promise<void>;
  reread(): Promise<boolean>;
  setMarks(m: Marks): void;
  addPanel?: () => void;
  extras?: HTMLElement;
}

const enc = encodeURIComponent;
const btn = (words: string, onclick: () => void, attrs: Record<string, unknown> = {}) => h("button", { type: "button", class: "mini", onclick, ...attrs }, words) as HTMLButtonElement;

function asker(label: string, start: string, max: number, ok: (v: string) => void, cancel: () => void): HTMLElement {
  const input = h("input", { "aria-label": label, maxlength: String(max), autocomplete: "off", spellcheck: "false" }) as HTMLInputElement;
  input.value = start;
  const form = h("form", { class: "ws-ask" }, h("span", { class: "label" }, label), input, h("button", { type: "submit", class: "mini" }, "OK"), btn("✕", cancel, { "aria-label": "Cancel" }));
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    ok(input.value.trim());
  });
  input.addEventListener("keydown", (e) => e.key === "Escape" && cancel());
  queueMicrotask(() => input.focus());
  return form;
}

async function saveLayout(name: string, body: LayoutDoc): Promise<string | null> {
  const r = await post("/api/layouts", { name, body });
  return errorOf(r);
}

export function miniature(d: LayoutDoc): HTMLElement {
  const track = (t: string) => (t.endsWith("px") ? `${(Number.parseFloat(t) / 300).toFixed(3)}fr` : t);
  const el = h("div", { class: "lib-mini", role: "img", "aria-label": `${counts(d).panels} panels` });
  el.style.gridTemplateColumns = d.cols.map(track).join(" ");
  el.style.gridTemplateRows = d.rows.map(track).join(" ");
  for (const a of d.areas) {
    const tab = activeTabOf(a);
    const extra = a.tabs.length > 1 ? ` +${a.tabs.length - 1}` : "";
    const box = h("div", { class: `lib-box lk-${tab.link}`, "data-panel": tab.panel }, `${REGISTRY[tab.panel].name}${extra}`);
    box.style.gridArea = `${a.row} / ${a.col} / span ${a.rowSpan} / span ${a.colSpan}`;
    if (tab.link !== "desk" && tab.link !== "none") box.style.borderColor = LINK_COLOR[tab.link];
    el.append(box);
  }
  return el;
}

export function layoutControl(host: LayoutHost) {
  const nameEl = h("span", { class: "ws-lname" });
  const pickBtn = btn("Pick", () => pickMenu());
  pickBtn.setAttribute("aria-haspopup", "menu");
  const saveBtn = btn("Save", () => void save());
  const saveAsBtn = btn("Save as", () => saveAs());
  const renameBtn = btn("Rename", () => rename());
  const deleteBtn = btn("Delete", () => del());
  const resetBtn = btn("Reset", () => void host.reset().then(() => tell("Back to the layout as last saved.")));
  const addPanelBtn = host.addPanel ? btn("+ Add panel", () => host.addPanel!(), { class: "mini ws-add-btn" }) : null;
  const ctl = host.control;
  clear(ctl, nameEl, pickBtn, saveBtn, saveAsBtn, renameBtn, deleteBtn, resetBtn, addPanelBtn, host.extras ?? null);
  let menu: HTMLElement | null = null;
  let libEl: HTMLElement | null = null;

  const tell = (...parts: (Node | string)[]) => clear(libEl ? libSay : host.said, ...parts);
  const closeMenu = () => {
    menu?.remove();
    menu = null;
  };
  const onDoc = (e: Event) => {
    if (menu && !menu.contains(e.target as Node) && e.target !== pickBtn) closeMenu();
  };
  document.addEventListener("click", onDoc);

  function paint() {
    const c = host.current();
    clear(nameEl, c.name, c.dirty ? h("span", { class: "ws-dot", title: "Changed, not saved" }, " •") : "");
    nameEl.title = c.dirty ? `${c.name}: changed, not saved` : c.name;
    saveBtn.title = c.builtIn ? "A built-in layout is not saved over: Save as" : "";
    renameBtn.disabled = c.builtIn;
    deleteBtn.disabled = c.builtIn;
    resetBtn.disabled = !c.dirty && !c.resized;
    if (libEl) drawLib();
  }

  function own(n: string): Saved | undefined {
    return host.list().saved.find((s) => s.name.toLowerCase() === n.toLowerCase());
  }

  const fixedName = (n: string) => isBuiltIn(n) && !own(n);

  function freeName(n: string, but?: string): string | null {
    const p = nameProblem(n);
    if (p) return p;
    if (own(n) && n.toLowerCase() !== but?.toLowerCase()) return `A layout named ${n} is kept already: pick another name.`;
    return null;
  }

  async function open(n: string) {
    const c = host.current();
    const go = async () => {
      const why = await host.use(n);
      tell(why ?? "");
    };
    if (c.dirty && n.toLowerCase() !== c.name.toLowerCase()) {
      tell(`${c.name} has changes not saved. `, btn(`Open ${n}`, () => void go()), btn("Keep", () => tell("")));
      return;
    }
    await go();
  }

  function pickMenu() {
    if (menu) return closeMenu();
    if (host.boxOpen()) return tell(BOX_BUSY);
    const { saved, marks, ok } = host.list();
    const c = host.current();
    menu = h(
      "div",
      { class: "wp-pop ws-pick", role: "menu" },
      ok ? null : h("p", { class: "note warn small" }, "Saved layouts could not be read."),
      ...orderedNames(saved, marks, true, c.name).map((r) =>
        h(
          "button",
          {
            type: "button",
            class: "mini",
            role: "menuitem",
            "aria-current": r.name.toLowerCase() === c.name.toLowerCase() ? "true" : null,
            onclick: () => {
              closeMenu();
              void open(r.name);
            },
          },
          r.starred ? "★ " : "",
          r.name,
        ),
      ),
      h(
        "button",
        {
          type: "button",
          class: "mini",
          role: "menuitem",
          onclick: () => {
            closeMenu();
            library();
          },
        },
        "All layouts…",
      ),
    );
    menu.addEventListener("keydown", (e) => e.key === "Escape" && closeMenu());
    pickBtn.after(menu);
    placeUnder(menu, pickBtn);
  }

  async function save() {
    const c = host.current();
    if (c.builtIn) return tell(`${c.name} is built in and is not saved over: use Save as.`);
    const body = host.snapshot();
    const err = await saveLayout(c.name, body);
    if (err) return tell(err);
    await host.savedAs(c.name, body);
    tell(`Saved ${c.name}.`);
  }

  function saveAs() {
    const c = host.current();
    tell(
      asker("Save as", "", 30, async (n) => {
        const no = freeName(n);
        if (no) return tell(no);
        if (host.list().saved.length >= LAYOUTS_MAX) return tell(`${LAYOUTS_MAX} layouts are kept already: delete one first.`);
        const body = host.snapshot();
        if (c.builtIn) delete body.description;
        const err = await saveLayout(n, body);
        if (err) return tell(err);
        await host.savedAs(n, body);
        tell(`Saved as ${n}.`);
      }, () => tell("")),
    );
  }

  function renameOf(n: string, after: () => void = () => {}) {
    if (fixedName(n)) return tell(`${n} is built in and cannot be renamed.`);
    tell(
      asker(`Rename ${n}`, n, 30, async (to) => {
        const no = freeName(to, n);
        if (no) return tell(no);
        const r = await post(`/api/layouts/${enc(n)}/rename`, { to });
        const err = errorOf(r);
        if (err) return tell(err);
        await host.renamed(n, to);
        tell(`Renamed ${n} to ${to}.`);
        after();
      }, () => tell("")),
    );
  }
  const rename = () => renameOf(host.current().name);

  function deleteOf(n: string) {
    if (fixedName(n)) return tell(`${n} is built in and cannot be deleted.`);
    if (host.boxOpen()) return tell(BOX_BUSY);
    tell(
      `Delete ${n}? `,
      btn("Delete", async () => {
        if (host.boxOpen()) return tell(BOX_BUSY);
        const r = await post(`/api/layouts/${enc(n)}/delete`, {});
        const err = errorOf(r);
        if (err) return tell(err);
        const more = await host.deleted(n);
        tell(`Deleted ${n}.${more ? ` ${more}` : ""}`);
      }),
      btn("Keep", () => tell("")),
    );
  }
  const del = () => deleteOf(host.current().name);

  let sel = HOME;
  const libSay = h("p", { class: "lib-say", role: "status", "aria-live": "polite" });
  const sayLib = (...parts: (Node | string)[]) => clear(libSay, ...parts);

  function library() {
    if (host.boxOpen()) return tell(BOX_BUSY);
    if (libEl) return;
    sel = host.current().name;
    libEl = h("div", { class: "lib-back" });
    libEl.addEventListener("keydown", (e) => {
      if (e.key === "Escape") closeLib();
    });
    document.body.append(libEl);
    void host.reread().then(() => libEl && drawLib());
    drawLib();
    queueMicrotask(() => (libEl?.querySelector(".lib-row.sel .lib-name") as HTMLElement | null)?.focus());
  }

  function closeLib() {
    libEl?.remove();
    libEl = null;
  }

  async function setMarks(m: Marks) {
    if (!host.list().ok) return sayLib("Stars and checkmarks could not be read: nothing is changed until they can be.");
    const known = [...BUILT_IN_NAMES, ...host.list().saved.map((s) => s.name)].map((x) => x.toLowerCase());
    const keep = (l: string[]) => [...new Set(l.filter((x) => known.includes(x.toLowerCase())))];
    const next = { starred: keep(m.starred), hidden: keep(m.hidden).filter((x) => !ALWAYS_SHOWN.some((n) => n.toLowerCase() === x.toLowerCase())) };
    const r = await post("/api/layout-marks", next);
    const err = errorOf(r);
    if (err) return sayLib(err);
    host.setMarks(marksOf(r.data?.marks) ?? next);
  }

  function rowsOf() {
    const { saved, marks } = host.list();
    return orderedNames(saved, marks, false, host.current().name);
  }

  function drawLib() {
    if (!libEl) return;
    const { saved, marks, ok } = host.list();
    const rows = rowsOf();
    if (!rows.some((r) => r.name === sel)) sel = rows[0].name;
    const m = marks ?? { starred: [], hidden: [] };
    const current = host.current().name;
    const row = (r: (typeof rows)[number]) => {
      const star = btn(r.starred ? "★" : "☆", () => void setMarks({ starred: r.starred ? m.starred.filter((x) => x.toLowerCase() !== r.name.toLowerCase()) : [...m.starred, r.name], hidden: m.hidden }), {
        "aria-pressed": String(r.starred),
        "aria-label": `Star ${r.name}`,
        class: "mini lib-star",
      });
      const fixed = ALWAYS_SHOWN.includes(r.name) || r.name.toLowerCase() === current.toLowerCase();
      const check = btn(r.shown ? "✓" : "·", () => void setMarks({ starred: m.starred, hidden: r.shown ? [...m.hidden, r.name] : m.hidden.filter((x) => x.toLowerCase() !== r.name.toLowerCase()) }), {
        "aria-pressed": String(r.shown),
        "aria-label": `Show ${r.name} in Pick`,
        class: "mini lib-check",
        disabled: fixed || !ok,
        title: fixed ? "Always shown" : "",
      });
      const nm = h("button", { type: "button", class: "link lib-name", onclick: () => ((sel = r.name), drawLib()), ondblclick: () => void use(r.name) }, r.name);
      return h("li", { class: `lib-row${r.name === sel ? " sel" : ""}`, "aria-selected": String(r.name === sel), role: "option" }, star, check, nm);
    };
    const list = h(
      "ul",
      { class: "lib-list", role: "listbox", "aria-label": "Layouts" },
      h("li", { class: "lib-group" }, "BUILT-IN"),
      ...rows.filter((r) => r.builtIn).map(row),
      h("li", { class: "lib-group" }, "MINE"),
      ...(saved.length ? rows.filter((r) => !r.builtIn).map(row) : [h("li", { class: "dim small" }, "None saved yet.")]),
    );
    list.addEventListener("keydown", (e) => {
      const i = rows.findIndex((r) => r.name === sel);
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        sel = rows[Math.max(0, Math.min(rows.length - 1, i + (e.key === "ArrowDown" ? 1 : -1)))].name;
        drawLib();
        (libEl?.querySelector(".lib-row.sel .lib-name") as HTMLElement | null)?.focus();
      } else if (e.key === "Enter" && !(e.target as HTMLElement).matches("button.lib-star, button.lib-check")) {
        e.preventDefault();
        void use(sel);
      }
    });
    const builtIn = fixedName(sel);
    const d = host.docOf(sel);
    const mine = own(sel);
    const desc = builtIn ? (BUILT_INS[BUILT_IN_NAMES.find((b) => b.toLowerCase() === sel.toLowerCase())!].description ?? "") : (mine?.description ?? "");
    const ct = d ? counts(d) : null;
    const right = h(
      "div",
      { class: "lib-detail" },
      h("h3", { class: "lib-title" }, sel, builtIn ? h("span", { class: "dim" }, " · built in") : ""),
      d ? miniature(d) : h("p", { class: "note warn" }, `Could not be read: ${mine?.why ?? "unknown"}`),
      h("p", { class: "lib-desc" }, desc || h("span", { class: "dim" }, "No description.")),
      ct ? h("p", { class: "dim small lib-counts" }, `${ct.panels} panels · ${ct.charts} chart${ct.charts === 1 ? "" : "s"}`) : null,
      h(
        "div",
        { class: "lib-actions" },
        btn("Use layout", () => void use(sel), { disabled: !d }),
        btn("Save as copy", () => copy(sel), { disabled: !d }),
        builtIn ? null : btn("Rename", () => renameOf(sel, () => drawLib())),
        builtIn ? null : btn("Describe", () => describe(sel)),
        builtIn ? null : btn("Delete", () => deleteOf(sel)),
        btn("Export", () => exportOf(sel), { disabled: !d }),
        btn("Import", () => importFile()),
        btn("Reset list", () => void setMarks({ starred: [], hidden: [] })),
      ),
    );
    const box = h(
      "div",
      { class: "lib", role: "dialog", "aria-modal": "true", "aria-label": "All layouts" },
      h("div", { class: "lib-head" }, h("h2", {}, "LAYOUTS"), btn("✕", closeLib, { "aria-label": "Close" })),
      ok ? null : h("p", { class: "note warn small" }, "Stars and checkmarks could not be read: every layout is shown, none starred."),
      h("div", { class: "lib-body" }, list, right),
      libSay,
    );
    clear(libEl, box);
  }

  async function use(n: string) {
    const c = host.current();
    if (c.dirty && n.toLowerCase() !== c.name.toLowerCase()) {
      sayLib(`${c.name} has changes not saved. `, btn(`Open ${n}`, async () => {
        const why = await host.use(n);
        if (why) return sayLib(why);
        closeLib();
      }), btn("Keep", () => sayLib("")));
      return;
    }
    const why = await host.use(n);
    if (why) return sayLib(why);
    closeLib();
  }

  function copy(n: string) {
    const d = host.docOf(n);
    if (!d) return;
    tell(
      asker(`Copy ${n} as`, "", 30, async (to) => {
        const no = freeName(to);
        if (no) return tell(no);
        if (host.list().saved.length >= LAYOUTS_MAX) return tell(`${LAYOUTS_MAX} layouts are kept already: delete one first.`);
        const body = JSON.parse(JSON.stringify(d)) as LayoutDoc;
        if (fixedName(n)) delete body.description;
        const err = await saveLayout(to, body);
        if (err) return tell(err);
        await host.savedAs(to, null);
        sel = to;
        tell(`Saved a copy as ${to}.`);
        drawLib();
      }, () => tell("")),
    );
  }

  function describe(n: string) {
    const s = own(n);
    if (!s?.doc) return;
    tell(
      asker(`Describe ${n}`, s.description, DESC_MAX * 2, async (words) => {
        if (!plainText(words)) return tell("A description is one line of plain text.");
        if (codePoints(words) > DESC_MAX) return tell(`A description is at most ${DESC_MAX} characters.`);
        const body = JSON.parse(JSON.stringify(s.doc)) as LayoutDoc;
        if (words) body.description = words;
        else delete body.description;
        const err = await saveLayout(s.name, body);
        if (err) return tell(err);
        await host.savedAs(s.name, null);
        tell(`Described ${s.name}.`);
        drawLib();
      }, () => tell("")),
    );
  }

  function exportOf(n: string) {
    const d = host.docOf(n);
    if (!d) return;
    const file = JSON.stringify({ name: n, ...d }, null, 2);
    const a = h("a", { download: `${n.replace(/[^A-Za-z0-9-]+/g, "-")}.json` }) as HTMLAnchorElement;
    const url = URL.createObjectURL(new Blob([file], { type: "application/json" }));
    a.href = url;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    sayLib(`Exported ${n}.`);
  }

  function importFile() {
    const input = h("input", { type: "file", accept: ".json,application/json", hidden: true }) as HTMLInputElement;
    input.addEventListener("change", async () => {
      const f = input.files?.[0];
      input.remove();
      if (!f) return;
      if (f.size > BODY_MAX * 4) return sayLib(`Not imported: it is over ${BODY_MAX / 1024} KB.`);
      try {
        await importText(await f.text());
      } catch {
        sayLib("Not imported: the file could not be read.");
      }
    });
    document.body.append(input);
    input.click();
  }

  async function importText(text: string) {
    let read: ReturnType<typeof parseLayoutJson>;
    try {
      read = parseLayoutJson(text);
    } catch {
      return sayLib("Not imported: the file could not be read.");
    }
    if (!read.ok) return sayLib(`Not imported: ${read.why}.`);
    if (host.list().saved.length >= LAYOUTS_MAX) return sayLib(`Not imported: ${LAYOUTS_MAX} layouts are kept already. Delete one first.`);
    const given = typeof read.givenName === "string" ? read.givenName : "";
    const put = async (n: string) => {
      const err = await saveLayout(n, read.doc);
      if (err) return sayLib(`Not imported: ${err}`);
      await host.savedAs(n, null);
      sel = n;
      tell(`Imported as ${n}.`);
      drawLib();
    };
    const no = freeName(given);
    if (!no) return put(given);
    tell(
      `The file's name "${given.slice(0, 60)}" cannot be used. ${no} `,
      asker("Import as", "", 30, async (n) => {
        const why = freeName(n);
        if (why) return tell(why);
        await put(n);
      }, () => tell("")),
    );
  }

  return {
    paint,
    library,
    importText,
    stop: () => {
      if (typeof document !== "undefined") document.removeEventListener("click", onDoc);
      closeMenu();
      closeLib();
    },
  };
}
