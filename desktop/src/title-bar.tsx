import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState } from "react";
import { IconButton } from "./ui-kit";
import { isNative } from "./voks-api";

function WindowControls({ onError }: { onError: (error: unknown) => void }) {
  const [window] = useState(getCurrentWindow);
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    let active = true;
    const refresh = () => {
      void window.isMaximized().then(value => {
        if (active) setMaximized(value);
      }).catch(() => {});
    };
    const listener = window.onResized(refresh);
    refresh();
    return () => {
      active = false;
      void listener.then(unlisten => unlisten()).catch(() => {});
    };
  }, [window]);

  return <div className="window-controls" role="group" aria-label="Управление окном">
    <IconButton icon="window-minimize" label="Свернуть окно" className="caption-button"
      onClick={() => { void window.minimize().catch(onError); }} />
    <IconButton icon={maximized ? "window-restore" : "window-maximize"}
      label={maximized ? "Восстановить размер окна" : "Развернуть окно"} className="caption-button"
      onClick={() => { void window.toggleMaximize().catch(onError); }} />
    <IconButton icon="close" label="Закрыть окно" className="caption-button caption-close"
      onClick={() => { void window.close().catch(onError); }} />
  </div>;
}

export function TitleBar({ phoneModel, onError }: { phoneModel?: string; onError: (error: unknown) => void }) {
  return <header className={`brand${isNative ? " desktop-titlebar" : ""}`}>
    <div className="brand-drag" data-tauri-drag-region={isNative ? "deep" : undefined}>
      <span className="brandmark"><img src="/voks.svg" alt="" draggable={false} /></span><b>VOKS</b>
      <span className="brand-sub">Телефон</span>
      <span className="brand-right">{phoneModel || "VOKS Desktop"}</span>
    </div>
    {isNative && <WindowControls onError={onError} />}
  </header>;
}
