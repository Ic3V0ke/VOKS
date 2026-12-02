import { useEffect, useState } from "react";
import type { CSSProperties } from "react";
import { errorText, states } from "./phone";
import type { Call, Command } from "./phone";
import { LiquidSelect } from "./liquid-select";
import { Av, cleanNumber, duration, I, IconButton, Keypad, Setting } from "./ui-kit";
import type { Person } from "./ui-kit";
import { changeSettings, invoke, useVoks } from "./voks-api";
import type { Profile } from "./voks-api";
import { personFor, Sheet } from "./voks-content";
import { AudioSettings } from "./voks-settings";
import type { Notice } from "./voks-settings";

type Store = ReturnType<typeof useVoks>;
export type Perform = (command: Command) => Promise<boolean>;

export function ringingCall(data: Store) {
  return data.phone.agent?.calls.find(call => call.state === "RINGING" && call.canControl);
}

export function caller(call: Call, profile: Profile) {
  const pinned = profile.pins.filter(pin => pin.contactId !== null && cleanNumber(pin.number) === cleanNumber(call.phoneNumber ?? ""));
  const ids = new Set(pinned.map(pin => pin.contactId));
  const contact = ids.size === 1 && pinned[0].contactId !== null
    ? { id: pinned[0].contactId, numbers: [pinned[0].number] } : undefined;
  return personFor(call.phoneNumber ?? "", call.contactName || (call.hiddenNumber ? "Скрытый номер" : null), profile, contact);
}

function useTick(active: boolean) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!active) return;
    let timer: ReturnType<typeof setInterval> | undefined;
    function sync() {
      clearInterval(timer);
      if (!document.hidden) {
        setNow(Date.now());
        timer = setInterval(() => setNow(Date.now()), 1000);
      }
    }
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", sync); };
  }, [active]);
  return now;
}

export function CallScreen({
  call, person, data, perform, notify, minimized, setMinimized, exiting, recovering, reduced, busy,
}: {
  call: Call; person: Person; data: Store; perform: Perform; notify: Notice; minimized: boolean;
  setMinimized: (value: boolean) => void; exiting: boolean; recovering: boolean; reduced: boolean; busy: boolean;
}) {
  const [sheet, setSheet] = useState<"audio" | "dtmf" | null>(null);
  const [dtmf, setDtmf] = useState("");
  const [recordingPending, setRecordingPending] = useState(false);
  const { phone, profile, recording, settings } = data;
  const audio = phone.audio?.callId === call.callId ? phone.audio : null;
  const connected = call.state === "ACTIVE" || call.state === "HOLDING";
  const active = connected && !recovering && !exiting;
  const rec = recording.callId === call.callId && recording.phase === "recording";
  const now = useTick((connected && !!call.connectedAt) || rec);
  const elapsed = call.connectedAt && connected ? duration((now - call.connectedAt) / 1000) : "";
  const muted = audio?.muted ?? call.muted;
  const canMute = active && audio?.phase === "RUNNING";
  const allowRecord = call.state === "ACTIVE" && audio?.phase === "RUNNING" && !!profile.recordingFolder && !recovering;
  const route = audio?.phase === "RUNNING" ? "Звук на компьютере" :
    audio?.phase === "CONNECTING" ? "Подключаем звук…" : "Звук на телефоне";
  const routeError = audio?.phase === "ERROR" ? audio.error : null;
  const recError = recording.callId === call.callId && recording.phase === "error" ? recording.error : null;
  const report = (error: unknown) => notify(errorText(error), true);
  const act = (type: string, extra?: Partial<Command>) => perform({ type, callId: call.callId, ...extra });
  const mute = () => { void act("AUDIO_SET_MUTE", { muted: !muted }); };
  const hang = () => { void act("CALL_HANGUP"); };
  const callStatus = exiting ? "Вызов завершён" : recovering ? "Восстанавливаем связь…" : states[call.state];
  const ringing = phone.agent?.calls.find(item => item.state === "RINGING" && item.callId !== call.callId);
  const dialing = ["CONNECTING", "DIALING"].includes(call.state) && !exiting;

  useEffect(() => { if (!active || minimized) setSheet(null); }, [active, minimized]);
  useEffect(() => {
    if (!minimized) return;
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape" && event.altKey) setMinimized(false);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [minimized, setMinimized]);

  async function toggleRecording() {
    if (recordingPending) return;
    setRecordingPending(true);
    try { await invoke(rec ? "voks_record_stop" : "voks_record_start", { callId: call.callId }); }
    catch (error) { report(error); }
    finally { setRecordingPending(false); }
  }
  const recStatus = rec ? <span className="rp" aria-label="Идёт запись">
    <i /> REC {recording.startedAt ? duration((now - recording.startedAt) / 1000) : ""}
  </span> : null;

  function control(icon: string, text: string, run: () => void, pressed = false, disabled = false, style = "") {
    return <div className="cbw"><button type="button" className={`cb ${pressed ? "a " : ""}${style}`}
      onClick={run} aria-label={text} aria-pressed={pressed} disabled={disabled}><I name={icon} /></button><small>{text}</small></div>;
  }

  if (minimized && !exiting) return <div className="mini-call glass">
    <button className="mini-expand" aria-label="Развернуть звонок" onClick={() => setMinimized(false)}>
      <Av person={person} size={29} /><span className="mini-name">{person.name}</span><span className="mini-time">{elapsed || callStatus}</span>
    </button>
    {recStatus}
    <button className="mini-mute" aria-label="Микрофон мини-звонка" aria-pressed={muted}
      disabled={!canMute || busy} onClick={mute}><I name={muted ? "mute" : "mic"} /></button>
    <IconButton icon="phone" label="Завершить мини-звонок" className="mini-end" disabled={recovering || busy || !call.canControl} onClick={hang} />
  </div>;

  const input = data.endpoints.inputs.find(item => item.id === settings?.inputId)?.name
    ?? (settings?.inputId ? "Микрофон недоступен" : "Микрофон по умолчанию");
  const output = data.endpoints.outputs.find(item => item.id === settings?.outputId)?.name
    ?? (settings?.outputId ? "Наушники недоступны" : "Наушники по умолчанию");

  return <>
    <div className={`call${exiting ? " out" : ""}`}
      style={{ "--t": "45%", "--r": "43%", "--b": "40%", "--l": "43%" } as CSSProperties}>
      <div className="cbg" style={{ background: person.avatar ? `url("${person.avatar}") center/cover`
        : `radial-gradient(ellipse at 50% 20%,${person.color || "#555b65"},#151517 70%)` }} />
      <div className="ctop call-top">
        <IconButton icon="down" label="Свернуть звонок" className="back glass" onClick={() => setMinimized(true)} />
        <span className="call-status" role="status">{callStatus}</span>{recStatus}
      </div>
      <div className="cmid">
        <div className={`call-portrait${dialing ? " calling" : ""}`}><Av person={person} size={132} /></div>
        <h1>{person.name}</h1>
        <p>{exiting ? "Завершён" : recovering ? "Связь потеряна" : elapsed || (dialing ? "Соединение…" : callStatus)}</p>
        {person.number && person.name !== person.number && <span className="v">{person.number}</span>}
        {ringing && <div className="call-secondary" role="status">Ещё один входящий вызов
          <button type="button" className="lnk" onClick={() => { void perform({ type: "CALL_ANSWER", callId: ringing.callId }); }}>Принять</button>
          <button type="button" onClick={() => { void perform({ type: "CALL_REJECT", callId: ringing.callId }); }}>Отклонить</button>
        </div>}
        {call.selectAccount && settings && <LiquidSelect label="Выбрать SIM-карту" value={settings.preferredSim ?? ""}
          options={phone.agent?.simAccounts.map(sim => ({ value: sim.id, label: sim.label })) ?? []}
          onChange={preferredSim => { void changeSettings({ preferredSim }).catch(report); }} />}
      </div>
      <div className="cg">
        {control(muted ? "mute" : "mic", "Микрофон", mute, muted, !canMute || busy)}
        {control("grid", "Клавиши", () => { setDtmf(""); setSheet("dtmf"); }, false, !active || call.state !== "ACTIVE")}
        {control("speaker", "Звук", () => setSheet("audio"), false, !active)}
        {control(rec ? "stop" : "record", rec ? "Остановить" : "Запись", () => { void toggleRecording(); }, rec,
          (!allowRecord && !rec) || recordingPending || recording.phase === "stopping", rec ? "live" : "")}
        {control("device", call.audioTarget === "PC" ? "На телефон" : "На компьютер", () => {
          void act("CALL_SET_AUDIO_TARGET", { target: call.audioTarget === "PC" ? "PHONE" : "PC", muted });
        }, false, !active || busy || !call.canControl)}
        {control("down", "Свернуть", () => setMinimized(true))}
      </div>
      <div className="cbot">
        <small className="call-audio">{audio?.phase === "RUNNING" ? `${input} · ${output}` : route}</small>
        {(routeError || recError) && <small className="call-problem" role="alert">{errorText(routeError || recError)}</small>}
        {active && call.canHold && <button className="call-hold lnk" disabled={busy} onClick={() => {
          void act(call.state === "HOLDING" ? "CALL_RESUME" : "CALL_HOLD");
        }}>{call.state === "HOLDING" ? "Продолжить" : "Удержать"}</button>}
        <IconButton icon="phone" label="Завершить вызов" className="end" onClick={hang}
          disabled={busy || exiting || recovering || !call.canControl || call.state === "DISCONNECTING"} />
      </div>
    </div>
    {sheet && <Sheet title={sheet === "audio" ? "Устройства звука" : "Клавиатура звонка"}
      close={() => setSheet(null)} reduced={reduced}>
      {sheet === "audio" ? <>
        <div className="list s">
          <Setting label="Звук разговора">
            <LiquidSelect label="Звук разговора" value={call.audioTarget}
              options={[{ value: "PC", label: "На компьютере" }, { value: "PHONE", label: "На телефоне" }]}
              onChange={value => { void act("CALL_SET_AUDIO_TARGET", { target: value === "PC" ? "PC" : "PHONE", muted }); }} />
          </Setting>
          <AudioSettings data={data} notify={notify} inCall />
        </div>
      </> : <div className="dtmf" onKeyDown={event => {
        if (/^[0-9*#]$/.test(event.key) && !event.repeat && !event.ctrlKey && !event.metaKey && !event.altKey) {
          event.preventDefault();
          void act("CALL_SEND_DTMF", { digit: event.key }).then(ok => { if (ok) setDtmf(value => (value + event.key).slice(-20)); });
        }
      }}>
        <p>{dtmf || "Тональный набор"}</p>
        <Keypad onKey={key => {
          void act("CALL_SEND_DTMF", { digit: key }).then(ok => { if (ok) setDtmf(value => (value + key).slice(-20)); });
        }} />
      </div>}
    </Sheet>}
  </>;
}

