import { invoke } from "@tauri-apps/api/core";

type UiSound = "button" | "section" | "menu_open" | "menu_close" | "toggle_on" | "toggle_off" | "digit" | "success" | "error";

export function sound(event: UiSound) {
  if ("__TAURI_INTERNALS__" in window) {
    void invoke("voks_sound_event", { event }).catch(() => {});
  }
}

export function listenToButtons() {
  const click = (event: MouseEvent) => {
    const button = event.target instanceof Element ? event.target.closest("button") : null;
    if (!button || button.disabled || button.closest("[data-sound-silent]")) return;
    if (button.matches("[role=combobox], [role=option], .key") || button.closest("nav.nav")) return;
    if (button.getAttribute("role") === "switch") {
      sound(button.getAttribute("aria-checked") === "true" ? "toggle_off" : "toggle_on");
    } else {
      sound("button");
    }
  };
  document.addEventListener("click", click, true);
  return () => document.removeEventListener("click", click, true);
}
