import { useEffect, useState } from "react";
import type { CSSProperties, MouseEvent, ReactNode } from "react";
import type { Prefs } from "./voks-api";

const icons:Record<string,ReactNode>={home:<><path d="M3 10 12 3l9 7v10a1 1 0 0 1-1 1h-5v-7H9v7H4a1 1 0 0 1-1-1z"/></>,person:<><circle cx="12" cy="7" r="4"/><path d="M4 21v-2a8 8 0 0 1 16 0v2"/></>,clock:<><circle cx="12" cy="12" r="9"/><path d="M12 6v6l4 2"/></>,phone:<path d="M5 3c-1 0-2 2-2 4 0 7 7 14 14 14 2 0 4-1 4-2l-1-4-5-2-2 3c-3-1-5-3-6-6l3-2-2-5z"/>,grid:<>{Array.from({length:9},(_,i)=><circle key={i} cx={5+(i%3)*7} cy={5+Math.floor(i/3)*7} r="1.7" fill="currentColor" stroke="none"/>)}</>,settings:<><circle cx="12" cy="12" r="3"/><path d="m10 2 4 0 1 3 2 1 3-1 2 4-2 2v2l2 2-2 4-3-1-2 1-1 3h-4l-1-3-2-1-3 1-2-4 2-2v-2L2 9l2-4 3 1 2-1z"/></>,search:<><circle cx="10" cy="10" r="6"/><path d="m15 15 5 5"/></>,more:<>{[5,12,19].map(x=><circle key={x} cx={x} cy="12" r="1.5" fill="currentColor" stroke="none"/>)}</>,pin:<><path d="m8 3 8 0-1 6 4 4v2H5v-2l4-4zM12 15v7"/></>,plus:<path d="M12 5v14M5 12h14"/>,back:<path d="m15 4-8 8 8 8"/>,chev:<path d="m9 6 6 6-6 6"/>,delete:<><path d="M9 5h12v14H9l-7-7zM12 9l6 6m0-6-6 6"/></>,mic:<><rect x="9" y="2" width="6" height="13" rx="3"/><path d="M5 10v2a7 7 0 0 0 14 0v-2M12 19v3m-4 0h8"/></>,mute:<><path d="M9 5V4a3 3 0 0 1 6 0v7m-6 2a3 3 0 0 0 5 2M5 10v2a7 7 0 0 0 12 5M12 19v3m-4 0h8M3 3l18 18"/></>,record:<circle cx="12" cy="12" r="7" fill="currentColor" stroke="none"/>,stop:<rect x="6" y="6" width="12" height="12" rx="3" fill="currentColor" stroke="none"/>,speaker:<><path d="M3 9h4l5-4v14l-5-4H3zM16 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14"/></>,device:<><rect x="6" y="2" width="12" height="20" rx="3"/><path d="M10 18h4"/></>,down:<path d="m6 9 6 6 6-6"/>,close:<path d="m6 6 12 12M18 6 6 18"/>,folder:<path d="M3 5h7l3 3h8v12H3z"/>,arrowin:<path d="M19 5 5 19M5 9v10h10"/>,arrowout:<path d="M5 19 19 5M9 5h10v10"/>,image:<><rect x="3" y="3" width="18" height="18" rx="4"/><circle cx="9" cy="9" r="2"/><path d="m3 17 6-5 4 4 4-6 4 5"/></>,check:<path d="m4 12 5 5L20 6"/>,play:<path d="m8 4 13 8-13 8z"/>,wifi:<><path d="M2 8a16 16 0 0 1 20 0M5 12a11 11 0 0 1 14 0M9 16a5 5 0 0 1 6 0"/><circle cx="12" cy="20" r="1"/></>};
export type Person = {
  key: string;
  contactId: number | null;
  name: string;
  number: string;
  numbers: string[];
  avatar?: string;
  color?: string;
};

icons.pause = <><path d="M9 5v14M15 5v14" /></>;
icons.trash = <><path d="M4 7h16M9 7V4h6v3m2 0-1 13H8L7 7m3 4v5m4-5v5" /></>;
icons.up = <path d="m6 15 6-6 6 6" />;
icons.resume = <path d="m8 4 13 8-13 8z" />;
icons["window-minimize"] = <path d="M5 12h14" />;
icons["window-maximize"] = <rect x="5" y="5" width="14" height="14" rx="2" />;
icons["window-restore"] = <><rect x="5" y="8" width="11" height="11" rx="2" /><path d="M9 5h8a2 2 0 0 1 2 2v8" /></>;

export function I({ name }: { name: string }) {
  return <svg className="ic" viewBox="0 0 24 24" aria-hidden="true">{icons[name] || icons.more}</svg>;
}

export function Av({ person, size = 46 }: { person: Person; size?: number }) {
  const [unavailable, setUnavailable] = useState<string>();
  const avatar = person.avatar !== unavailable ? person.avatar : undefined;
  return <span className="av" data-avatar-key={person.key} style={{
    width: size, height: size, fontSize: size * .37,
    background: person.color ? `linear-gradient(145deg,${person.color},#4b4d56)` : undefined,
  }}>
    {avatar ? <img src={avatar} alt="" draggable={false} onError={() => setUnavailable(avatar)} />
      : person.contactId !== null || person.name !== person.number ? Array.from(person.name.trim())[0]?.toLocaleUpperCase()
      : <I name="person" />}
  </span>;
}

export function Seg({ items, value, onChange, label }: {
  items: readonly string[]; value: number; onChange: (position: number) => void; label: string;
}) {
  return <div className="seg" role="group" aria-label={label}
    style={{ "--n": items.length, "--i": value } as CSSProperties}>
    <i aria-hidden="true" />
    {items.map((item, index) => <button type="button" key={item} aria-pressed={index === value}
      onClick={() => onChange(index)}>{item}</button>)}
  </div>;
}

export function Toggle({ value, onChange, label, disabled }: {
  value: boolean; onChange: (value: boolean) => void; label: string; disabled?: boolean;
}) {
  return <button type="button" className={`tog${value ? " on" : ""}`} role="switch"
    aria-label={label} aria-checked={value} disabled={disabled} onClick={() => onChange(!value)}><i /></button>;
}

export function Group({ title, children }: { title: string; children: ReactNode }) {
  return <><h2 className="sh">{title}</h2><div className="list s">{children}</div></>;
}

export function Setting({ label, sub, children }: { label: string; sub?: string; children: ReactNode }) {
  return <div className="row"><span className="fl">{label}{sub && <small>{sub}</small>}</span>{children}</div>;
}

export function Slider({ label, value, onCommit, min = 0, max = 100, unit = "%" }: {
  label: string; value: number; onCommit: (value: number) => void; min?: number; max?: number; unit?: string;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  function commit(value: number) {
    if (!Number.isFinite(value) || value < min || value > max) return;
    onCommit(value);
  }
  return <>
    <input aria-label={label} aria-valuetext={`${draft}${unit}`} className="rng" type="range" min={min} max={max} value={draft}
      style={{ "--v": `${(draft - min) * 100 / (max - min)}%` } as CSSProperties}
      onChange={event => {
        const next = Number(event.currentTarget.value);
        setDraft(next);
      }}
      onPointerUp={event => commit(Number(event.currentTarget.value))}
      onKeyUp={event => {
        if (["ArrowRight", "ArrowLeft", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(event.key)) {
          commit(Number(event.currentTarget.value));
        }
      }}
    />
    <small className="pct">{draft}{unit}</small>
  </>;
}

const keys = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"];
const letters = ["", "ABC", "DEF", "GHI", "JKL", "MNO", "PQRS", "TUV", "WXYZ", "", "+", ""];
export function Keypad({ onKey, highlighted }: { onKey: (key: string) => void; highlighted?: string }) {
  return <div className="keys">{keys.map((key, index) => <button type="button" key={key}
    className={`key${highlighted === key ? " keyboard-press" : ""}`} aria-label={key}
    onPointerDown={event => {
      const rect = event.currentTarget.getBoundingClientRect();
      event.currentTarget.style.setProperty("--x", `${event.clientX - rect.left}px`);
      event.currentTarget.style.setProperty("--y", `${event.clientY - rect.top}px`);
    }}
    onClick={() => onKey(key)}><b>{key}</b><small>{letters[index]}</small></button>)}</div>;
}

export function GlassDefinitions() {
  return <svg width="0" height="0" className="svg-def" aria-hidden="true"><defs><filter id="lg">
    <feTurbulence type="fractalNoise" baseFrequency=".013 .06" numOctaves="1" seed="5" result="noise" />
    <feDisplacementMap in="SourceGraphic" in2="noise" scale="4" xChannelSelector="R" yChannelSelector="G" />
  </filter></defs></svg>;
}

export function useAppearance(prefs: Prefs) {
  const [systemDark, setSystemDark] = useState(() => matchMedia("(prefers-color-scheme: dark)").matches);
  const [systemReduce, setSystemReduce] = useState(() => matchMedia("(prefers-reduced-motion: reduce)").matches);
  useEffect(() => {
    const theme = matchMedia("(prefers-color-scheme: dark)");
    const reduce = matchMedia("(prefers-reduced-motion: reduce)");
    const changeTheme = () => setSystemDark(theme.matches);
    const changeMotion = () => setSystemReduce(reduce.matches);
    theme.addEventListener("change", changeTheme);
    reduce.addEventListener("change", changeMotion);
    return () => {
      theme.removeEventListener("change", changeTheme);
      reduce.removeEventListener("change", changeMotion);
    };
  }, []);
  const dark = prefs.theme === "dark" || (prefs.theme === "system" && systemDark);
  return { dark, reduced: prefs.reduceMotion || systemReduce };
}

export function duration(seconds: number) {
  const rounded = Math.max(0, Math.floor(seconds));
  const minutes = Math.floor(rounded / 60);
  return `${String(minutes).padStart(2, "0")}:${String(rounded % 60).padStart(2, "0")}`;
}

export function when(timestamp: number) {
  const value = new Date(timestamp);
  return value.toDateString() === new Date().toDateString()
    ? value.toLocaleTimeString("ru-RU", { hour: "2-digit", minute: "2-digit" })
    : value.toLocaleDateString("ru-RU", { day: "numeric", month: "short" });
}

export function dialable(value: string) {
  return /^\+?[0-9]{3,15}$/.test(cleanNumber(value));
}

export function cleanNumber(value: string) {
  return value.replace(/[\u00a0\s().-]/g, "");
}

export function IconButton({ icon, label, className = "", onClick, disabled }: {
  icon: string; label: string; className?: string; onClick: (event: MouseEvent<HTMLButtonElement>) => void; disabled?: boolean;
}) {
  return <button type="button" className={className} aria-label={label} data-tip={label}
    disabled={disabled} onClick={onClick}><I name={icon} /></button>;
}
