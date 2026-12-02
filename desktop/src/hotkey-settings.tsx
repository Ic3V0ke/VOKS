import { useEffect, useState } from "react";
import { errorText } from "./phone";
import { Group, Setting } from "./ui-kit";
import { invoke } from "./voks-api";
import type { Notice } from "./voks-settings";

const actions = [
  ["answer", "Принять входящий"],
  ["reject", "Отклонить входящий"],
  ["hangup", "Завершить разговор"],
  ["mute", "Включить или выключить микрофон"],
  ["show", "Показать VOKS"],
  ["hide", "Свернуть VOKS"],
  ["record", "Начать или остановить запись"],
] as const;
type Action = typeof actions[number][0];
type Bindings = Partial<Record<Action, { key: string; error: string | null }>>;

export function HotkeySettings({ notify }: { notify: Notice }) {
  const [bindings, setBindings] = useState<Bindings>();
  const [editing, setEditing] = useState<Action>();
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState("");
  useEffect(() => {
    let active = true;
    void invoke<Bindings>("voks_hotkeys").then(value => {
      if (active) setBindings(value);
    }).catch(error => {
      if (active) setFailure(errorText(error));
    });
    return () => { active = false; };
  }, []);

  async function save(action: Action, key: string | null) {
    setBusy(true);
    setFailure("");
    try {
      setBindings(await invoke<Bindings>("voks_hotkey_set", { action, key }));
      setEditing(undefined);
    } catch (error) {
      const message = errorText(error);
      setFailure(message);
      notify(message, true);
    } finally { setBusy(false); }
  }

  return <Group title="Горячие клавиши">
    {failure && <div className="row note red" role="alert">{failure}</div>}
    {bindings && actions.map(([action, label]) => {
      const binding = bindings[action];
      return <Setting key={action} label={label}
        sub={binding ? `${binding.key}${binding.error ? ` · ${errorText(binding.error)}` : ""}` : "Не назначено"}>
        {editing === action ? <form className="hotkey-edit" onSubmit={event => {
          event.preventDefault();
          if (draft.trim() && !busy) void save(action, draft.trim());
        }}>
          <input className="voks-input" aria-label={`Комбинация для действия «${label}»`} value={draft} autoFocus
            placeholder="Ctrl+Alt+F9" spellCheck={false} autoComplete="off" maxLength={64}
            onChange={event => setDraft(event.currentTarget.value)}
            onKeyDown={event => {
              if (event.key === "Escape" && !busy) { event.stopPropagation(); setEditing(undefined); setFailure(""); }
            }} />
          <button type="submit" className="lnk" disabled={busy || !draft.trim()}>Сохранить</button>
          <button type="button" className="lnk" disabled={busy} onClick={() => { setEditing(undefined); setFailure(""); }}>Отмена</button>
        </form> : <div className="hotkey-actions">
          <button type="button" className="lnk" disabled={busy} onClick={() => {
            setDraft(binding?.key ?? "");
            setFailure("");
            setEditing(action);
          }}>{binding ? "Изменить" : "Назначить"}</button>
          {binding && <button type="button" className="red" disabled={busy} onClick={() => { void save(action, null); }}>Снять</button>}
        </div>}
      </Setting>;
    })}
  </Group>;
}
