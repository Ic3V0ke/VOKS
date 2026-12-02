import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { AudioBridge } from "./bridge";
import { EndpointSelect, type Endpoint, type Endpoints } from "./endpoints";
import type { Phone } from "./phone";
import { NetworkDiagnostics } from "./network";
import "./diagnostics.css";

type MeterReading = { running: boolean; receiving: boolean; peak: number };
type Finding = { status: string; detail: string; value?: unknown; exception?: string | null };
type RateTest = { rateHz: number; rx: Finding; tx: Finding };
type Backend = Finding & { endpointTests: RateTest[]; audioTransfer: string };
type AgentReport = {
  observedAtUtc: string;
  userService: Finding & { uid: number | null };
  callState: { audioMode: Finding; telephonyState: Finding };
  direct: Backend;
  redirection: Backend & { isPstnCallAudioInterceptable?: Finding };
};
type AdbReport = {
  adb: { state: string; platformTools: string | null };
  device: { model: string; androidRelease: string; sdk: number; firmware: string; abis: string[]; soc: string } | null;
  shell: { uid: number | null; permissions: Record<string, string> };
  shizuku: { status: string; version: string | null; serverUid: number | null };
  audioPolicy: { telephonyTx: { status: string }; telephonyRx: { status: string }; phoneMode: string | null };
  agent: { status: string; report: AgentReport | null };
  guidance: string[];
  files: { json: string; text: string };
};

const emptyMeter: MeterReading = { running: false, receiving: false, peak: 0 };
const adbStatus: Record<string, string> = {
  CONNECTED: "Подключено",
  ADB_NOT_FOUND: "ADB не найден",
  NO_DEVICE: "Телефон не подключён",
  MULTIPLE_DEVICES: "Найдено несколько подключений",
  UNAUTHORIZED: "Требуется разрешение на телефоне",
  OFFLINE: "Телефон отключился",
  ADB_TIMEOUT: "Тайм-аут ADB",
  ADB_ERROR: "Ошибка ADB",
};

function chooseDevice(devices: Endpoint[], previous: string): string {
  if (devices.some(device => device.id === previous)) return previous;
  return devices.find(device => device.isDefault)?.id ?? devices[0]?.id ?? "";
}

function WindowsPanel() {
  const [devices, setDevices] = useState<Endpoints>({ inputs: [], outputs: [] });
  const [input, setInput] = useState("");
  const [output, setOutput] = useState("");
  const [meter, setMeter] = useState(emptyMeter);
  const [meterBusy, setMeterBusy] = useState(false);
  const [playing, setPlaying] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [audioError, setAudioError] = useState("");

  async function refresh() {
    setScanning(true);
    setAudioError("");
    try {
      const current = await invoke<Endpoints>("audio_endpoints");
      setDevices(current);
      setInput(previous => chooseDevice(current.inputs, previous));
      setOutput(previous => chooseDevice(current.outputs, previous));
    } catch (error) {
      setAudioError(String(error));
    } finally {
      setScanning(false);
    }
  }

  useEffect(() => { void refresh(); }, []);
  useEffect(() => {
    if (!meter.running) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    async function read() {
      try {
        const result = await invoke<MeterReading>("read_meter");
        if (!active) return;
        setMeter(result);
        if (result.running) timer = setTimeout(read, 100);
      } catch (error) {
        if (!active) return;
        setMeter(emptyMeter);
        setAudioError(String(error));
      }
    }
    void read();
    return () => { active = false; clearTimeout(timer); };
  }, [meter.running]);

  async function toggleMeter() {
    setMeterBusy(true);
    setAudioError("");
    try {
      if (meter.running) {
        await invoke("stop_meter");
        setMeter(emptyMeter);
      } else {
        await invoke("start_meter", { deviceId: input });
        setMeter({ ...emptyMeter, running: true });
      }
    } catch (error) {
      setMeter(emptyMeter);
      setAudioError(String(error));
    } finally {
      setMeterBusy(false);
    }
  }

  async function play() {
    setPlaying(true);
    setAudioError("");
    try { await invoke("play_tone", { deviceId: output }); }
    catch (error) { setAudioError(String(error)); }
    finally { setPlaying(false); }
  }

  return (
    <section className="panel" aria-labelledby="windows-title">
      <header className="panel-header">
        <h2 id="windows-title">Аудио Windows</h2>
        <button disabled={scanning || meter.running || meterBusy || playing} onClick={() => void refresh()}>Обновить</button>
      </header>
      <EndpointSelect label="Микрофон" devices={devices.inputs} value={input} disabled={meter.running || meterBusy} select={setInput} />
      <div className="meter-row">
        <meter aria-label="Уровень микрофона" min={0} max={1} value={meter.peak} />
        <span>{meter.receiving ? (meter.peak ? (20 * Math.log10(meter.peak)).toFixed(1) : "−∞") + " dBFS" : "—"}</span>
      </div>
      <button disabled={!input || meterBusy} onClick={() => void toggleMeter()}>
        {meter.running ? "Остановить тест микрофона" : meterBusy ? "Запуск…" : "Проверить микрофон"}
      </button>
      {meter.running && <p className="hint" role="status">{meter.receiving ? "Микрофон активен. Тест остановится при уходе из окна." : "Ожидаю сигнал микрофона…"}</p>}
      <div className="section-rule" />
      <EndpointSelect label="Устройство воспроизведения" devices={devices.outputs} value={output} disabled={playing} select={setOutput} />
      <button disabled={!output || playing} onClick={() => void play()}>{playing ? "Воспроизведение…" : "Воспроизвести сигнал"}</button>
      {audioError && <p className="error" role="alert">{audioError}</p>}
    </section>
  );
}

function CheckStatus({ value }: { value: string }) {
  const appearance = value === "SUPPORTED" || value === "CONNECTED" ? "ok"
    : value === "ERROR" || value === "PERMISSION_DENIED" || value === "UNSUPPORTED" ? "issue" : "neutral";
  return <span className={"status " + appearance}>{adbStatus[value] ?? value}</span>;
}

function BackendResult({ title, result }: { title: string; result: Backend }) {
  return (
    <div className="backend">
      <div className="fact-row"><h3>{title}</h3><CheckStatus value={result.status} /></div>
      {result.endpointTests.length > 0 && (
        <table>
          <thead><tr><th>Гц</th><th>Приём</th><th>Передача</th></tr></thead>
          <tbody>{result.endpointTests.map(rate => (
            <tr key={rate.rateHz}>
              <td>{rate.rateHz}</td>
              <td><span tabIndex={0} data-tip={rate.rx.detail}><CheckStatus value={rate.rx.status} /></span></td>
              <td><span tabIndex={0} data-tip={rate.tx.detail}><CheckStatus value={rate.tx.status} /></span></td>
            </tr>
          ))}</tbody>
        </table>
      )}
    </div>
  );
}

function AndroidPanel({ transport, setTransport }: { transport: string; setTransport: (value: string) => void }) {
  const [report, setReport] = useState<AdbReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const agent = report?.agent.report;

  async function probe() {
    const transportId = transport ? Number(transport) : null;
    if (transportId !== null && (!Number.isInteger(transportId) || transportId < 1 || transportId > 2147483647)) {
      setError("Укажите положительный ID транспорта ADB.");
      return;
    }
    setError("");
    setBusy(true);
    try { setReport(await invoke<AdbReport>("probe_android", { transportId })); }
    catch (reason) { setError(String(reason)); }
    finally { setBusy(false); }
  }

  return (
    <section className="panel" aria-labelledby="android-title">
      <header className="panel-header">
        <h2 id="android-title">Диагностика Android</h2>
        <button className="primary" disabled={busy} onClick={() => void probe()}>{busy ? "Проверяю…" : "Проверить через ADB"}</button>
      </header>
      {error && <p className="error" role="alert">{error}</p>}
      {report ? (
        <>
          <div className="fact-row"><span>ADB {report.adb.platformTools}</span><CheckStatus value={report.adb.state} /></div>
          {report.device && (
            <>
              <div className="device">
                <h3>{report.device.model}</h3>
                <p>Android {report.device.androidRelease}, SDK {report.device.sdk}</p>
                <p>{report.device.firmware} {report.device.soc}</p>
              </div>
              <div className="fact-row"><span>Shizuku {report.shizuku.version}</span><span>{report.shizuku.serverUid === null ? <CheckStatus value={report.shizuku.status} /> : "UID " + report.shizuku.serverUid}</span></div>
              <div className="fact-row"><span>Порт TELEPHONY_TX в Audio Policy</span><CheckStatus value={report.audioPolicy.telephonyTx.status} /></div>
              <div className="fact-row"><span>Порт TELEPHONY_RX в Audio Policy</span><CheckStatus value={report.audioPolicy.telephonyRx.status} /></div>
              {agent ? (
                <>
                  <p className="hint">Отчёт Agent {new Date(agent.observedAtUtc).toLocaleString("ru-RU")}</p>
                  <div className="fact-row"><span>UserService {agent.userService.uid === null ? "" : "(UID " + agent.userService.uid + ")"}</span><CheckStatus value={agent.userService.status} /></div>
                  <div className="fact-row"><span>Состояние звонка в отчёте</span><span>{String(agent.callState.telephonyState.value ?? agent.callState.audioMode.detail)}</span></div>
                  {agent.redirection.isPstnCallAudioInterceptable && (
                    <div className="fact-row">
                      <span>isPstnCallAudioInterceptable()</span>
                      <span>{String(agent.redirection.isPstnCallAudioInterceptable.value ?? agent.redirection.isPstnCallAudioInterceptable.status)}</span>
                    </div>
                  )}
                  <p className="hint">Инициализация аудиообъектов PCM16 mono. Проверка сигнала {agent.direct.audioTransfer}.</p>
                  <BackendResult title="Direct Telephony Routing" result={agent.direct} />
                  <BackendResult title="Call Redirection" result={agent.redirection} />
                </>
              ) : <p className="hint">Запустите диагностику в VOKS Agent, чтобы получить отчёт UserService.</p>}
            </>
          )}
          {report.adb.state !== "CONNECTED" && report.guidance.map(line => <p className="hint" key={line}>{line}</p>)}
          <details>
            <summary>Отчёт JSON</summary>
            <p className="path">{report.files.json}</p>
            <pre>{JSON.stringify(report, null, 2)}</pre>
          </details>
        </>
      ) : <p className="hint">Подключите телефон через беспроводную отладку и запустите проверку.</p>}
      <details open={report?.adb.state === "MULTIPLE_DEVICES" || undefined}>
        <summary>Выбор транспорта ADB</summary>
        <label className="select-field">
          ID транспорта
          <input value={transport} onChange={event => setTransport(event.target.value)} inputMode="numeric" placeholder="Автоматически" />
        </label>
      </details>
    </section>
  );
}


export function DeveloperTools({ phone }: { phone: Phone }) {
  const [transport, setTransport] = useState("");
  return <section className="developer-tools" aria-label="Инструменты разработчика">
    <NetworkDiagnostics phone={phone} transport={transport} setTransport={setTransport} />
    <AudioBridge transport={transport} />
    <div className="workspace"><WindowsPanel /><AndroidPanel transport={transport} setTransport={setTransport} /></div>
  </section>;
}
