import { getVersion } from "@tauri-apps/api/app";
import { useCallback, useEffect, useRef, useState } from "react";
import { Group, Setting, Toggle } from "./ui-kit";
import { changePrefs, invoke } from "./voks-api";
import type { Notice } from "./voks-settings";

type Version = [number, number, number, number, number];
type Release = { tag: string; version: Version; notes: string };
const releaseList = "https://api.github.com/repos/Ic3V0ke/VOKS/releases?per_page=20";
const channels = { alpha: 0, beta: 1, rc: 2 } as const;

function parse(tag: string): Version | undefined {
  const found = /^v(\d{1,6})\.(\d{1,6})\.(\d{1,6})(?:-(alpha|beta|rc)(?:[.-](\d{1,6}))?)?$/.exec(tag);
  if (!found) return;
  const channel = found[4] as keyof typeof channels | undefined;
  return [Number(found[1]), Number(found[2]), Number(found[3]), channel ? channels[channel] : 3, Number(found[5] ?? 0)];
}

function compare(left: Version, right: Version) {
  for (const [index, item] of left.entries()) {
    if (item !== right[index]) return item - right[index];
  }
  return 0;
}

export function useUpdateCheck(automatic: boolean) {
  const [current, setCurrent] = useState("");
  const [latest, setLatest] = useState<Release>();
  const [status, setStatus] = useState<"idle" | "checking" | "current" | "available" | "error">("idle");
  const autoChecked = useRef(false);
  const checking = useRef(false);
  useEffect(() => { void getVersion().then(setCurrent).catch(() => {}); }, []);

  const check = useCallback(async () => {
    if (checking.current || !current) return;
    checking.current = true;
    setStatus("checking");
    try {
      const local = parse(`v${current}-alpha`);
      if (!local) throw new Error("INVALID_LOCAL_VERSION");
      const response = await fetch(releaseList, {
        signal: AbortSignal.timeout(8000), credentials: "omit", redirect: "error", cache: "no-store",
        headers: { Accept: "application/vnd.github+json" },
      });
      if (!response.ok) throw new Error("GITHUB_UNAVAILABLE");
      const releases: unknown = await response.json();
      if (!Array.isArray(releases)) throw new Error("INVALID_RELEASE_LIST");
      let candidate: Release | undefined;
      for (const entry of releases) {
        if (!entry || entry.draft !== false || typeof entry.tag_name !== "string") continue;
        const version = parse(entry.tag_name);
        if (version && compare(version, local) > 0 && (!candidate || compare(version, candidate.version) > 0)) {
          candidate = { tag: entry.tag_name, version, notes: typeof entry.body === "string" ? entry.body.slice(0, 4000) : "" };
        }
      }
      setLatest(candidate);
      setStatus(candidate ? "available" : "current");
    } catch {
      setLatest(undefined);
      setStatus("error");
    } finally { checking.current = false; }
  }, [current]);

  useEffect(() => {
    if (automatic && current && !autoChecked.current) {
      autoChecked.current = true;
      void check();
    }
  }, [automatic, check, current]);
  return { current, latest, status, check };
}

export function UpdateSettings({ automatic, info, notify }: {
  automatic: boolean; info: ReturnType<typeof useUpdateCheck>; notify: Notice;
}) {
  const { current, latest, status, check } = info;
  return <Group title="Обновления">
    <Setting label="Установленная версия">
      <span className="v">{current ? `${current} Alpha` : "—"}</span>
    </Setting>
    <Setting label="Проверять обновления при открытии VOKS">
      <Toggle label="Автоматическая проверка обновлений" value={automatic} onChange={autoCheckUpdates => {
        void changePrefs({ autoCheckUpdates }).catch(() => notify("Не удалось сохранить настройку", true));
      }} />
    </Setting>
    <Setting label="Проверить обновления" sub={
      status === "error" ? "GitHub недоступен. Повторите проверку позже." :
      status === "current" ? "Установлена актуальная версия" :
      latest ? `Доступна ${latest.tag.slice(1)}` : undefined
    }>
      <button className="lnk" type="button" disabled={!current || status === "checking"}
        onClick={() => { void check(); }}>{status === "checking" ? "Проверяем…" : "Проверить"}</button>
    </Setting>
    {latest && <>
      {latest.notes && <pre className="row note update-notes">{latest.notes}</pre>}
      <Setting label="Релиз на GitHub">
        <button className="lnk" type="button" onClick={() => {
          void invoke("desktop_open_release", { tag: latest.tag }).catch(() => notify("Не удалось открыть GitHub", true));
        }}>Открыть</button>
      </Setting>
    </>}
  </Group>;
}
