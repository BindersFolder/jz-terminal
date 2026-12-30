import { h } from "./ui";
import { inMacApp } from "./keys";

// The Mac app's window draws none of the browser's own question boxes and answers Cancel for them:
// there the question stands on the page.

let cancelOpen: (() => void) | null = null;

/** Yes, or what was typed; null for Cancel. */
function onPage(words: string, was: string | null): Promise<string | null> {
  cancelOpen?.();
  return new Promise((done) => {
    const back = document.activeElement as HTMLElement | null;
    const input = was === null ? null : (h("input", { type: "text", "aria-label": words, autocomplete: "off" }) as HTMLInputElement);
    if (input) input.value = was!;
    const no = h("button", { type: "button", onclick: () => end(null) }, "Cancel");
    const yes = h("button", { type: "submit", class: /REAL MONEY/.test(words) ? "real" : "" }, input ? "OK" : "Yes");
    const form = h(
      "form",
      {
        class: "lib ask-now",
        role: "alertdialog",
        "aria-modal": "true",
        "aria-label": words,
        onsubmit: (e: Event) => {
          e.preventDefault();
          end(input ? input.value : "");
        },
      },
      h("p", {}, words),
      input,
      h("div", { class: "ask-now-btns" }, no, yes),
    );
    const wrap = h("div", { class: "lib-back ask-now-back" }, form);
    const stops = [...(input ? [input] : []), no, yes] as HTMLElement[];
    // No key pressed here reaches a hotkey behind it.
    const keys = (e: KeyboardEvent) => {
      e.stopImmediatePropagation();
      if (e.key === "Escape") {
        e.preventDefault();
        end(null);
      } else if (e.key === "Tab") {
        e.preventDefault();
        const i = stops.indexOf(document.activeElement as HTMLElement);
        stops[(i + (e.shiftKey ? stops.length - 1 : 1)) % stops.length].focus();
      }
    };
    const end = (v: string | null) => {
      if (cancelOpen !== cancel) return;
      cancelOpen = null;
      window.removeEventListener("keydown", keys, true);
      wrap.remove();
      back?.focus?.();
      done(v);
    };
    const cancel = () => end(null);
    cancelOpen = cancel;
    window.addEventListener("keydown", keys, true);
    document.body.append(wrap);
    // A stray Enter is no yes.
    (input ?? no).focus();
    input?.select();
  });
}

export const askYes = async (words: string): Promise<boolean> => (inMacApp() ? (await onPage(words, null)) !== null : confirm(words));

export const askText = async (words: string, was = ""): Promise<string | null> =>
  inMacApp() ? onPage(words, was) : typeof window.prompt === "function" ? window.prompt(words, was) : null;
