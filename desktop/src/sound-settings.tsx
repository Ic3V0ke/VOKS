import { useEffect, useState } from "react";
import { LiquidSelect } from "./liquid-select";
import { Group, I, Setting, Slider, Toggle } from "./ui-kit";
import { invoke } from "./voks-api";
import type { Notice } from "./voks-settings";

type SoundLibrary = {
  enabled: boolean;
  volume: number;
  assignments: Record<string, string>;
  events: { id: string; label: string; defaultClip: string }[];
  clips: { id: string; title: string; pack: string; file: string }[];
};

type Edit = { enabled?: boolean; volume?: number; resetAssignments?: boolean; event?: string; clip?: string };

const errors: Record<string, string> = {
  SOUND_BUSY: "Звуки сейчас заняты. Повторите попытку",
  SOUND_NO_OUTPUT: "Устройство воспроизведения недоступно",
  SOUND_UNKNOWN: "Выберите звук из библиотеки",
  SOUND_MISSING: "Файл звука недоступен",
  SOUND_FORMAT: "Выберите поддерживаемый WAV, OGG или MP3",
  SOUND_TOO_LARGE: "Файл должен занимать до 8 МБ",
  SOUND_TOO_LONG: "Длительность звука должна быть до 30 секунд",
  SOUND_LIBRARY_FULL: "В библиотеке уже 32 пользовательских звука",
  SOUND_IMPORT_WRITE: "Не удалось сохранить звуковой файл",
};

export function SoundSettings({ notify }: { notify: Notice }) {
  const [library, setLibrary] = useState<SoundLibrary>();
  const [loadError, setLoadError] = useState(false);
  const [event, setEvent] = useState("button");
  const [draft, setDraft] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [credits, setCredits] = useState(false);
  const [licenses, setLicenses] = useState<[string, string][]>();
  const report = (error: unknown) => notify(errors[String(error)] || "Не удалось обновить настройки звуков", true);

  useEffect(() => {
    let active = true;
    void invoke<SoundLibrary>("voks_sounds")
      .then(data => { if (active) setLibrary(data); })
      .catch(() => { if (active) setLoadError(true); });
    return () => { active = false; };
  }, []);

  async function save(change: Edit, message?: string) {
    setBusy(true);
    try {
      setLibrary(await invoke<SoundLibrary>("voks_sound_update", { change }));
      if (change.event || change.resetAssignments) setDraft(undefined);
      if (message) notify(message);
    } catch (error) { report(error); }
    finally { setBusy(false); }
  }

  async function importFile() {
    setBusy(true);
    try {
      const imported = await invoke<[SoundLibrary, string] | null>("voks_sound_import");
      if (imported) {
        setLibrary(imported[0]);
        setDraft(imported[1]);
        notify("Звук добавлен в библиотеку");
      }
    } catch (error) { report(error); }
    finally { setBusy(false); }
  }

  if (!library) return <Group title="Звуки интерфейса"><div className="row v" role="status">
    {loadError ? "Библиотека звуков недоступна" : "Загружаем библиотеку…"}
  </div></Group>;

  const saved = library.assignments[event] ?? "";
  const candidate = draft ?? saved;
  const available = library.clips.some(clip => clip.id === candidate);
  const selected = library.clips.find(clip => clip.id === candidate);
  const options = [
    { value: "", label: "Без звука" },
    ...library.clips.map(clip => ({ value: clip.id, label: clip.title + " · " + clip.pack })),
  ];

  return <Group title="Звуки интерфейса">
    <Setting label="Звуки интерфейса и звонков">
      <Toggle label="Звуки интерфейса и звонков" value={library.enabled} disabled={busy}
        onChange={enabled => { void save({ enabled }); }} />
    </Setting>
    <Setting label="Громкость интерфейса">
      <Slider label="Громкость интерфейса" value={library.volume} onCommit={volume => { void save({ volume }); }} />
    </Setting>
    <Setting label="Событие">
      <LiquidSelect label="Звуковое событие" value={event} options={library.events.map(item => ({ value: item.id, label: item.label }))}
        onChange={event => { setEvent(event); setDraft(undefined); }} disabled={busy} />
    </Setting>
    <Setting label="Звук" sub={selected?.file}>
      <LiquidSelect label="Звук события" value={candidate}
        options={candidate && !available ? [...options, { value: candidate, label: "Файл недоступен", disabled: true }] : options}
        onChange={setDraft} disabled={busy} />
    </Setting>
    <Setting label="Предпрослушивание">
      <button type="button" className="lnk" data-sound-silent disabled={busy || !available}
        onClick={() => { void invoke("voks_sound_preview", { event, clip: candidate }).catch(report); }}>
        <I name="play" /> Прослушать
      </button>
    </Setting>
    <Setting label="Назначить выбранный звук">
      <button type="button" className="lnk" disabled={busy || candidate === saved || (!!candidate && !available)}
        onClick={() => { void save({ event, clip: candidate }, "Звук назначен"); }}>Назначить</button>
    </Setting>
    <Setting label="Свой файл" sub="WAV, OGG, OGA, MP3">
      <button type="button" className="lnk" disabled={busy} onClick={() => { void importFile(); }}>Добавить</button>
    </Setting>
    <Setting label="Стандартные назначения звуков">
      <button type="button" className="lnk" disabled={busy}
        onClick={() => { void save({ resetAssignments: true }, "Стандартные звуки восстановлены"); }}>Восстановить</button>
    </Setting>
    <Setting label="Авторы и лицензии">
      <button className="lnk" aria-expanded={credits} onClick={() => {
        if (!credits && !licenses) void invoke<[string, string][]>("voks_sound_licenses").then(setLicenses).catch(report);
        setCredits(value => !value);
      }}>
        {credits ? "Скрыть" : "Показать"}
      </button>
    </Setting>
    {credits && <div className="row note" style={{ display: "block" }}>
      <div>Kenney Interface Sounds и UI Audio · Kenney Vleugels · CC0 1.0</div>
      <div>KDE Ocean · Guilherme Marçal Silva · CC BY-SA 4.0</div>
      {licenses && <div style={{ maxHeight: "12rem", overflowY: "auto", userSelect: "text" }}>
        {licenses.map(([pack, license]) => <section key={pack}>
          <strong>{pack}</strong>
          <p style={{ whiteSpace: "pre-wrap" }}>{license}</p>
        </section>)}
      </div>}
    </div>}
  </Group>;
}
