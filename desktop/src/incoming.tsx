import { listen } from "@tauri-apps/api/event";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties, RefObject } from "react";
import { errorText } from "./phone";
import type { Command, ContactPage } from "./phone";
import { cleanNumber, duration, I, useAppearance } from "./ui-kit";
import { invoke, localMedia, phoneCommand, useVoks } from "./voks-api";
import "./incoming.css";

type Caller = { callId: string; name: string | null; number: string | null; hiddenNumber: boolean };
type Scene = {
  revision: number;
  ticket: number;
  phase: "hidden" | "ringing" | "retracting" | "accepted";
  caller: Caller | null;
  preview: boolean;
  animated: boolean;
  speed: number;
  bottomShift: number;
};
type Decision = "accept" | "reject" | "hide";
type Point = [number, number];
type Shape = { outer: Point[]; inner?: Point[] };
type Visual = "arrive" | "retract" | "accept" | "rewind";
type Store = ReturnType<typeof useVoks>;

function PhoneGlyph() {
  return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5.3 2.8c.7-.5 1.7-.3 2.2.4l2.4 3.7c.5.7.4 1.6-.2 2.2l-1.8 1.7c1.3 2.6 3.4 4.7 6 6l1.7-1.8c.6-.6 1.5-.7 2.2-.2l3.7 2.4c.7.5.9 1.5.4 2.2l-1.4 2c-.5.8-1.5 1.2-2.4 1-8.3-1.8-14.8-8.3-16.6-16.6-.2-.9.2-1.9 1-2.4z" /></svg>;
}

function useScene() {
  const [scene, setScene] = useState<Scene>();
  useEffect(() => {
    let active = true;
    let cleanup: (() => void) | undefined;
    const accept = (incoming: Scene) => {
      if (active) setScene(current => !current || incoming.revision >= current.revision ? incoming : current);
    };
    void listen<Scene>("voks-incoming", event => accept(event.payload)).then(unlisten => {
      if (!active) { unlisten(); return; }
      cleanup = unlisten;
      return invoke<Scene>("voks_incoming_scene").then(accept);
    }).catch(() => {});
    return () => { active = false; cleanup?.(); };
  }, []);
  return scene;
}

function usePortrait(caller: Caller | null, data: Store) {
  const [contact, setContact] = useState<{ number: string; id: number }>();
  const number = caller && !caller.hiddenNumber && caller.number ? cleanNumber(caller.number) : "";
  const { avatars, pins } = data.profile;
  const pinned = new Set(pins.filter(pin => pin.contactId !== null && cleanNumber(pin.number) === number).map(pin => pin.contactId));
  const pinnedId = pinned.size === 1 ? [...pinned][0] : null;
  const saved = number ? avatars[`number:${number}`] ?? (pinnedId !== null ? avatars[`contact:${pinnedId}`] : undefined) : undefined;
  const hasContactAvatars = Object.keys(avatars).some(key => key.startsWith("contact:"));
  const permission = data.phone.agent?.contactsPermission;
  useEffect(() => {
    if (!number || saved || !hasContactAvatars || !permission) return;
    let active = true;
    void phoneCommand<ContactPage>({ type: "CALL_GET_CONTACTS", query: number, offset: 0 }).then(page => {
      if (!active || page.nextOffset !== null) return;
      const ids = new Set(page.contacts.filter(item => cleanNumber(item.number) === number).map(item => item.id));
      if (ids.size === 1) setContact({ number, id: [...ids][0] });
    }).catch(() => {});
    return () => { active = false; };
  }, [number, saved, hasContactAvatars, permission]);
  const id = saved ?? (contact?.number === number ? avatars[`contact:${contact.id}`] : undefined);
  return id ? localMedia("avatar", id) : undefined;
}

function radius(value: string, length: number) {
  let total = 0;
  for (const match of value.matchAll(/([+-]?\s*(?:\d+(?:\.\d+)?|\.\d+))(%|px)/g)) {
    const number = Number(match[1].replace(/\s/g, ""));
    total += match[2] === "%" ? number * length / 100 : number;
  }
  return Math.max(0, total);
}

function outline(element: HTMLElement | null, stage: DOMRect, ring = false): Shape | undefined {
  if (!element) return;
  const style = getComputedStyle(element);
  if (style.visibility !== "visible" || Number(style.opacity) < .008) return;
  const width = parseFloat(style.width);
  const height = parseFloat(style.height);
  if (!width || !height) return;
  const left = stage.right - parseFloat(style.right) - width;
  const top = stage.bottom - parseFloat(style.bottom) - height;
  const [originX, originY] = style.transformOrigin.split(" ").map(parseFloat);
  const matrix = new DOMMatrixReadOnly(style.transform === "none" ? undefined : style.transform);
  const rx = radius(style.borderTopLeftRadius, width);
  const ry = radius(style.borderTopLeftRadius, height);
  const limit = Math.min(1, width / (2 * rx), height / (2 * ry));
  const points = (inset: number) => {
    const xRadius = Math.max(0, rx * limit - inset);
    const yRadius = Math.max(0, ry * limit - inset);
    const corners = [
      [width - inset - xRadius, inset + yRadius], [width - inset - xRadius, height - inset - yRadius],
      [inset + xRadius, height - inset - yRadius], [inset + xRadius, inset + yRadius],
    ];
    const path: Point[] = [];
    corners.forEach(([cx, cy], corner) => {
      for (let point = 0; point <= 8; point++) {
        const angle = (corner - 1 + point / 8) * Math.PI / 2;
        const x = cx + Math.cos(angle) * xRadius - originX;
        const y = cy + Math.sin(angle) * yRadius - originY;
        path.push([
          Math.round((left + originX + matrix.a * x + matrix.c * y + matrix.e) * 10) / 10,
          Math.round((top + originY + matrix.b * x + matrix.d * y + matrix.f) * 10) / 10,
        ]);
      }
    });
    return path;
  };
  return { outer: points(0), ...(ring ? { inner: points(1.4) } : {}) };
}

function useWindowShape(stage: RefObject<HTMLDivElement | null>, ticket: number, keepUpdating: number) {
  useLayoutEffect(() => {
    const node = stage.current;
    if (!node) return;
    const card = node.querySelector<HTMLElement>(".notice");
    const seed = node.querySelector<HTMLElement>(".seed");
    const ripple = node.querySelector<HTMLElement>(".ripple");
    let last = "";
    let inFlight = false;
    let changed = false;
    let disposed = false;
    let frame = 0;
    const until = performance.now() + keepUpdating;

    function update() {
      if (disposed || !node) return;
      if (inFlight) { changed = true; return; }
      const bounds = node.getBoundingClientRect();
      const shapes = [outline(card, bounds), outline(seed, bounds), outline(ripple, bounds, true)].filter(Boolean);
      const key = JSON.stringify(shapes);
      if (last === key) return;
      last = key;
      inFlight = true;
      void invoke("voks_incoming_shape", { ticket, shapes }).catch(() => {}).finally(() => {
        inFlight = false;
        if (changed) { changed = false; update(); }
      });
    }
    const sample = () => {
      update();
      if (performance.now() < until) frame = requestAnimationFrame(sample);
    };
    update();
    if (keepUpdating > 0) frame = requestAnimationFrame(sample);
    // Prime the native shape even when the initially empty window is occluded.
    const bootstrap = keepUpdating > 0 ? window.setTimeout(update, 78) : undefined;
    window.addEventListener("resize", update);
    return () => {
      disposed = true;
      cancelAnimationFrame(frame);
      clearTimeout(bootstrap);
      window.removeEventListener("resize", update);
    };
  }, [stage, ticket, keepUpdating]);
}

function CallClock({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [since]);
  return <span className="call-clock" aria-label="Время разговора">{duration((now - since) / 1000)}</span>;
}

function Arrival({ scene, data }: { scene: Scene; data: Store }) {
  const { dark, reduced } = useAppearance(data.profile.prefs);
  const stage = useRef<HTMLDivElement>(null);
  const card = useRef<HTMLDivElement>(null);
  const [visual, setVisual] = useState<Visual>(scene.phase === "accepted" ? "accept" : "arrive");
  const [hasAnswered, setHasAnswered] = useState(scene.phase === "accepted");
  const [pending, setPending] = useState<Decision>();
  const [commandPending, setCommandPending] = useState(false);
  const [error, setError] = useState("");
  const [failedPhoto, setFailedPhoto] = useState<string>();
  const [previewMuted, setPreviewMuted] = useState(false);
  const [previewStart, setPreviewStart] = useState<number>();
  const [lastConnectedAt, setLastConnectedAt] = useState<number>();
  const busy = useRef(false);
  const portrait = usePortrait(scene.caller, data);
  const caller = scene.caller;
  const number = caller?.hiddenNumber ? "" : caller?.number || "";
  const name = scene.preview ? "Предпросмотр" : caller?.name || number || (caller?.hiddenNumber ? "Номер скрыт" : "Неизвестный номер");
  const live = caller ? data.phone.agent?.calls.find(call => call.callId === caller.callId) : undefined;
  const audio = caller && data.phone.audio?.callId === caller.callId ? data.phone.audio : undefined;
  const connected = live?.state === "ACTIVE" || live?.state === "HOLDING";
  const onPc = audio?.phase === "RUNNING";
  const recording = caller && data.recording.callId === caller.callId && data.recording.phase === "recording";
  const muted = scene.preview ? previewMuted : (audio?.muted ?? live?.muted ?? false);
  const since = scene.preview ? previewStart : live?.connectedAt ?? lastConnectedAt;
  const subtitle = number && number !== name ? number : scene.preview ? "Уведомление VOKS" : "Мобильный звонок";
  const audioLabel = onPc ? "Звук на ПК" : audio?.phase === "CONNECTING" ? "Подключаем звук…" : connected ? "Звук на телефоне" : subtitle;
  const animated = scene.animated && !reduced;
  const factor = 100 / scene.speed;
  const finish = () => { void invoke("voks_incoming_finished", { ticket: scene.ticket }).catch(() => {}); };

  useEffect(() => {
    if (live?.connectedAt) setLastConnectedAt(live.connectedAt);
  }, [live?.connectedAt]);

  useLayoutEffect(() => {
    if (scene.phase === "ringing") return;
    if (scene.phase === "accepted") {
      setVisual("accept");
      setHasAnswered(true);
      setPending(undefined);
      busy.current = false;
      if (scene.preview) setPreviewStart(previous => previous ?? Date.now());
      return;
    }
    if (!animated) { finish(); return; }
    const motion = card.current?.getAnimations().find(animation => animation instanceof CSSAnimation && animation.animationName === "arrive");
    if (motion && typeof motion.currentTime === "number" && motion.currentTime < 421 * factor) {
      setVisual("rewind");
      const time = motion.currentTime;
      stage.current?.getAnimations({ subtree: true }).forEach(animation => {
        animation.currentTime = time;
        animation.reverse();
      });
      void motion.finished.then(finish).catch(() => {});
    } else {
      setVisual("retract");
    }
  }, [scene.phase, animated]);

  const tracking = visual === "arrive" ? 1130 : visual === "retract" ? 560 : visual === "accept" ? 600 : 450;
  useWindowShape(stage, scene.ticket, animated ? tracking * factor : 0);

  async function act(decision: Decision) {
    const previewEnd = scene.preview && scene.phase === "accepted" && decision === "hide";
    if (busy.current || (scene.phase !== "ringing" && !previewEnd)) return;
    busy.current = true;
    setPending(decision);
    setError("");
    try { await invoke("voks_incoming_action", { ticket: scene.ticket, decision }); }
    catch (reason) { setError(errorText(reason)); setPending(undefined); busy.current = false; }
  }

  async function send(command: Command) {
    if (busy.current || scene.phase !== "accepted") return;
    busy.current = true;
    setCommandPending(true);
    setError("");
    try { await phoneCommand(command); }
    catch (reason) { setError(errorText(reason)); }
    finally { busy.current = false; setCommandPending(false); }
  }

  const canMute = scene.preview || (live?.state === "ACTIVE" && onPc);
  const canHangup = scene.preview || Boolean(live?.canControl && ["ACTIVE", "HOLDING", "CONNECTING", "DIALING"].includes(live.state));
  const canDrag = scene.phase === "ringing" || scene.phase === "accepted";
  const opening = visual === "arrive" || visual === "rewind";
  const segment = opening ? animated ? "show" : "instant" : visual === "accept" ? animated ? "accepted" : "instant" : "dismiss";
  const callStatus = scene.preview ? "Предпросмотр" : !data.phone.agent ? "Восстанавливаем связь…" :
    live?.state === "DISCONNECTING" ? "Завершение…" : live?.state === "HOLDING" ? "На удержании" : connected ? "Разговор" : "Соединяем…";
  const text = error || (hasAnswered ? callStatus : pending === "accept" ? "Соединяем…" : pending === "reject" ? "Отклоняем…" : "Входящий вызов");
  const disabled = scene.phase !== "ringing" || !!pending;
  const controlsDisabled = scene.phase !== "accepted" || commandPending || !!pending;
  return <div className={`arrival-view${dark ? "" : " light"}`}>
    <div ref={stage} className={`stage${opening && animated ? " burst" : ""}`}
      style={{ "--speed": factor, "--tray-shift": scene.bottomShift } as CSSProperties}>
      <i className="ripple" aria-hidden="true" /><i className="seed" aria-hidden="true" />
      <div ref={card} className={`notice ${segment}`} role="region" aria-label={scene.preview ? "Предпросмотр звонка" : hasAnswered ? "Управление разговором" : "Входящий вызов"}
        onAnimationEnd={event => {
          if (event.target === event.currentTarget && event.animationName === "retract") finish();
        }}>
        <div className="inside">
          <div className={`notice-top${canDrag ? " can-drag" : ""}`} onPointerDown={event => {
            if (!canDrag || !event.isPrimary || event.button !== 0 || (event.target instanceof Element && event.target.closest("button"))) return;
            event.preventDefault();
            void invoke("voks_incoming_drag", { ticket: scene.ticket }).catch(() => {});
          }}>
            <div className="avatar" aria-hidden="true">{portrait && portrait !== failedPhoto
              ? <img src={portrait} draggable={false} alt="" onError={() => setFailedPhoto(portrait)} />
              : scene.preview || !caller?.name ? <PhoneGlyph /> : Array.from(name)[0]?.toLocaleUpperCase()}</div>
            <div className="info">
              <div className="eyebrow"><PhoneGlyph /><span role={error ? "alert" : undefined} className={error ? "incoming-error" : undefined}>{text}</span>
                {hasAnswered && since && <CallClock since={since} />}</div>
              <div className="name">{name}</div><div className="number">{hasAnswered ? audioLabel : subtitle}
                {hasAnswered && recording && <b className="incoming-rec" aria-label="Идёт запись">● REC</b>}</div>
            </div>
            {hasAnswered && !scene.preview ? <button type="button" className="closemark expand-call" aria-label="Открыть окно звонка"
              disabled={scene.phase !== "accepted"} onClick={() => { void invoke("voks_incoming_open_call", { ticket: scene.ticket }).catch(reason => setError(errorText(reason))); }}><I name="arrowout" /></button>
              : <button type="button" className="closemark" aria-label={hasAnswered ? "Завершить предпросмотр" : "Скрыть уведомление"}
                disabled={hasAnswered ? controlsDisabled : disabled} onClick={() => { void act("hide"); }}>×</button>}
          </div>
          <div className={`actions${hasAnswered ? " call-actions" : ""}`}>{hasAnswered ? <>
            <button type="button" className={`action mic-toggle${muted ? " muted" : ""}`} aria-label={muted ? "Включить микрофон" : "Выключить микрофон"}
              aria-pressed={muted} disabled={!canMute || controlsDisabled}
              onClick={() => {
                if (scene.preview) setPreviewMuted(previous => !previous);
                else if (caller) void send({ type: "AUDIO_SET_MUTE", callId: caller.callId, muted: !muted });
              }}><I name={muted ? "mute" : "mic"} />Микрофон</button>
            <button type="button" className="action reject" disabled={!canHangup || controlsDisabled}
              onClick={() => {
                if (scene.preview) void act("hide");
                else if (caller) void send({ type: "CALL_HANGUP", callId: caller.callId });
              }}><PhoneGlyph />Завершить</button>
          </> : <>
            <button type="button" className="action reject" disabled={disabled} onClick={() => { void act("reject"); }}><PhoneGlyph />Отклонить</button>
            <button type="button" className="action answer" disabled={disabled} onClick={() => { void act("accept"); }}><PhoneGlyph />Принять</button>
          </>}</div>
        </div>
      </div>
    </div>
  </div>;
}

export default function IncomingWindow() {
  const scene = useScene();
  const data = useVoks(true);
  return scene && scene.phase !== "hidden" ? <Arrival key={scene.ticket} scene={scene} data={data} /> : null;
}
