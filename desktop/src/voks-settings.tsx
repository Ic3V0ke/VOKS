import { useEffect, useState } from "react";
import { LiquidSelect } from "./liquid-select";
import type { Endpoint } from "./endpoints";
import { errorText, micDefaults } from "./phone";
import { Group, I, Seg, Setting, Slider, Toggle } from "./ui-kit";
import { changeMicProcessing, changePrefs, changeSettings, invoke, refreshDevices, refreshNetwork, refreshStartup } from "./voks-api";
import type { Prefs, Startup, useVoks } from "./voks-api";
import { SoundSettings } from "./sound-settings";
import { HotkeySettings } from "./hotkey-settings";
import { MicrophoneTest } from "./microphone-test";
import { UpdateSettings } from "./update-settings";

type Store = ReturnType<typeof useVoks>;
export type Confirm = (title: string, text: string, action: () => void, button?: string) => void;
export type Notice = (text: string, error?: boolean) => void;

const themes = ["dark", "light", "system"] as const;
const formats = ["wav", "flac"] as const;
const incomingSpeeds = [50, 75, 100, 125, 150] as const;
type Display = { id: string; name: string; width: number; height: number; primary: boolean };

function options(devices: Endpoint[], id: string | null) {
  return [
    { value: "", label: "По умолчанию" },
    ...(id && !devices.some(device => device.id === id)
      ? [{ value: id, label: "Устройство недоступно", disabled: true }] : []),
    ...devices.map(device => ({ value: device.id, label: device.name + (device.isDefault ? " (по умолчанию)" : "") })),
  ];
}

export function AudioSettings({ data, notify, inCall = false }: { data: Store; notify: Notice; inCall?: boolean }) {
  const { settings, endpoints } = data;
  const error = (reason: unknown) => notify(errorText(reason), true);
  if (!settings) return <div className="row v" role="status">Загружаем настройки звука…</div>;
  const processing = settings.micProcessing;
  const update = (edit: Partial<typeof processing>) => { void changeMicProcessing(edit).catch(error); };
  const audioLive = data.phone.audio?.phase === "RUNNING";
  const testDevice = settings.inputId
    ? endpoints.inputs.find(input => input.id === settings.inputId)
    : endpoints.inputs.find(input => input.isDefault);
  return <>
    <Setting label="Микрофон">
      <LiquidSelect label="Микрофон" value={settings.inputId ?? ""} options={options(endpoints.inputs, settings.inputId)}
        onChange={inputId => { void changeSettings({ inputId: inputId || null }).catch(error); }} />
    </Setting>
    <Setting label="Наушники">
      <LiquidSelect label="Наушники" value={settings.outputId ?? ""} options={options(endpoints.outputs, settings.outputId)}
        onChange={outputId => { void changeSettings({ outputId: outputId || null }).catch(error); }} />
    </Setting>
    <Setting label="Громкость звука">
      <Slider label="Громкость звука" max={200} value={Math.round(settings.rxGain * 100)}
        onCommit={value => { void changeSettings({ rxGain: value / 100 }).catch(error); }} />
    </Setting>
    <Setting label="Громкость микрофона">
      <Slider label="Громкость микрофона" max={200} value={Math.round(settings.txGain * 100)}
        onCommit={value => { void changeSettings({ txGain: value / 100 }).catch(error); }} />
    </Setting>
    <Setting label="Обработка микрофона">
      <Toggle label="Обработка микрофона" value={processing.enabled} onChange={enabled => update({ enabled })} />
    </Setting>
    {processing.enabled && <>
      <Setting label="Шумоподавление RNNoise">
        <Toggle label="Шумоподавление RNNoise" value={processing.denoise} onChange={denoise => update({ denoise })} />
      </Setting>
      <Setting label="Предусиление микрофона">
        <Slider label="Предусиление микрофона" min={-12} max={18} unit=" дБ" value={processing.preampDb}
          onCommit={preampDb => update({ preampDb })} />
      </Setting>
      <Setting label="Пороговый шумовой фильтр">
        <Toggle label="Пороговый шумовой фильтр" value={processing.gate} onChange={gate => update({ gate })} />
      </Setting>
      {processing.gate && <Setting label="Порог шумового фильтра">
        <Slider label="Порог шумового фильтра" min={-70} max={-20} unit=" дБFS" value={processing.gateDb}
          onCommit={gateDb => update({ gateDb })} />
      </Setting>}
      <Setting label="Автоматическое усиление">
        <Toggle label="Автоматическое усиление" value={processing.autoGain} onChange={autoGain => update({ autoGain })} />
      </Setting>
    </>}
    {(!inCall || audioLive) && <MicrophoneTest key={testDevice?.id ?? "default"} input={testDevice?.id}
      bridgeLive={audioLive} notify={notify} />}
    {!inCall && <>
      <Setting label="Громкость звонка">
        <Slider label="Громкость звонка" value={Math.round(settings.ringVolume * 100)}
          onCommit={value => { void changeSettings({ ringVolume: value / 100 }).catch(error); }} />
      </Setting>
      <Setting label="Микрофон выключен при старте">
        <Toggle label="Микрофон выключен при старте" value={!settings.micOnStart}
          onChange={value => { void changeSettings({ micOnStart: !value }).catch(error); }} />
      </Setting>
      <Setting label="Устройства звука">
        <button className="lnk" onClick={() => { void refreshDevices().catch(error); }}>Обновить</button>
      </Setting>
      <Setting label="Сброс настроек звука">
        <button className="lnk" type="button" onClick={() => {
          void changeSettings({ inputId: null, outputId: null, rxGain: 1, txGain: 1, ringVolume: 0.6,
            micOnStart: false, micProcessing: micDefaults }).then(() => notify("Настройки звука сброшены")).catch(error);
        }}>Сбросить</button>
      </Setting>
    </>}
  </>;
}

function ConnectionSettings({ data, notify, confirm }: { data: Store; notify: Notice; confirm: Confirm }) {
  const { phone, network, settings } = data;
  const [address, setAddress] = useState("");
  const [pending, setPending] = useState(false);
  const waiting = ["CONNECTING", "CONFIRM", "WAIT_PHONE"].includes(network?.pair.phase ?? "");
  const agent = phone.agent;
  const error = (reason: unknown) => notify(errorText(reason), true);
  async function send(command: string, args?: Record<string, unknown>, notice?: string) {
    setPending(true);
    try {
      await invoke(command, args);
      await refreshNetwork();
      if (notice) notify(notice);
    } catch (reason) { error(reason); }
    finally { setPending(false); }
  }
  useEffect(() => {
    void refreshNetwork().catch(() => {});
    const timer = window.setInterval(() => { if (!document.hidden) void refreshNetwork().catch(() => {}); }, waiting ? 550 : 1500);
    return () => clearInterval(timer);
  }, [waiting]);

  const status = agent
    ? agent.shizukuReady ? "Подключён" : "Shizuku не запущен"
    : phone.connectionState === "PAIR_REQUIRED" ? "Требуется сопряжение" : "Подключение…";
  return <>
    <Group title="Телефон">
      <Setting label="Подключение" sub={agent?.model}>
        <span className="v">{status}</span>
      </Setting>
      {!agent?.dialerRole && agent && <div className="row note">Назначьте VOKS приложением телефона в Agent.</div>}
      {!agent?.phonePermission && agent && <div className="row note">Разрешите телефонию в VOKS Agent.</div>}
      {agent && !agent.shizukuReady && <div className="row note">Для звука на ПК запустите Shizuku на телефоне.</div>}
      {settings && <>
        <Setting label="Автоматический аудиомост">
          <Toggle label="Автоматический аудиомост" value={settings.autoBridge}
            onChange={autoBridge => { void changeSettings({ autoBridge }).catch(error); }} />
        </Setting>
        <Setting label="Переносить принятый на телефоне вызов на ПК">
          <Toggle label="Переносить принятый на телефоне вызов на ПК" value={settings.autoPhoneCalls}
            onChange={autoPhoneCalls => { void changeSettings({ autoPhoneCalls }).catch(error); }} />
        </Setting>
        <Setting label="Восстанавливать звук после обрыва">
          <Toggle label="Восстанавливать звук после обрыва" value={settings.resumeAudio}
            onChange={resumeAudio => { void changeSettings({ resumeAudio }).catch(error); }} />
        </Setting>
        {Boolean(agent?.simAccounts.length) && <Setting label="SIM-карта для вызовов">
          <LiquidSelect label="SIM-карта для вызовов" value={settings.preferredSim ?? ""}
            options={[{ value: "", label: "Выбирать автоматически" }, ...agent!.simAccounts.map(sim => ({ value: sim.id, label: sim.label }))]}
            onChange={preferredSim => { void changeSettings({ preferredSim: preferredSim || null }).catch(error); }} />
        </Setting>}
      </>}
    </Group>
    <Group title="Сопряжение и связь">
      <div className="row note">{network?.paired
        ? "Телефон сопряжён. VOKS подключается автоматически."
        : "В VOKS Agent нажмите «Сопрячь с ПК по Wi-Fi» и выберите телефон здесь."}</div>
      {!network?.paired && !waiting && network?.phones.map(peer => <Setting key={peer.id + peer.address}
        label={peer.name || "VOKS Agent"} sub={peer.address}>
        <button className="lnk" disabled={pending} onClick={() => { void send("network_pair", { address: peer.address }); }}>Сопрячь</button>
      </Setting>)}
      {network?.pair.phase === "CONNECTING" && <div className="row note" role="status">Устанавливается защищённое соединение…</div>}
      {network?.pair.code && <div className="row pairing-code">
        <span className="fl">Проверьте весь код на обоих устройствах<output>{network.pair.code}</output></span>
        {network.pair.phase === "CONFIRM" && <button className="lnk" onClick={() => { void send("network_confirm", { allow: true }); }}>Код совпадает</button>}
        <button className="red" onClick={() => { void send("network_confirm", { allow: false }); }}>Отмена</button>
      </div>}
      {!waiting && <div className="row folder-row">
        <label className="fl">Адрес из VOKS Agent
          <input className="voks-input" aria-label="Адрес из VOKS Agent" value={address} autoComplete="off"
            spellCheck={false} onChange={event => setAddress(event.currentTarget.value)}
            placeholder="192.0.2.20:54725" />
        </label>
        <button className="lnk" disabled={pending || !address.trim()} onClick={() => {
          void send(network?.paired ? "network_set_address" : "network_pair", { address }, network?.paired ? "Адрес сохранён" : undefined);
        }}>{network?.paired ? "Обновить адрес" : "Сопрячь по адресу"}</button>
      </div>}
      {network?.paired && <Setting label="Доверенный телефон">
        <button className="red" onClick={() => confirm("Забыть телефон", "Для нового сопряжения отзовите доверие к ПК в VOKS Agent.", () => {
          void send("network_forget");
        }, "Забыть")}>Забыть</button>
      </Setting>}
      {(network?.pair.error || network?.error) && <div className="row note red" role="alert">{errorText(network.pair.error || network.error)}</div>}
    </Group>
  </>;
}

export function SettingsView({ data, notify, confirm, updates, onDeveloper }: {
  data: Store; notify: Notice; confirm: Confirm; updates: Parameters<typeof UpdateSettings>[0]["info"]; onDeveloper: () => void;
}) {
  const { profile, startup } = data;
  const { prefs } = profile;
  const [choosing, setChoosing] = useState(false);
  const [displays, setDisplays] = useState<Display[]>([]);
  const [displayError, setDisplayError] = useState(false);
  const report = (error: unknown) => notify(errorText(error), true);
  const preference = <K extends keyof Prefs,>(key: K, value: Prefs[K]) => { void changePrefs({ [key]: value }).catch(report); };
  const toggle = (label: string, key: "reduceMotion" | "liteUi" | "closeToTray" | "notifications" | "resumeRecording" | "nameRecordings" | "incomingAnimation") =>
    <Setting label={label}><Toggle label={label} value={prefs[key]} onChange={value => preference(key, value)} /></Setting>;

  useEffect(() => {
    let active = true;
    const refresh = () => { void invoke<Display[]>("voks_incoming_monitors").then(items => {
      if (active) { setDisplays(items); setDisplayError(false); }
    }).catch(() => { if (active) setDisplayError(true); }); };
    refresh();
    window.addEventListener("focus", refresh);
    return () => { active = false; window.removeEventListener("focus", refresh); };
  }, []);

  async function setStartup(next: Startup) {
    try { await invoke("desktop_set_startup", next); await refreshStartup(); }
    catch (error) { report(error); }
  }
  async function chooseFolder() {
    setChoosing(true);
    try { if (await invoke<boolean>("voks_record_pick_folder")) notify("Папка для записей сохранена"); }
    catch (error) { report(error); }
    finally { setChoosing(false); }
  }

  return <>
    <Group title="Оформление">
      <Setting label="Тема"><Seg items={["Тёмная", "Светлая", "Системная"]} label="Тема"
        value={themes.indexOf(prefs.theme)} onChange={index => preference("theme", themes[index])} /></Setting>
      {toggle("Уменьшение движения", "reduceMotion")}
      {toggle("Облегчённые эффекты", "liteUi")}
    </Group>
    <Group title="Звук"><AudioSettings data={data} notify={notify} /></Group>
    <SoundSettings notify={notify} />
    <HotkeySettings notify={notify} />
    <ConnectionSettings data={data} notify={notify} confirm={confirm} />
    <Group title="Входящие звонки">
      {toggle("Анимация Liquid Arrival", "incomingAnimation")}
      <Setting label="Скорость анимации">
        <LiquidSelect label="Скорость анимации" value={String(prefs.incomingSpeed ?? 100)} disabled={!prefs.incomingAnimation}
          options={incomingSpeeds.map(speed => ({ value: String(speed), label: `${speed / 100}×` }))}
          onChange={value => {
            const speed = incomingSpeeds.find(item => String(item) === value);
            if (speed) preference("incomingSpeed", speed);
          }} />
      </Setting>
      <Setting label="Монитор" sub={displayError ? "Не удалось получить список мониторов" : undefined}>
        <LiquidSelect label="Монитор входящего звонка" value={prefs.incomingMonitor ?? ""}
          options={[{ value: "", label: "Основной монитор" },
            ...(prefs.incomingMonitor && !displays.some(display => display.id === prefs.incomingMonitor)
              ? [{ value: prefs.incomingMonitor, label: "Монитор отключён", disabled: true }] : []),
            ...displays.map((display, index) => ({ value: display.id,
              label: `${index + 1} · ${display.name} (${display.width} × ${display.height})${display.primary ? " · основной" : ""}` }))]}
          onChange={value => preference("incomingMonitor", value || null)} />
      </Setting>
      <Setting label="Предпросмотр уведомления">
        <button type="button" className="lnk" onClick={() => { void invoke("voks_incoming_preview").catch(report); }}>Показать</button>
      </Setting>
    </Group>
    <Group title="Запись разговоров">
      <Setting label="Автоматическая запись" sub={profile.recordingFolder ? undefined : "Сначала выберите папку"}>
        <Toggle label="Автоматическая запись" value={prefs.autoRecord} disabled={!profile.recordingFolder}
          onChange={value => {
            if (value) confirm("Автоматическая запись",
              "VOKS будет сохранять разговоры со звуком на ПК в выбранную папку. Сообщайте собеседникам о записи, если этого требует применимое законодательство.",
              () => preference("autoRecord", true), "Включить");
            else preference("autoRecord", false);
          }} />
      </Setting>
      <Setting label="Формат">
        <Seg items={["WAV", "FLAC"]} label="Формат записи" value={formats.indexOf(prefs.recordingFormat)}
          onChange={index => preference("recordingFormat", formats[index])} />
      </Setting>
      <div className="row folder-row">
        <span className="fl">Папка для записей<small>Только локальное хранение</small>
          <span className="folder-path">{profile.recordingFolder?.replace(/^\\\\\?\\/, "") || "Папка не выбрана"}</span>
        </span>
        <button className="lnk" disabled={choosing} onClick={() => { void chooseFolder(); }}><I name="folder" /> Выбрать</button>
      </div>
      <Setting label="Открыть папку">
        <button className="lnk" disabled={!profile.recordingFolder}
          onClick={() => { void invoke("voks_record_open", { id: null, folder: true }).catch(report); }}>Открыть <I name="chev" /></button>
      </Setting>
      {toggle("Добавлять имя или номер в название файла", "nameRecordings")}
      {toggle("Возобновлять запись того же вызова после обрыва", "resumeRecording")}
      <div className="row note">Соблюдайте применимое законодательство и уведомляйте собеседников о записи, если это требуется.</div>
    </Group>
    <Group title="Общие">
      {startup && <>
        <Setting label="Автозапуск Windows">
          <Toggle label="Автозапуск Windows" value={startup.enabled} onChange={enabled => { void setStartup({ ...startup, enabled }); }} />
        </Setting>
        <Setting label="Запускать в трее">
          <Toggle label="Запускать в трее" disabled={!startup.enabled} value={startup.minimized}
            onChange={minimized => { void setStartup({ ...startup, minimized }); }} />
        </Setting>
      </>}
      {toggle("Сворачивать в трей", "closeToTray")}
      {toggle("Уведомления", "notifications")}
    </Group>
    <UpdateSettings automatic={prefs.autoCheckUpdates} info={updates} notify={notify} />
    <div className="list s"><button className="row tap" onClick={onDeveloper}>
      <span className="fl">Для разработчиков</span><I name="chev" />
    </button></div>
  </>;
}
