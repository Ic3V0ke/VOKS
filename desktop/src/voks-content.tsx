import { useEffect, useId, useRef, useState } from "react";
import type { CSSProperties, KeyboardEvent, ReactNode } from "react";
import { errorText } from "./phone";
import type { Contact, ContactPage } from "./phone";
import { Av, cleanNumber, duration, I, IconButton } from "./ui-kit";
import type { Person } from "./ui-kit";
import { invoke, isNative, localMedia, phoneCommand } from "./voks-api";
import type { Profile, Recording } from "./voks-api";
import type { Confirm, Notice } from "./voks-settings";

const colors = ["#9b7771", "#637c98", "#79877a", "#867592", "#777c89"];

export function personFor(number: string, name: string | null | undefined, profile: Profile, contact?: { id: number; numbers: string[] }): Person {
  const key = contact ? `contact:${contact.id}` : `number:${cleanNumber(number)}`;
  const avatar = profile.avatars[key];
  return {
    key, contactId: contact?.id ?? null,
    name: name?.trim() || number || "Неизвестный номер", number,
    numbers: contact?.numbers.length ? contact.numbers : number ? [number] : [],
    avatar: avatar ? localMedia("avatar", avatar) : undefined,
    color: contact ? colors[Math.abs(contact.id) % colors.length] : undefined,
  };
}

export function groupContacts(entries: Contact[], profile: Profile) {
  const groups = new Map<number, { name: string; numbers: Map<string, string> }>();
  for (const entry of entries) {
    const group = groups.get(entry.id) ?? { name: entry.name, numbers: new Map() };
    const key = cleanNumber(entry.number) || entry.number;
    group.numbers.set(key, entry.number);
    groups.set(entry.id, group);
  }
  return Array.from(groups, ([id, group]) => {
    const numbers = [...group.numbers.values()];
    return personFor(numbers[0], group.name, profile, { id, numbers });
  });
}

export function useContactBook(query: string, canRead: boolean, enabled: boolean) {
  const [results, setResults] = useState<Contact[]>([]);
  const [next, setNext] = useState<number | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const request = useRef(0);

  async function fetch(offset: number, version: number) {
    setBusy(true);
    setError("");
    try {
      const page = await phoneCommand<ContactPage>({ type: "CALL_GET_CONTACTS", query, offset });
      if (version !== request.current) return;
      setResults(previous => offset ? [...previous, ...page.contacts] : page.contacts);
      setNext(page.nextOffset);
    } catch (reason) { if (version === request.current) setError(errorText(reason)); }
    finally { if (version === request.current) setBusy(false); }
  }

  useEffect(() => {
    const version = ++request.current;
    if (!enabled || !canRead || !isNative) {
      setBusy(false);
      if (!canRead) { setResults([]); setNext(null); }
      return;
    }
    setNext(null);
    const timer = window.setTimeout(() => { void fetch(0, version); }, query ? 160 : 0);
    return () => { clearTimeout(timer); request.current++; };
  }, [query, canRead, enabled]);

  return { results, next, error, busy, more: () => { if (!busy && next !== null) void fetch(next, request.current); } };
}

export function Sheet({ title, children, close, reduced }: {
  title: string; children: ReactNode; close: () => void; reduced: boolean;
}) {
  const id = useId();
  const panel = useRef<HTMLDivElement>(null);
  const timer = useRef(0);
  const [leaving, setLeaving] = useState(false);
  function dismiss() {
    if (leaving) return;
    if (reduced) { close(); return; }
    setLeaving(true);
    timer.current = window.setTimeout(close, 230);
  }
  useEffect(() => {
    const previous = document.activeElement;
    panel.current?.focus({ preventScroll: true });
    return () => {
      clearTimeout(timer.current);
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus({ preventScroll: true });
    };
  }, []);
  function keyboard(event: KeyboardEvent) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      dismiss();
    }
    if (event.key !== "Tab") return;
    const selectable = [...(panel.current?.querySelectorAll<HTMLElement>("button:not([disabled]), input:not([disabled]), [tabindex='0']") ?? [])]
      .filter(el => el.getClientRects().length > 0);
    if (!selectable.length) { event.preventDefault(); return; }
    const active = document.activeElement;
    if (event.shiftKey && (active === selectable[0] || active === panel.current)) {
      event.preventDefault();
      selectable.at(-1)?.focus();
    } else if (!event.shiftKey && active === selectable.at(-1)) {
      event.preventDefault();
      selectable[0].focus();
    }
  }
  return <div className={`sb${leaving ? " out" : ""}`} onPointerDown={event => {
    if (event.currentTarget === event.target) dismiss();
  }}>
    <div ref={panel} className="sheet" role="dialog" aria-modal="true" aria-labelledby={id}
      tabIndex={-1} onKeyDown={keyboard}>
      <div className="sheet-handle" />
      <div className="sheet-heading"><h2 className="ct" id={id}>{title}</h2>
        <IconButton icon="close" label="Закрыть" className="sheet-close" onClick={dismiss} /></div>
      {children}
    </div>
  </div>;
}

export function AvatarCrop({ person, file, close, notify }: {
  person: Person; file: File; close: () => void; notify: Notice;
}) {
  const [source, setSource] = useState("");
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [zoom, setZoom] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [box, setBox] = useState(240);
  const [busy, setBusy] = useState(false);
  const preview = useRef<HTMLImageElement>(null);
  const cropBox = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number; ox: number; oy: number } | null>(null);
  useEffect(() => {
    const url = URL.createObjectURL(file);
    setSource(url);
    return () => URL.revokeObjectURL(url);
  }, [file]);
  useEffect(() => {
    const resize = new ResizeObserver(entries => setBox(entries[0].contentRect.width));
    if (cropBox.current) resize.observe(cropBox.current);
    return () => resize.disconnect();
  }, []);
  const scale = size.width && size.height ? Math.max(box / size.width, box / size.height) * zoom : 0;
  const width = size.width * scale;
  const height = size.height * scale;
  const fit = (value: number, limit: number) => Math.max(-Math.max(0, limit), Math.min(value, Math.max(0, limit)));
  const x = fit(offset.x, (width - box) / 2);
  const y = fit(offset.y, (height - box) / 2);
  function move(dx: number, dy: number) { setOffset(previous => ({ x: previous.x + dx, y: previous.y + dy })); }
  async function save() {
    const image = preview.current;
    if (!image || !scale) return;
    setBusy(true);
    try {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 256;
      const context = canvas.getContext("2d");
      if (!context) throw Error("Нет доступа к кадрированию.");
      const ratio = 256 / box;
      context.drawImage(image, ((box - width) / 2 + x) * ratio, ((box - height) / 2 + y) * ratio, width * ratio, height * ratio);
      const png = await new Promise<Blob | null>(resolve => canvas.toBlob(resolve, "image/png"));
      if (!png) throw Error("Не удалось подготовить аватар.");
      await invoke("voks_avatar_save", { key: person.key, png: [...new Uint8Array(await png.arrayBuffer())] });
      close();
      notify("Аватар сохранён");
    } catch (error) { notify(errorText(error), true); }
    finally { setBusy(false); }
  }
  return <>
    <div className="crop" ref={cropBox} role="group" tabIndex={0} aria-label="Область аватара. Стрелки перемещают изображение."
      onPointerDown={event => {
        drag.current = { x: event.clientX, y: event.clientY, ox: x, oy: y };
        event.currentTarget.setPointerCapture(event.pointerId);
      }}
      onPointerMove={event => {
        if (drag.current) setOffset({
          x: fit(drag.current.ox + event.clientX - drag.current.x, (width - box) / 2),
          y: fit(drag.current.oy + event.clientY - drag.current.y, (height - box) / 2),
        });
      }}
      onPointerUp={() => { drag.current = null; }}
      onPointerCancel={() => { drag.current = null; }}
      onKeyDown={event => {
        const change: Record<string, [number, number]> = { ArrowLeft: [-5, 0], ArrowRight: [5, 0], ArrowUp: [0, -5], ArrowDown: [0, 5] };
        const movement = change[event.key];
        if (movement) { event.preventDefault(); move(...movement); }
      }}>
      {source && <img ref={preview} src={source} alt="Предпросмотр" draggable={false}
        style={scale ? { width, height, left: (box - width) / 2 + x, top: (box - height) / 2 + y, visibility: "visible" }
          : { visibility: "hidden" }}
        onError={() => { notify("Формат изображения недоступен", true); close(); }}
        onLoad={event => {
          const { naturalWidth, naturalHeight } = event.currentTarget;
          if (!naturalWidth || !naturalHeight || naturalWidth * naturalHeight > 50_000_000) {
            notify("Изображение слишком большое", true); close(); return;
          }
          setSize({ width: naturalWidth, height: naturalHeight });
        }} />}
    </div>
    <input className="rng" type="range" min="1" max="3" step=".01" value={zoom}
      style={{ "--v": (zoom - 1) * 50 + "%" } as CSSProperties}
      aria-label="Масштаб аватара" onChange={event => {
        setZoom(+event.currentTarget.value);
        setOffset({ x, y });
      }} />
    <div className="br"><button className="lnk" onClick={close}>Отмена</button>
      <button className="lnk" disabled={!scale || busy} onClick={() => { void save(); }}>Готово</button></div>
  </>;
}

export function RecordingPlayer({ entry, person, notify, confirm, close }: {
  entry: Recording; person?: Person; notify: Notice; confirm: Confirm; close: () => void;
}) {
  const audio = useRef<HTMLAudioElement>(null);
  const [elapsed, setElapsed] = useState(0);
  const [length, setLength] = useState(entry.durationMs / 1000);
  const [playing, setPlaying] = useState(false);
  const [unavailable, setUnavailable] = useState(entry.state === "failed");
  const report = (error: unknown) => notify(errorText(error), true);
  return <div className="record-player">
    {person && <div className="record-who"><Av person={person} size={38} /><span>{person.name}</span></div>}
    {entry.issue && <p className="v">{errorText(entry.issue)}</p>}
    {unavailable && <p className="v" role="status">Файл записи недоступен. Возможно, он был перемещён.</p>}
    {!unavailable && <>
      <audio ref={audio} preload="metadata" src={localMedia("recording", entry.id)}
        onLoadedMetadata={event => { if (Number.isFinite(event.currentTarget.duration)) setLength(event.currentTarget.duration); }}
        onError={() => setUnavailable(true)} onPlay={() => setPlaying(true)} onPause={() => setPlaying(false)}
        onTimeUpdate={event => setElapsed(event.currentTarget.currentTime)} />
      <div className="record-controls">
        <IconButton icon={playing ? "pause" : "play"} label={playing ? "Пауза" : "Воспроизвести"}
          className="play-record glass" onClick={() => {
            if (audio.current?.paused) void audio.current.play().catch(report);
            else audio.current?.pause();
          }} />
        <input type="range" className="rng" min="0" max={length || 1} step=".01" value={elapsed}
          aria-label="Позиция записи" style={{ "--v": (length ? elapsed / length * 100 : 0) + "%" } as CSSProperties}
          onChange={event => {
            const position = +event.currentTarget.value;
            if (audio.current && length) { audio.current.currentTime = position; setElapsed(position); }
          }} />
        <span className="v">{duration(elapsed)} / {duration(length)}</span>
      </div>
    </>}
    <div className="br record-actions">
      {!unavailable && <button className="lnk" onClick={() => {
        void invoke("voks_record_open", { id: entry.id, folder: false }).catch(report);
      }}>Открыть файл</button>}
      <button className="lnk" onClick={() => {
        void invoke("voks_record_open", { id: entry.id, folder: true }).catch(report);
      }}>Открыть папку</button>
      <button className="red" onClick={() => confirm("Удалить запись", "Файл записи будет удалён с этого ПК.", () => {
        audio.current?.pause();
        void invoke("voks_record_remove", { id: entry.id }).then(() => { close(); notify("Запись удалена"); }).catch(report);
      }, "Удалить")}>Удалить</button>
    </div>
  </div>;
}
