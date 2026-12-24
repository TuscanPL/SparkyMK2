// The optional custom theme (src-tauri/src/theme.rs): CSS laid over the colours in
// styles.css, kept up to date while the app runs. See docs/themes.md.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/** Sent on `window` after the theme changes, for anything that draws with the colours itself. */
export const THEME_CHANGED = "sparkymk2-theme-changed";

function apply(css: string | null) {
  let el = document.getElementById("user-theme");
  if (css == null) {
    el?.remove();
  } else {
    if (!el) {
      el = document.createElement("style");
      el.id = "user-theme";
    }
    el.textContent = css;
    // Last in <head>, so it wins over the built-in styles even after the dev server adds some.
    document.head.appendChild(el);
  }
  window.dispatchEvent(new Event(THEME_CHANGED));
}

/** Load the custom theme, if there is one, and follow its changes. */
export async function startUserTheme() {
  await listen<string | null>("user-theme", (e) => apply(e.payload));
  apply(await invoke<string | null>("user_theme"));
}
