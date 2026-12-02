import { useEffect, useRef, useState } from "react";
import { errorText } from "./phone";
import { Setting } from "./ui-kit";
import { invoke } from "./voks-api";
import type { Notice } from "./voks-settings";

type Meter = { running: boolean; receiving: boolean; peak: number };
type BridgeMeter = { phase: string; tx: { peak: number } };

export function MicrophoneTest({ input, bridgeLive, notify }: { input?: string; bridgeLive: boolean; notify: Notice }) {
  const [test, setTest] = useState<"idle" | "starting" | "running">("idle");
  const [peak, setPeak] = useState<number>();
  const request = useRef(0);
  const testActive = useRef(false);
  const report = useRef(notify);
  report.current = notify;

  useEffect(() => {
    function release() {
      request.current++;
      if (testActive.current) {
        testActive.current = false;
        void invoke("stop_meter").catch(() => {});
      }
    }
    function stop() { release(); setTest("idle"); setPeak(undefined); }
    function hidden() { if (document.hidden) stop(); }
    window.addEventListener("blur", stop);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      release();
      window.removeEventListener("blur", stop);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, []);

  useEffect(() => {
    if (bridgeLive && test !== "idle") {
      request.current++;
      testActive.current = false;
      void invoke("stop_meter").catch(() => {});
      setTest("idle");
    }
    if (!bridgeLive && test !== "running") return;
    let active = true;
    let timer: number | undefined;
    let turn = 0;
    async function read() {
      if (document.hidden || !active) return;
      const currentTurn = turn;
      try {
        if (bridgeLive) {
          const value = await invoke<BridgeMeter>("audio_bridge_stats");
          if (!active || currentTurn !== turn) return;
          setPeak(value.phase === "RUNNING" ? value.tx.peak : undefined);
        } else {
          const value = await invoke<Meter>("read_meter");
          if (!active || currentTurn !== turn) return;
          if (!value.running) {
            testActive.current = false;
            setTest("idle");
            setPeak(undefined);
            return;
          }
          setPeak(value.receiving ? value.peak : undefined);
        }
        timer = window.setTimeout(read, 200);
      } catch (error) {
        if (!active || currentTurn !== turn) return;
        if (!bridgeLive) {
          testActive.current = false;
          void invoke("stop_meter").catch(() => {});
          setTest("idle");
          report.current(errorText(error), true);
        }
        setPeak(undefined);
      }
    }
    function visible() {
      turn++;
      window.clearTimeout(timer);
      if (!document.hidden) void read();
    }
    visible();
    document.addEventListener("visibilitychange", visible);
    return () => {
      active = false;
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", visible);
    };
  }, [bridgeLive, test]);

  async function toggle() {
    if (test === "running") {
      request.current++;
      testActive.current = false;
      setTest("idle");
      setPeak(undefined);
      await invoke("stop_meter").catch(() => {});
      return;
    }
    if (!input || test !== "idle") return;
    const generation = ++request.current;
    testActive.current = true;
    setTest("starting");
    try {
      await invoke("start_meter", { deviceId: input });
      if (request.current === generation) setTest("running");
      else if (!testActive.current) await invoke("stop_meter");
    } catch (error) {
      if (request.current !== generation) return;
      testActive.current = false;
      setTest("idle");
      notify(errorText(error), true);
    }
  }

  const db = peak && peak > 0 ? Math.max(-60, Math.min(0, Math.round(20 * Math.log10(peak)))) : -60;
  const live = bridgeLive || test === "running";
  return <Setting label={bridgeLive ? "Исходящий сигнал" : "Проверка микрофона"}
    sub={bridgeLive ? undefined : "Уровень локального сигнала"}>
    {live && <div className="mic-level">
      <div className="mic-track" role="meter" aria-label="Уровень микрофона" aria-valuemin={-60}
        aria-valuemax={0} aria-valuenow={db} aria-valuetext={peak ? `${db} дБFS` : "Нет сигнала"}>
        <i style={{ width: `${(db + 60) * 100 / 60}%` }} />
      </div>
      <small>{peak ? `${db} дБFS` : "—"}</small>
    </div>}
    {!bridgeLive && <button className="lnk" type="button" disabled={!input || test === "starting"}
      onClick={() => { void toggle(); }}>{test === "running" ? "Остановить" : test === "starting" ? "Подключаем…" : "Проверить"}</button>}
  </Setting>;
}
