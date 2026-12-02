import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { errorText, type Phone, type Settings } from "./phone";

export function NetworkDiagnostics({ phone, transport, setTransport }: { phone: Phone; transport: string; setTransport: (value: string) => void }) {
  const [fallback, setFallback] = useState(false);
  const [notice, setNotice] = useState("");
  const [controlRtt, setControlRtt] = useState<number>();
  const [audio, setAudio] = useState<{ rate?: number; rttMs?: number; rxLostFrames?: number; rxStaleFrames?: number; rxQueueMs?: number }>();

  useEffect(() => {
    let active = true;
    void invoke<Settings>("phone_settings").then(value => {
      if (active) { setFallback(value.adbFallback); setTransport(String(value.transportId ?? "")); }
    }).catch(reason => { if (active) setNotice(errorText(reason)); });
    async function poll() {
      if (document.hidden) return;
      try {
        const [value, snapshot] = await Promise.all([invoke<typeof audio>("audio_bridge_stats"), invoke<Phone>("phone_snapshot")]);
        if (active) { setAudio(value); setControlRtt(snapshot.controlRttMs); }
      }
      catch { /* The phone connection indicators remain available. */ }
    }
    void poll();
    const timer = setInterval(poll, 1200);
    return () => { active = false; clearInterval(timer); };
  }, []);

  async function save() {
    try { await invoke("save_adb_settings", { transportId: transport ? Number(transport) : null, fallback }); setNotice("Настройки резерва сохранены."); }
    catch (reason) { setNotice(errorText(reason)); }
  }

  async function restore() {
    try { await invoke("network_restore_shizuku"); setNotice("Команда восстановления отправлена."); }
    catch (reason) { setNotice(errorText(reason)); }
  }

  return <section className="panel network-settings">
    <h2>Диагностика подключения</h2>
    <dl className="bridge-facts">
      <dt>Телефон</dt><dd>{phone.agent?.model ?? "—"}{phone.agent?.androidRelease && ` · Android ${phone.agent.androidRelease}`}</dd>
      <dt>Транспорт</dt><dd>{phone.transport === "LAN_TLS" ? "Локальная сеть · TLS 1.3, взаимная аутентификация" : phone.transport === "WIRELESS_ADB" ? "Резерв Wireless ADB · TLS и HMAC" : "—"}</dd>
      <dt>Версия сетевого протокола</dt><dd>{phone.transport === "LAN_TLS" ? "LAN 3, управление 2" : phone.transport ? "ADB 1, управление 2" : "—"}</dd>
      <dt>Shizuku</dt><dd>{phone.agent ? phone.agent.shizukuReady ? "Готов" : "Недоступен" : "—"}</dd>
      <dt>Последнее подключение</dt><dd>{phone.lastConnectedAt ? new Date(phone.lastConnectedAt).toLocaleString("ru-RU") : "—"}</dd>
      <dt>Время запроса управления</dt><dd>{controlRtt != null ? `${controlRtt} мс` : "—"}</dd>
      <dt>Последняя аудиосессия</dt><dd>{audio?.rate ? `RTT ${audio.rttMs ?? "—"} мс · пропуски ${audio.rxLostFrames ?? "—"} · устарело ${audio.rxStaleFrames ?? "—"} · очередь RX ${audio.rxQueueMs ?? "—"} мс` : "—"}</dd>
    </dl>
    <div className="phone-checks"><label><input type="checkbox" checked={fallback} onChange={event => setFallback(event.target.checked)} /> Использовать Wireless ADB как резерв звонков</label></div>
    <label className="select-field">ID транспорта Wireless ADB
      <input inputMode="numeric" type="number" min="1" max="2147483647" placeholder="Автоматически" value={transport} onChange={event => setTransport(event.target.value)} />
    </label>
    <button onClick={() => void save()}>Сохранить настройки резерва</button>
    <button onClick={() => void restore()}>Восстановить Shizuku через Wireless ADB</button>
    {notice && <p className="hint" role="status">{notice}</p>}
  </section>;
}
