import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { EndpointSelect, type Endpoints } from "./endpoints";
import { LiquidSelect } from "./liquid-select";

type Level = { peak: number; rms: number };
type Phone = {
  rxRoute: string;
  txRoute: string;
  isolationMode: boolean;
  callState: string;
  phoneRxFrames: number;
  phoneTxFrames: number;
  phoneTxPlayed: number;
  phoneRxQueue: number;
  phoneTxQueue: number;
  phoneUnderruns: number;
  phoneTrackUnderruns: number;
  phoneOverruns: number;
  phoneLost: number;
  phoneStale: number;
};
type Snapshot = {
  phase: string;
  message: string | null;
  muted: boolean;
  rate: number | null;
  inputRate: number | null;
  outputRate: number | null;
  phone: Phone | null;
  rx: Level;
  tx: Level;
  txFrames: number;
  rxFrames: number;
  txToneFrames: number;
  txMicFrames: number;
  txQueueMs: number;
  rxQueueMs: number;
  txOverrunSamples: number;
  rxOverrunSamples: number;
  txUnderruns: number;
  rxUnderruns: number;
  rxLostFrames: number;
  rxStaleFrames: number;
  skippedTxTicks: number;
  rttMs: number | null;
  maxRttMs: number | null;
  estimatedRxMs: number | null;
  elapsedMs: number;
};
type AgentStatus = { armed: boolean; shizuku: string; shizukuPermission: boolean; callState: string };

const runningPhases = ["CONNECTING", "CHECKING_CALL", "RUNNING"];
const phaseLabels: Record<string, string> = {
  IDLE: "Сессия не запущена",
  CONNECTING: "Подключаюсь через Wireless ADB",
  CHECKING_CALL: "Проверяю вызов и маршруты",
  RUNNING: "Аудиомост активен",
  STOPPED: "Сессия остановлена",
  ERROR: "Ошибка аудиомоста",
};
const zero: Level = { peak: 0, rms: 0 };

function dbfs(amplitude: number) {
  return amplitude > 0 ? (20 * Math.log10(amplitude)).toFixed(1) : "−∞";
}

function duration(millis?: number) {
  const seconds = Math.floor((millis ?? 0) / 1000);
  return Math.floor(seconds / 60) + " мин " + seconds % 60 + " с";
}

function millis(value?: number | null) {
  return value == null ? "—" : value.toFixed(1) + " мс";
}

function LevelMeter({ label, level }: { label: string; level: Level }) {
  return <div className="bridge-level">
    <strong>{label}</strong>
    <meter aria-label={label} min={0} max={1} value={level.peak} />
    <small>RMS {dbfs(level.rms)} · Peak {dbfs(level.peak)} dBFS</small>
  </div>;
}

export function AudioBridge({ transport }: { transport: string }) {
  const [devices, setDevices] = useState<Endpoints>({ inputs: [], outputs: [] });
  const [input, setInput] = useState("");
  const [output, setOutput] = useState("");
  const [backend, setBackend] = useState(1);
  const [rate, setRate] = useState(48000);
  const [isolate, setIsolate] = useState(true);
  const [polling, setPolling] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [checking, setChecking] = useState(false);
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [agent, setAgent] = useState<AgentStatus | null>(null);
  const [message, setMessage] = useState("");
  const [errors, setErrors] = useState<string[]>([]);
  const [rxGain, setRxGain] = useState(1);
  const [txGain, setTxGain] = useState(1);
  const phase = snapshot?.phase ?? "IDLE";
  const active = polling || runningPhases.includes(phase);
  const running = phase === "RUNNING" && !stopping;
  const phone = snapshot?.phone;

  function recordError(error: unknown) {
    const text = String(error);
    setMessage(text);
    setErrors(history => [new Date().toLocaleTimeString("ru-RU") + " " + text, ...history].slice(0, 12));
  }

  function transportId() {
    if (!transport) return null;
    const id = Number(transport);
    if (!Number.isInteger(id) || id < 1 || id > 2147483647) throw new Error("Укажите положительный ID транспорта ADB.");
    return id;
  }

  async function checkConnection() {
    setChecking(true);
    setMessage("");
    try {
      setDevices(await invoke<Endpoints>("audio_endpoints"));
      setAgent(await invoke<AgentStatus>("bridge_phone_status", { transportId: transportId() }));
    } catch (error) {
      setAgent(null);
      recordError(error);
    } finally { setChecking(false); }
  }

  useEffect(() => { void checkConnection(); }, []);

  useEffect(() => {
    if (!polling) return;
    let disposed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function read() {
      try {
        const status = await invoke<Snapshot>("audio_bridge_stats");
        if (disposed) return;
        setSnapshot(status);
        if (runningPhases.includes(status.phase)) timer = setTimeout(read, 260);
        else {
          setPolling(false);
          setStopping(false);
          if (status.phase === "ERROR" && status.message) recordError(status.message);
        }
      } catch (error) {
        if (disposed) return;
        recordError(error);
        timer = setTimeout(read, 800);
      }
    }
    void read();
    return () => { disposed = true; clearTimeout(timer); };
  }, [polling]);

  useEffect(() => {
    if (running) void invoke("audio_bridge_control", {
      muted: snapshot?.muted ?? true, rxGain, txGain,
    }).catch(recordError);
  }, [running, rxGain, txGain]);

  async function start() {
    setMessage("");
    setSnapshot(null);
    try {
      await invoke("start_audio_bridge", {
        options: { transportId: transportId(), inputId: input || null, outputId: output || null, backend, rate, isolate },
      });
      setPolling(true);
    } catch (error) { recordError(error); }
  }

  async function stop() {
    setStopping(true);
    try { await invoke("stop_audio_bridge"); }
    catch (error) { setStopping(false); recordError(error); }
  }

  async function toggleMute() {
    const muted = !(snapshot?.muted ?? true);
    try {
      await invoke("audio_bridge_control", { muted, rxGain, txGain });
      setSnapshot(prev => prev ? { ...prev, muted } : prev);
    } catch (error) { recordError(error); }
  }

  return <section className="panel audio-bridge" aria-labelledby="bridge-title">
    <div className="panel-header">
      <h2 id="bridge-title">Аудиомост</h2>
      <button disabled={active || checking} onClick={() => void checkConnection()}>{checking ? "Проверяю…" : "Проверить связь"}</button>
    </div>
    <div className="bridge-status" aria-live="polite">
      <span>{active && !snapshot ? "Подключаюсь через Wireless ADB" : phaseLabels[phase] ?? phase}</span>
      <span>{running || agent?.armed ? "Wireless ADB подключён" : "Связь с Agent ожидается"}</span>
      <span>Shizuku {running || agent?.shizukuPermission ? "готов" : agent?.shizuku ?? "—"}</span>
      <span>{running ? phone?.callState : agent?.callState === "MODE_IN_CALL" ? "Вызов активен" : "Ожидается вызов"}</span>
    </div>

    <div className="bridge-grid">
      <div>
        <div className="select-field"><span>Аудиобэкенд Android</span>
          <LiquidSelect label="Аудиобэкенд Android" disabled={active} value={String(backend)} onChange={value => setBackend(Number(value))}
            options={[{ value: "1", label: "Direct Telephony Routing" }, { value: "2", label: "Call Redirection" }]} />
        </div>
        <div className="select-field"><span>Частота PCM16 mono</span>
          <LiquidSelect label="Частота PCM16 mono" disabled={active} value={String(rate)} onChange={value => setRate(Number(value))}
            options={[48_000, 16_000, 8_000].map(value => ({ value: String(value), label: `${value.toLocaleString("ru-RU")} Гц` }))} />
        </div>
      </div>
      <div>
        <EndpointSelect label="Микрофон Windows" devices={devices.inputs} value={input} disabled={active} select={setInput} systemDefault />
        <EndpointSelect label="Наушники Windows" devices={devices.outputs} value={output} disabled={active} select={setOutput} systemDefault />
      </div>
    </div>
    <label className="bridge-check">
      <input type="checkbox" checked={isolate} disabled={active} onChange={event => setIsolate(event.target.checked)} />
      Изоляция телефона через MODE_CALL_REDIRECT
    </label>
    <div className="bridge-actions">
      <button className="primary" disabled={active || checking} onClick={() => void start()}>Запустить аудиомост</button>
      <button disabled={!active || stopping} onClick={() => void stop()}>{stopping ? "Останавливаю…" : "Остановить аудиомост"}</button>
      <button disabled={!running} aria-pressed={snapshot?.muted ?? true} onClick={() => void toggleMute()}>
        {snapshot?.muted ?? true ? "Включить микрофон" : "Выключить микрофон"}
      </button>
      <button disabled={!running} onClick={() => void invoke("audio_bridge_tone").catch(recordError)}>Проверить передачу тоном</button>
    </div>
    {message && <p className="error" role="alert">{message}</p>}
    {phase === "STOPPED" && snapshot?.message && <p className="hint">{snapshot.message === "CALL_ENDED" ? "Вызов завершён." : snapshot.message}</p>}
    <div className="bridge-grid bridge-meters">
      <div>
        <LevelMeter label="RX · телефон → ПК" level={snapshot?.rx ?? zero} />
        <label className="select-field">Выход {Math.round(rxGain * 100)}%
          <input type="range" min="0" max="2" step="0.05" value={rxGain} onChange={event => setRxGain(Number(event.target.value))} />
        </label>
      </div>
      <div>
        <LevelMeter label="TX · ПК → телефон" level={snapshot?.tx ?? zero} />
        <label className="select-field">Микрофон {Math.round(txGain * 100)}%
          <input type="range" min="0" max="2" step="0.05" value={txGain} onChange={event => setTxGain(Number(event.target.value))} />
        </label>
      </div>
    </div>
    <details open={running || undefined} className="bridge-details">
      <summary>Статистика аудиосессии</summary>
      {snapshot?.rate == null ? <p className="hint">Показатели появятся после запуска потоков.</p> : <dl className="bridge-facts">
        <dt>Формат моста</dt><dd>{snapshot.rate} Гц PCM16 mono · {duration(snapshot.elapsedMs)}</dd>
        <dt>WASAPI вход / выход</dt><dd>{snapshot.inputRate} / {snapshot.outputRate} Гц</dd>
        <dt>Маршруты Android RX / TX</dt><dd>{phone?.rxRoute} / {phone?.txRoute} · изоляция {phone?.isolationMode ? "режим применён" : "выключена"}</dd>
        <dt>Кадры RX / TX</dt><dd>{snapshot.rxFrames} / {snapshot.txFrames} · тон {snapshot.txToneFrames} · микрофон {snapshot.txMicFrames}</dd>
        <dt>Кадры на Android RX / TX</dt><dd>{phone?.phoneRxFrames} / {phone?.phoneTxFrames} · проиграно в TX {phone?.phoneTxPlayed}</dd>
        <dt>Очереди ПК RX / TX</dt><dd>{millis(snapshot.rxQueueMs)} / {millis(snapshot.txQueueMs)}</dd>
        <dt>Очереди Android RX / TX</dt><dd>{phone?.phoneRxQueue} / {phone?.phoneTxQueue} кадр.</dd>
        <dt>Пропуски RX / TX</dt><dd>{snapshot.rxLostFrames} / {phone?.phoneLost ?? "—"} · просрочено {snapshot.rxStaleFrames} / {phone?.phoneStale ?? "—"} · пропусков такта TX {snapshot.skippedTxTicks}</dd>
        <dt>Опустошения буфера ПК RX / TX</dt><dd>{snapshot.rxUnderruns} / {snapshot.txUnderruns} · Android {phone?.phoneUnderruns ?? "—"} · AudioTrack {phone?.phoneTrackUnderruns ?? "—"}</dd>
        <dt>Переполнение ПК RX / TX</dt><dd>{snapshot.rxOverrunSamples} / {snapshot.txOverrunSamples} сэмплов · Android {phone?.phoneOverruns ?? "—"} кадров</dd>
        <dt>RTT / максимум</dt><dd>{millis(snapshot.rttMs)} / {millis(snapshot.maxRttMs)}</dd>
        <dt>Расчётная добавка RX</dt><dd>{millis(snapshot.estimatedRxMs)} · кадр, очередь ПК и половина RTT</dd>
      </dl>}
    </details>
    <details open={phase === "ERROR" || undefined}>
      <summary>Журнал ошибок {errors.length ? "(" + errors.length + ")" : ""}</summary>
      {errors.length ? <ul className="bridge-errors">{errors.map((error, index) => <li key={index}>{error}</li>)}</ul> : <p className="hint">Ошибок нет.</p>}
    </details>
  </section>;
}
