import { getCurrentWindow } from "@tauri-apps/api/window";
import { createRoot } from "react-dom/client";
import { isNative } from "./voks-api";

const incoming = isNative && getCurrentWindow().label === "incoming";
const root = createRoot(document.getElementById("root")!);
if (incoming) {
  void import("./incoming").then(({ default: IncomingWindow }) => root.render(<IncomingWindow />));
} else {
  void import("./voks-app").then(({ default: VoksApp }) => root.render(<VoksApp />));
}
