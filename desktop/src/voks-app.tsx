import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import type { CSSProperties, MouseEvent } from "react";
import { flushSync } from "react-dom";
import { DeveloperTools } from "./developer-tools";
import { LiquidSelect } from "./liquid-select";
import { errorText } from "./phone";
import type { Call, Command, ContactPage } from "./phone";
import { Av, cleanNumber, dialable, duration, GlassDefinitions, I, IconButton, Keypad, Seg, useAppearance, when } from "./ui-kit";
import type { Person } from "./ui-kit";
import { changeSettings, invoke, isNative, phoneCommand, useVoks } from "./voks-api";
import { listenToButtons, sound } from "./sound-events";
import type { HistoryEntry, Pin, Recording } from "./voks-api";
import { CallScreen, caller, ringingCall } from "./voks-call";
import { AvatarCrop, groupContacts, personFor, RecordingPlayer, Sheet, useContactBook } from "./voks-content";
import { SettingsView } from "./voks-settings";
import type { Confirm } from "./voks-settings";
import { useUpdateCheck } from "./update-settings";
import { TitleBar } from "./title-bar";
import "./stage04.css";

const tabs = [["home", "Главная"], ["person", "Контакты"], ["grid", "Клавиши"], ["clock", "История"], ["settings", "Настройки"]];
type Detail = { person: Person; historyId?: string };
type Menu = { person: Person; x: number; y: number; closing?: boolean };
type Confirmation = { title: string; text: string; action: () => void; button: string };
const finished = (call: Call) => ["DISCONNECTED", "ERROR", "IDLE", "UNKNOWN", "RINGING"].includes(call.state);
const source = "История VOKS включает звонки, которые телефон передал Desktop во время подключения. Системный журнал Android недоступен.";
function kind(entry: HistoryEntry) {
  if (entry.direction === "OUTGOING") return "out";
  if (entry.direction === "INCOMING") return entry.connectedAt ? "in" : "miss";
  return "unknown";
}
const labels = { in: "Входящий", out: "Исходящий", miss: "Пропущенный", unknown: "Вызов" };

export default function VoksApp() {
  const data = useVoks();
  const { phone, profile, settings } = data;
  const updates = useUpdateCheck(profile.prefs.autoCheckUpdates);
  const appearance = useAppearance(profile.prefs);
  const { dark, reduced } = appearance;
  const agent = phone.agent;
  const calls = agent?.calls ?? [];
  const live = calls.find(call => call.state === "ACTIVE")
    ?? calls.find(call => !finished(call) && call.state !== "HOLDING")
    ?? calls.find(call => call.state === "HOLDING");
  const ring = ringingCall(data);
  const [tab, setTab] = useState(0);
  const [direction, setDirection] = useState(1);
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState(0);
  const [number, setNumber] = useState("");
  const [detail, setDetail] = useState<Detail>();
  const [dev, setDev] = useState(false);
  const [editing, setEditing] = useState(false);
  const [menu, setMenu] = useState<Menu>();
  const [confirmation, setConfirmation] = useState<Confirmation>();
  const [crop, setCrop] = useState<{ file: File; person: Person }>();
  const [player, setPlayer] = useState<{ entry: Recording; person?: Person }>();
  const [toast, setToast] = useState<{ text: string; error: boolean }>();
  const [retained, setRetained] = useState<Call>();
  const [opening, setOpening] = useState<Person>();
  const [exiting, setExiting] = useState(false);
  const [minimized, setMinimized] = useState(false);
  const [busy, setBusy] = useState(false);
  const [keyFlash, setKeyFlash] = useState<string>();
  const timers = useRef({ toast: 0, dial: 0, key: 0, menu: 0 });
  const inflight = useRef(false);
  const cropInput = useRef<HTMLInputElement>(null);
  const cropPerson = useRef<Person>(undefined);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuFocus = useRef<HTMLElement>(null);
  const dialInput = useRef<HTMLInputElement>(null);
  const main = useRef<HTMLElement>(null);
  const scrollOrigin = useRef(0);
  const pinsRoot = useRef<HTMLDivElement>(null);
  const pinPositions = useRef(new Map<string, number>());
  const dragPin = useRef<string>(undefined);
  const contacts = useContactBook(search.trim(), !!agent?.contactsPermission, tab === 1 && !detail);
  const people = useMemo(() => groupContacts(contacts.results, profile), [contacts.results, profile]);

  const restoring = !!retained && !live && phone.connectionState === "RECONNECTING" && !exiting;
  const visual = live ?? retained;
  const canDial = Boolean(agent?.dialerRole && agent.phonePermission && agent.simAccounts.length && !visual && !opening && !ring);
  const modal = Boolean(crop || player || confirmation);
  const draftCall: Call | undefined = opening && !visual ? {
    callId: "", direction: "OUTGOING", state: "CONNECTING", hiddenNumber: false, phoneNumber: opening.number,
    canHold: false, canControl: false, selectAccount: false, audioTarget: "PC", muted: true,
  } : undefined;

  const notify = useCallback((text: string, error = false, audible = true) => {
    if (audible) sound(error ? "error" : "success");
    setToast({ text, error });
    clearTimeout(timers.current.toast);
    timers.current.toast = window.setTimeout(() => setToast(undefined), 3500);
  }, []);
  const confirm: Confirm = (title, text, action, button = "Подтвердить") => setConfirmation({ title, text, action, button });
  const report = (error: unknown) => notify(errorText(error), true);

  useEffect(() => () => Object.values(timers.current).forEach(clearTimeout), []);
  useEffect(listenToButtons, []);
  useEffect(() => {
    if (!isNative) return;
    let active = true;
    const watch = listen<string>("voks-hotkey-error", event => {
      if (active) notify(errorText(event.payload), true);
    });
    void watch.catch(() => {});
    return () => { active = false; void watch.then(dispose => dispose()).catch(() => {}); };
  }, [notify]);
  useEffect(() => {
    if (live) {
      if (retained?.callId !== live.callId) setMinimized(false);
      setRetained(live);
      setOpening(undefined);
      setExiting(false);
      return;
    }
    if (!retained) return;
    let exitTimer: number;
    const leave = () => {
      setExiting(true);
      exitTimer = window.setTimeout(() => {
        setRetained(undefined);
        setExiting(false);
        setMinimized(false);
      }, reduced ? 0 : 350);
    };
    const reconnect = phone.connectionState === "RECONNECTING";
    const timeout = reconnect ? window.setTimeout(leave, 35_000) : undefined;
    if (!reconnect) leave();
    return () => { clearTimeout(timeout); clearTimeout(exitTimer); };
  }, [live, phone.connectionState, reduced]);
  useEffect(() => {
    if (!detail?.person.contactId || !agent?.contactsPermission || !detail.person.name) return;
    const selected = detail.person;
    let disposed = false;
    void (async () => {
      const entries = [];
      let offset: number | null = 0;
      for (let pageIndex = 0; offset !== null && pageIndex < 4; pageIndex++) {
        const page: ContactPage = await phoneCommand({ type: "CALL_GET_CONTACTS", query: selected.name, offset });
        entries.push(...page.contacts.filter(item => item.id === selected.contactId));
        offset = page.nextOffset;
      }
      if (disposed || !entries.length) return;
      const numbers = [...new Map(entries.map(contact => [cleanNumber(contact.number), contact.number])).values()];
      setDetail(old => old?.person.key === selected.key ? { ...old, person: { ...old.person, numbers } } : old);
    })().catch(() => {});
    return () => { disposed = true; };
  }, [detail?.person.key, agent?.contactsPermission]);

  function navigate(next: number) {
    if (next === tab && !detail && !dev) return;
    sound("section");
    setDirection(next >= tab ? 1 : -1);
    setTab(next);
    setDetail(undefined);
    setSearch("");
    setDev(false);
    setMenu(undefined);
    setEditing(false);
  }

  async function perform(command: Command) {
    if (inflight.current) return false;
    inflight.current = true;
    setBusy(true);
    try { await phoneCommand(command); return true; }
    catch (error) { report(error); return false; }
    finally { inflight.current = false; setBusy(false); }
  }

  async function dial(person: Person) {
    if (inflight.current || !canDial) return;
    if (!dialable(person.number)) { notify("Введите корректный номер", true); return; }
    if (agent?.simAccounts.length && agent.simAccounts.length > 1 &&
      !agent.simAccounts.some(sim => sim.id === settings?.preferredSim)) {
      setNumber(person.number);
      navigate(2);
      notify("Выберите SIM-карту для звонка", true);
      return;
    }
    setMinimized(false);
    setOpening(person);
    setMenu(undefined);
    if (!(await perform({ type: "CALL_DIAL", number: cleanNumber(person.number) }))) {
      setOpening(undefined);
      return;
    }
    clearTimeout(timers.current.dial);
    timers.current.dial = window.setTimeout(() => setOpening(undefined), 8000);
  }

  function press(key: string) {
    sound("digit");
    setNumber(previous => (previous + key).slice(0, 25));
    setKeyFlash(key);
    clearTimeout(timers.current.key);
    timers.current.key = window.setTimeout(() => setKeyFlash(undefined), 160);
  }

  useEffect(() => {
    function keyboard(event: KeyboardEvent) {
      if (event.defaultPrevented) return;
      if (event.key === "Escape") {
        if (menu) closeMenu();
        else if (!modal && visual && !minimized && !exiting) setMinimized(true);
        else if (!modal && detail) showPerson(undefined);
        else if (editing) setEditing(false);
        return;
      }
      if (tab !== 2 || detail || modal || menu || visual || opening || event.repeat || event.ctrlKey || event.altKey || event.metaKey) return;
      if (event.target instanceof HTMLElement && event.target.closest("input,textarea,[role=combobox]")) return;
      if (/^[0-9*#+]$/.test(event.key)) { event.preventDefault(); press(event.key); }
      else if (event.key === "Backspace") { event.preventDefault(); setNumber(old => old.slice(0, -1)); }
      else if (event.key === "Enter" && dialable(number) && !(event.target instanceof HTMLButtonElement)) {
        event.preventDefault();
        void dial(resolve(number));
      }
    }
    window.addEventListener("keydown", keyboard);
    return () => window.removeEventListener("keydown", keyboard);
  }, [tab, detail, modal, menu, visual, opening, minimized, exiting, editing, number, canDial, settings]);

  function resolve(value: string, name?: string | null) {
    const canonical = cleanNumber(value);
    const matches = canonical ? people.filter(person => person.numbers.some(item => cleanNumber(item) === canonical)) : [];
    if (matches.length === 1) return { ...matches[0], number: value };
    const saved = profile.pins.filter(pin => pin.contactId !== null && cleanNumber(pin.number) === canonical);
    const savedId = new Set(saved.map(pin => pin.contactId));
    const match = savedId.size === 1 && saved[0].contactId !== null ? { id: saved[0].contactId, numbers: [value] } : undefined;
    return personFor(value, name || saved[0]?.name, profile, match);
  }

  function pinPerson(pin: Pin) {
    const found = people.find(person => person.contactId !== null && person.contactId === pin.contactId);
    return found ? { ...found, number: pin.number } : personFor(pin.number, pin.name, profile,
      pin.contactId === null ? undefined : { id: pin.contactId, numbers: [pin.number] });
  }

  function showPerson(next?: Detail) {
    if (next) scrollOrigin.current = main.current?.scrollTop ?? 0;
    const key = next?.person.key ?? detail?.person.key;
    const update = () => { setDetail(next); setMenu(undefined); };
    if (reduced || !key || typeof document.startViewTransition !== "function") { update(); return; }
    const nodes = [...document.querySelectorAll<HTMLElement>(".scr .av[data-avatar-key]")]
      .filter(node => node.dataset.avatarKey === key);
    const old = detail ? nodes.find(node => node.closest(".hero-avatar")) : nodes[0];
    if (!old) { update(); return; }
    old.style.viewTransitionName = "contact-portrait";
    const transition = document.startViewTransition(() => {
      old.style.viewTransitionName = "";
      flushSync(update);
      const current = [...document.querySelectorAll<HTMLElement>(".scr .av[data-avatar-key]")].find(node => node.dataset.avatarKey === key);
      if (current) current.style.viewTransitionName = "contact-portrait";
    });
    void transition.finished.catch(() => {}).then(() => {
      document.querySelectorAll<HTMLElement>(".av[data-avatar-key]").forEach(node => {
        if (node.style.viewTransitionName === "contact-portrait") node.style.viewTransitionName = "";
      });
    });
  }
  useLayoutEffect(() => {
    if (!detail && main.current && scrollOrigin.current) {
      main.current.scrollTop = scrollOrigin.current;
      scrollOrigin.current = 0;
    }
  }, [detail?.person.key]);

  useLayoutEffect(() => {
    const next = new Map<string, number>();
    for (const element of pinsRoot.current?.querySelectorAll<HTMLElement>("[data-pin-id]") ?? []) {
      const id = element.dataset.pinId!;
      const left = element.offsetLeft;
      const previous = pinPositions.current.get(id);
      next.set(id, left);
      if (!reduced && previous !== undefined && previous !== left) {
        element.animate([{ transform: `translateX(${previous - left}px)` }, { transform: "none" }],
          { duration: 360, easing: "cubic-bezier(.22,1.22,.36,1)" });
      }
    }
    pinPositions.current = next;
  }, [profile.pins, tab, reduced]);

  function togglePin(person: Person, specific = false) {
    if (!dialable(person.number)) { notify("Этот номер нельзя закрепить", true); return; }
    const key = person.contactId === null ? person.key
      : specific ? `${person.key}:number:${cleanNumber(person.number)}` : person.key;
    const exists = profile.pins.some(pin => pin.id === key);
    void invoke("voks_pin_toggle", {
      request: { contactId: person.contactId, name: person.name, number: person.number, specificNumber: specific },
    }).then(() => notify(exists ? "Закреп удалён" : "Добавлено в избранное", false, false)).catch(report);
  }
  const movePin = (id: string, index: number) => { void invoke("voks_pin_move", { id, index }).catch(report); };

  function context(person: Person, event: MouseEvent) {
    event.preventDefault();
    event.stopPropagation();
    sound("menu_open");
    menuFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const rect = event.currentTarget.getBoundingClientRect();
    setMenu({ person, x: Math.max(8, Math.min(event.clientX || rect.left, innerWidth - 238)),
      y: Math.max(8, Math.min(event.clientY || rect.bottom, innerHeight - 208)) });
  }
  function closeMenu() {
    if (!menu || menu.closing) return;
    sound("menu_close");
    setMenu({ ...menu, closing: true });
    clearTimeout(timers.current.menu);
    timers.current.menu = window.setTimeout(() => {
      setMenu(undefined);
      if (menuFocus.current?.isConnected) menuFocus.current.focus({ preventScroll: true });
    }, reduced ? 0 : 150);
  }
  useEffect(() => {
    if (menu && !menu.closing) menuRef.current?.querySelector("button")?.focus({ preventScroll: true });
  }, [menu?.person.key, menu?.closing]);

  function chooseAvatar(person: Person) {
    cropPerson.current = person;
    cropInput.current?.click();
  }
  async function paste() {
    try { setNumber(await invoke<string>("phone_clipboard_number")); dialInput.current?.focus(); }
    catch (error) { report(error); }
  }

  const history = useMemo(() => profile.history.filter(entry => entry.endedAt || entry.state === "DISCONNECTED" || entry.state === "ERROR")
    .sort((a, b) => b.createdAt - a.createdAt), [profile.history]);
  const visibleHistory = history.filter(entry => {
    const selected = (["", "in", "out", "miss"] as const)[filter];
    const term = search.trim().toLocaleLowerCase();
    return (!selected || kind(entry) === selected) && (!term || `${entry.name ?? ""} ${entry.number ?? ""}`.toLocaleLowerCase().includes(term)
      || (cleanNumber(term) && cleanNumber(entry.number ?? "").includes(cleanNumber(term))));
  });
  const records = (historyId?: string) => profile.recordings.filter(entry => entry.callId === historyId && entry.state !== "writing");
  const names = ["Телефон", "Контакты", "Клавиатура", "История", "Настройки"];
  const connection = agent
    ? agent.shizukuReady ? "Телефон подключён" : "Shizuku не запущен"
    : phone.connectionState === "PAIR_REQUIRED" ? "Сопрячь телефон"
    : phone.connectionState === "RECONNECTING" ? "Переподключение…" : "Нет связи";

  function callButton(person: Person) {
    return <IconButton icon="phone" label={`Позвонить: ${person.name}`} className="cbk"
      disabled={!canDial || !dialable(person.number)} onClick={() => { void dial(person); }} />;
  }
  function recentRow(entry: HistoryEntry) {
    const person = resolve(entry.number ?? "", entry.name);
    const type = kind(entry);
    const elapsed = entry.connectedAt && entry.endedAt ? Math.max(0, entry.endedAt - entry.connectedAt) / 1000 : 0;
    const available = records(entry.id);
    return <div key={entry.id} className="row tap" onContextMenu={event => context(person, event)}>
      <button className="contact-main" onClick={() => showPerson({ person, historyId: entry.id })}>
        <Av person={person} /><span className="fl"><b className={type === "miss" ? "red" : ""}>{person.name}</b>
        <small><I name={type === "out" ? "arrowout" : "arrowin"} /> {labels[type]}{elapsed > 0 ? ` · ${duration(elapsed)}` : ""}</small></span>
      </button>
      {available.length > 0 && <IconButton icon="play" label="Прослушать запись" className="small-btn lnk"
        onClick={() => setPlayer({ entry: available[0], person })} />}
      <small className="history-time" aria-label={new Date(entry.createdAt).toLocaleString("ru-RU")}>{when(entry.createdAt)}</small>
      {callButton(person)}
    </div>;
  }
  const searchBox = (label: string) => <div className="srch"><I name="search" />
    <input aria-label={label} placeholder={label} value={search} maxLength={100} onChange={event => setSearch(event.currentTarget.value)} />
    {search && <IconButton icon="close" label="Очистить поиск" onClick={() => setSearch("")} />}
  </div>;

  const selected = detail && { ...detail.person, avatar: profile.avatars[detail.person.key]
    ? personFor(detail.person.number, detail.person.name, profile, detail.person.contactId === null ? undefined
      : { id: detail.person.contactId, numbers: detail.person.numbers }).avatar : undefined };
  const active = visual ?? draftCall;
  const activePerson = visual ? caller(visual, profile) : opening;

  return <div className={`app${dark ? "" : " light"}${reduced ? " reduced" : ""}${profile.prefs.liteUi ? " lite-ui" : ""}${isNative ? " desktop-app" : ""}`}>
    <GlassDefinitions />
    <TitleBar phoneModel={agent?.model} onError={report} />
    <main ref={main} className={`scr page-${tab}`} style={{ "--dir": direction } as CSSProperties}
      key={detail?.person.key ?? (dev ? "developer" : tab)}>
      {!selected && <div className="top"><h1>{dev ? "Для разработчиков" : names[tab]}</h1>
        <div className="top-tools">
          {tab === 0 && !detail && <button className="quick-dial glass" aria-label="Набрать номер" onClick={() => navigate(2)}>
            <I name="grid" /><span>Набрать номер</span></button>}
          <button className="conn" onClick={() => navigate(4)} aria-label={`${connection}. Настройки связи`}>
            <span className={`dot${agent?.shizukuReady ? "" : " warn"}`} />{connection}</button>
        </div>
      </div>}
      {data.initializationError && <p className="note red" role="alert">{errorText(data.initializationError)}</p>}
      {profile.error && <p className="note red" role="alert">{errorText(profile.error)}</p>}
      {ring && !active && <div className="row glass main-ringing">
        <Av person={caller(ring, profile)} size={40} /><span className="fl"><b>{caller(ring, profile).name}</b><small>Входящий вызов</small></span>
        <IconButton icon="phone" label="Отклонить" className="rb" disabled={busy} onClick={() => { void perform({ type: "CALL_REJECT", callId: ring.callId }); }} />
        <IconButton icon="phone" label="Принять" className="gb" disabled={busy} onClick={() => { void perform({ type: "CALL_ANSWER", callId: ring.callId }); }} />
      </div>}
      {selected ? <>
        <IconButton icon="back" label="Назад" className="back glass" onClick={() => showPerson(undefined)} />
        <div className="hd"><div className="hero-avatar"><Av person={selected} size={120} /></div>
          <h1>{selected.name}</h1>{selected.number && <span className="v">{selected.number}</span>}
          <div className="detail-actions">
            <button className="detail-action" disabled={!canDial || !dialable(selected.number)} onClick={() => { void dial(selected); }}><I name="phone" />Позвонить</button>
            <button className="detail-action" disabled={!dialable(selected.number)} onClick={() => togglePin(selected)}><I name="pin" />
              {profile.pins.some(pin => pin.id === selected.key) ? "Открепить" : "Закрепить"}</button>
            <button className="detail-action" disabled={!dialable(selected.number) && selected.contactId === null}
              onClick={() => chooseAvatar(selected)}><I name="image" />Аватар</button>
          </div>
        </div>
        <h2 className="sh">Контакт</h2><div className="list s">
          {selected.numbers.map((item, index) => {
            const person = { ...selected, number: item };
            const id = person.contactId === null ? person.key : `${person.key}:number:${cleanNumber(item)}`;
            return <div className="row" key={item}><span className="fl">{index ? "Дополнительный номер" : "Телефон"}</span>
              <IconButton icon="pin" label={profile.pins.some(pin => pin.id === id) ? "Открепить номер" : "Закрепить номер"}
                className={`small-btn${profile.pins.some(pin => pin.id === id) ? " lnk" : ""}`} onClick={() => togglePin(person, true)} />
              <button className="lnk" disabled={!canDial || !dialable(item)} onClick={() => { void dial(person); }}>{item}</button></div>;
          })}
          <div className="row"><span className="fl">Изменить аватар</span>
            <button className="lnk" disabled={!dialable(selected.number) && selected.contactId === null}
              onClick={() => chooseAvatar(selected)}>Выбрать фото</button></div>
          {selected.avatar && <div className="row"><span className="fl">Удалить аватар</span>
            <button className="red" onClick={() => confirm("Удалить аватар", "Будут показаны инициалы контакта.", () => {
              void invoke("voks_avatar_remove", { key: selected.key }).catch(report);
            }, "Удалить")}>Удалить</button></div>}
        </div>
        {!!records(detail?.historyId).length && <><h2 className="sh">Записи разговора</h2>
          <div className="list s">{records(detail?.historyId).map(entry => <div className="row" key={entry.id}>
            <span className="fl">{entry.format.toUpperCase()} · {duration(entry.durationMs / 1000)}<small>{entry.issue ? errorText(entry.issue) : when(entry.startedAt)}</small></span>
            <IconButton icon="play" label="Открыть запись" className="small-btn lnk" onClick={() => setPlayer({ entry, person: selected })} />
          </div>)}</div></>}
        <h2 className="sh">Недавние вызовы</h2>
        <div className="list">
          {(() => {
            const matches = history.filter(entry => selected.numbers.some(number => cleanNumber(number) === cleanNumber(entry.number ?? "")));
            return matches.length ? matches.slice(0, 5).map(recentRow) : <div className="row v">Нет вызовов</div>;
          })()}
        </div>
      </> : tab === 0 ? <>
        <div className="home-toolbar"><span>Избранное</span>
          {profile.pins.length > 0 && <button className="lnk" onClick={() => setEditing(!editing)}>{editing ? "Готово" : "Изменить"}</button>}</div>
        <div className={`pins${editing ? " editing" : ""}`} ref={pinsRoot}>
          {profile.pins.map((pin, index) => {
            const person = pinPerson(pin);
            return <div key={pin.id} className="pin-wrap" data-pin-id={pin.id} draggable={editing}
              style={{ "--order": index } as CSSProperties}
              onDragStart={event => { dragPin.current = pin.id; event.dataTransfer.effectAllowed = "move"; event.dataTransfer.setData("text/plain", pin.id); }}
              onDragOver={event => { if (editing && dragPin.current) event.preventDefault(); }}
              onDrop={event => { event.preventDefault(); if (dragPin.current) movePin(dragPin.current, index); dragPin.current = undefined; }}
              onDragEnd={() => { dragPin.current = undefined; }}>
              <button className="pin" onContextMenu={event => context(person, event)} onClick={() => showPerson({ person })}>
                <Av person={person} size={78} /><span>{person.name}</span></button>
              {!editing ? <IconButton icon="phone" label={`Позвонить: ${person.name}`} className="pin-call"
                disabled={!canDial || !dialable(person.number)} onClick={() => { void dial(person); }} /> : <div className="pin-edit" aria-label={`Порядок: ${person.name}`}>
                <IconButton icon="back" label="Переместить влево" disabled={index === 0} onClick={() => movePin(pin.id, index - 1)} />
                <IconButton icon="close" label="Убрать закреп" onClick={() => { void invoke("voks_pin_remove", { id: pin.id }).catch(report); }} />
                <IconButton icon="chev" label="Переместить вправо" disabled={index + 1 >= profile.pins.length} onClick={() => movePin(pin.id, index + 1)} />
              </div>}
            </div>;
          })}
          <button className="pin" onClick={() => navigate(1)}><span className="av addpin"><I name="plus" /></span><span>Добавить</span></button>
        </div>
        <div className="home-toolbar recent-heading"><span>Недавние</span><button className="lnk" onClick={() => navigate(3)}>Все <I name="chev" /></button></div>
        <div className="list">{history.length ? history.slice(0, 5).map(recentRow) : <div className="row v">Недавние вызовы появятся здесь</div>}</div>
      </> : tab === 1 ? <>
        {searchBox("Поиск контактов")}
        <div className="list">
          {people.map(person => <div key={person.key} className="row tap" onContextMenu={event => context(person, event)}>
            <button className="contact-main" onClick={() => showPerson({ person })}><Av person={person} />
              <span className="fl"><b>{person.name}</b><small>{person.number}{person.numbers.length > 1 ? ` · +${person.numbers.length - 1}` : ""}</small></span></button>
            <IconButton icon="more" label={`Действия: ${person.name}`} className="small-btn" onClick={event => context(person, event)} />
            <IconButton icon="pin" label={profile.pins.some(pin => pin.id === person.key) ? "Открепить" : "Закрепить"}
              className={`small-btn${profile.pins.some(pin => pin.id === person.key) ? " lnk" : ""}`} onClick={() => togglePin(person)} />
            {callButton(person)}
          </div>)}
          {!agent?.contactsPermission && <div className="row v">{agent ? "Разрешите доступ к контактам в VOKS Agent." : "Подключите телефон, чтобы открыть контакты."}</div>}
          {contacts.error && <div className="row red" role="alert">{contacts.error}</div>}
          {contacts.busy && <div className="row v" role="status">Загружаем контакты…</div>}
          {!contacts.busy && !contacts.error && agent?.contactsPermission && !people.length && <div className="row v">Контакты не найдены</div>}
          {contacts.next !== null && <button className="row lnk" disabled={contacts.busy} onClick={contacts.more}>Показать ещё</button>}
        </div>
      </> : tab === 2 ? <>
        <div className="kp">
          <input ref={dialInput} type="tel" className="num" aria-label="Номер телефона" placeholder="Введите номер"
            autoComplete="off" maxLength={25} value={number} onChange={event => setNumber(event.currentTarget.value)}
            onKeyDown={event => { if (event.key === "Enter" && !event.repeat) { event.preventDefault(); void dial(resolve(number)); } }} />
          <div className="ph">{dialable(number) && <button className="lnk" onClick={() => togglePin(resolve(number), true)}>
            <I name="pin" /> Закрепить номер</button>}</div>
          <Keypad onKey={press} highlighted={keyFlash} />
          <div className="kb"><IconButton icon="plus" label="Вставить номер" className="bs" onClick={() => { void paste(); }} />
            <IconButton icon="phone" label="Позвонить" className="callb" disabled={!canDial || !dialable(number)}
              onClick={() => { void dial(resolve(number)); }} />
            <IconButton icon="delete" label="Удалить символ" className="bs" onClick={() => setNumber(old => old.slice(0, -1))} /></div>
          <button className="lnk" onClick={() => setNumber(value => value.startsWith("+") ? value : `+${value}`)}>+ Международный номер</button>
          {agent && agent.simAccounts.length > 1 && <LiquidSelect label="SIM-карта" value={settings?.preferredSim ?? ""}
            options={agent.simAccounts.map(sim => ({ value: sim.id, label: sim.label }))} placeholder="Выберите SIM-карту"
            onChange={preferredSim => { void changeSettings({ preferredSim }).catch(report); }} />}
        </div>
      </> : tab === 3 ? <>
        {searchBox("Поиск по истории")}
        <Seg items={["Все", "Входящие", "Исходящие", "Пропущенные"]} label="Тип вызова" value={filter} onChange={setFilter} />
        <div className="list history-list">{visibleHistory.length ? visibleHistory.map(recentRow) : <div className="row v">Нет вызовов</div>}</div>
        <p className="foot">{source}</p>
      </> : dev ? <>
        <IconButton icon="back" label="Вернуться в настройки" className="back glass" onClick={() => setDev(false)} />
        <DeveloperTools phone={phone} />
      </> : <SettingsView data={data} notify={notify} confirm={confirm} updates={updates} onDeveloper={() => setDev(true)} />}
    </main>
    <nav className="nav glass rf" aria-label="Навигация" style={{ "--i": tab } as CSSProperties}
      onPointerMove={event => {
        const box = event.currentTarget.getBoundingClientRect();
        event.currentTarget.style.setProperty("--px", `${event.clientX - box.left}px`);
        event.currentTarget.style.setProperty("--py", `${event.clientY - box.top}px`);
      }}>
      <span className="ind" aria-hidden="true"><i /></span>
      {tabs.map(([icon, label], index) => <button key={label} className={index === tab ? "on" : ""}
        aria-current={index === tab ? "page" : undefined} onClick={() => navigate(index)}><I name={icon} />{label}</button>)}
    </nav>
    {active && activePerson && <CallScreen call={active} person={activePerson} data={data} perform={perform} notify={notify}
      minimized={minimized} setMinimized={setMinimized} exiting={exiting} recovering={restoring}
      reduced={reduced} busy={busy} />}
    {menu && <><div className="mb" onPointerDown={closeMenu} /><div className={`menu glass${menu.closing ? " out" : ""}`}
      ref={menuRef} role="menu" aria-label={`Действия: ${menu.person.name}`} style={{ left: menu.x, top: menu.y }}
      onKeyDown={event => {
        if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
        const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not([disabled])")];
        const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
        const position = event.key === "Home" ? 0 : event.key === "End" ? buttons.length - 1
          : (index + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
        event.preventDefault(); buttons[position]?.focus();
      }}>
      <button role="menuitem" onClick={() => showPerson({ person: menu.person })}>Открыть контакт</button>
      <button role="menuitem" disabled={!dialable(menu.person.number)} onClick={() => { togglePin(menu.person); closeMenu(); }}>
        {profile.pins.some(pin => pin.id === menu.person.key) ? "Открепить" : "Закрепить"}
      </button>
      <button role="menuitem" disabled={!menu.person.number && menu.person.contactId === null}
        onClick={() => { chooseAvatar(menu.person); closeMenu(); }}>Изменить аватар</button>
      <button role="menuitem" disabled={!canDial || !dialable(menu.person.number)} onClick={() => { void dial(menu.person); }}>Позвонить</button>
    </div></>}
    {crop && <Sheet title="Настройка аватара" close={() => setCrop(undefined)} reduced={reduced}>
      <AvatarCrop {...crop} close={() => setCrop(undefined)} notify={notify} />
    </Sheet>}
    {player && !confirmation && <Sheet title="Запись разговора" close={() => setPlayer(undefined)} reduced={reduced}>
      <RecordingPlayer {...player} close={() => setPlayer(undefined)} notify={notify} confirm={confirm} />
    </Sheet>}
    {confirmation && <Sheet title={confirmation.title} close={() => setConfirmation(undefined)} reduced={reduced}>
      <p className="dialog-message">{confirmation.text}</p><div className="br">
        <button className="lnk" onClick={() => setConfirmation(undefined)}>Отмена</button>
        <button className="lnk" onClick={() => { confirmation.action(); setConfirmation(undefined); }}>{confirmation.button}</button>
      </div>
    </Sheet>}
    <input ref={cropInput} type="file" accept="image/jpeg,image/png,image/webp,image/gif" hidden
      onChange={event => {
        const file = event.currentTarget.files?.[0];
        if (file && cropPerson.current) {
          if (!["image/jpeg", "image/png", "image/webp", "image/gif"].includes(file.type) || file.size > 15 * 1024 * 1024) {
            notify("Выберите JPG, PNG, GIF или WebP до 15 МБ", true);
          } else setCrop({ person: cropPerson.current, file });
        }
        event.currentTarget.value = "";
      }} />
    {toast && <div className={`toast glass${toast.error ? " toast-error" : ""}`} role={toast.error ? "alert" : "status"}>{toast.text}</div>}
  </div>;
}
