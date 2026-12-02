import { invoke as invokeNative } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useSyncExternalStore } from "react";
import type { Command, Phone, Settings } from "./phone";
import type { Endpoints } from "./endpoints";

export type Prefs = {
  theme: "dark" | "light" | "system";
  reduceMotion: boolean;
  liteUi: boolean;
  autoCheckUpdates: boolean;
  notifications: boolean;
  incomingAnimation: boolean;
  incomingSpeed: 50 | 75 | 100 | 125 | 150;
  incomingMonitor: string | null;
  closeToTray: boolean;
  autoRecord: boolean;
  resumeRecording: boolean;
  recordingFormat: "flac" | "wav";
  nameRecordings: boolean;
};

export type Pin = { id: string; contactId: number | null; name: string; number: string };
export type HistoryEntry = {
  id: string;
  direction: "INCOMING" | "OUTGOING" | "UNKNOWN";
  number: string | null;
  name: string | null;
  state: string;
  createdAt: number;
  connectedAt: number | null;
  endedAt: number | null;
  cause: string | null;
};
export type Recording = {
  id: string;
  callId: string;
  format: Prefs["recordingFormat"];
  startedAt: number;
  durationMs: number;
  state: "writing" | "ready" | "partial" | "failed";
  issue: string | null;
};
export type Profile = {
  revision: number;
  prefs: Prefs;
  pins: Pin[];
  avatars: Record<string, string>;
  history: HistoryEntry[];
  recordings: Recording[];
  recordingFolder: string | null;
  error?: string | null;
};
export type RecordView = { callId: string | null; startedAt: number | null;
  phase: "idle" | "recording" | "stopping" | "error"; error: string | null };
export type Network = {
  paired: boolean; mdns: boolean; phones: { name: string; id: string; address: string }[];
  pair: { phase: string; code?: string | null; error?: string | null };
  error?: string | null;
};
export type Startup = { enabled: boolean; minimized: boolean };
type Snapshot = {
  phone: Phone;
  profile: Profile;
  settings: Settings | null;
  endpoints: Endpoints;
  recording: RecordView;
  network: Network | null;
  startup: Startup | null;
  initializationError: string | null;
};

export const isNative = "__TAURI_INTERNALS__" in window;
export const invoke = <T,>(name: string, args?: Record<string, unknown>) => invokeNative<T>(name, args);
export const phoneCommand = <T,>(command: Command) => invoke<T>("phone_command", { command });
export const localMedia = (kind: "avatar" | "recording", id: string) => `http://voks-media.localhost/${kind}/${id}`;

const initial: Snapshot = {
  phone: { agent: null, error: null, audio: null, connectionState: "CONNECTING" },
  profile: {
    revision: 0, pins: [], avatars: {}, history: [], recordings: [], recordingFolder: null,
    prefs: {
      theme: "dark", reduceMotion: false, liteUi: false, autoCheckUpdates: false,
      notifications: true, closeToTray: true, autoRecord: false,
      incomingAnimation: true, incomingSpeed: 100, incomingMonitor: null,
      resumeRecording: false, recordingFormat: "flac", nameRecordings: false,
    },
  },
  settings: null,
  endpoints: { inputs: [], outputs: [] },
  recording: { phase: "idle", callId: null, startedAt: null, error: null },
  network: null,
  startup: null,
  initializationError: null,
};

const readers = new Set<() => void>();
let current = initial;
function patch(next: Partial<Snapshot>) {
  current = { ...current, ...next };
  readers.forEach(listener => listener());
}

function subscribe(listener: () => void) {
  readers.add(listener);
  return () => { readers.delete(listener); };
}

function acceptProfile(profile: Profile) {
  if (profile.revision >= current.profile.revision) patch({ profile });
}

export async function refreshProfile() { acceptProfile(await invoke<Profile>("voks_profile")); }
export async function refreshDevices() { patch({ endpoints: await invoke<Endpoints>("audio_endpoints") }); }
export async function refreshNetwork() { patch({ network: await invoke<Network>("network_view") }); }
export async function refreshStartup() { patch({ startup: await invoke<Startup>("desktop_startup") }); }

async function loadSetting() { patch({ settings: await invoke<Settings>("phone_settings") }); }

let writes = Promise.resolve();
function queueWrite(work: () => Promise<void>) {
  const result = writes.then(work);
  writes = result.catch(() => {});
  return result;
}

export function changeMicProcessing(edit: Partial<Settings["micProcessing"]>) {
  return queueWrite(async () => {
    const settings = current.settings ?? await invoke<Settings>("phone_settings");
    const updated = { ...settings, micProcessing: { ...settings.micProcessing, ...edit } };
    await invoke("save_phone_settings", { settings: updated });
    patch({ settings: updated });
  });
}

export function changeSettings(edit: Partial<Settings>) {
  return queueWrite(async () => {
    const settings = { ...(current.settings ?? await invoke<Settings>("phone_settings")), ...edit };
    await invoke("save_phone_settings", { settings });
    patch({ settings });
  });
}
export function changePrefs(edit: Partial<Prefs>) {
  return queueWrite(async () => {
    await invoke("voks_save_prefs", { prefs: { ...current.profile.prefs, ...edit } });
    await refreshProfile();
  });
}

export function useVoks(incoming = false) {
  const state = useSyncExternalStore(subscribe, () => current);
  useEffect(() => {
    if (!isNative) return;
    let active = true;
    let phoneSeen = false;
    let recordingSeen = false;
    const disposables: Array<() => void> = [];
    async function watch<T>(name: string, consume: (payload: T) => void) {
      const dispose = await listen<T>(name, event => { if (active) consume(event.payload); });
      if (active) disposables.push(dispose);
      else dispose();
    }
    const report = (error: unknown) => { if (active) patch({ initializationError: String(error) }); };
    void (async () => {
      await Promise.all([
        watch<Phone>("voks-phone", phone => { phoneSeen = true; patch({ phone }); }),
        watch<null>("voks-profile-changed", () => { void refreshProfile().catch(report); }),
        watch<RecordView>("voks-recording", recording => { recordingSeen = true; patch({ recording }); }),
      ]);
      if (!active) return;
      const requests = [
        invoke<Phone>("phone_snapshot").then(phone => { if (active && !phoneSeen) patch({ phone }); }),
        refreshProfile(),
        invoke<RecordView>("voks_recording").then(recording => { if (active && !recordingSeen) patch({ recording }); }),
      ];
      if (!incoming) requests.push(
        loadSetting(), refreshDevices(), refreshNetwork(), refreshStartup(),
      );
      await Promise.allSettled(requests).then(results => {
        const failure = results.find(item => item.status === "rejected");
        if (failure?.status === "rejected") report(failure.reason);
      });
    })().catch(report);
    return () => { active = false; disposables.splice(0).forEach(dispose => dispose()); };
  }, [incoming]);
  return state;
}
