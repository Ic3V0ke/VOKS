import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties, KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { sound } from "./sound-events";

export type LiquidOption = { value: string; label: string; disabled?: boolean };

type Props = {
  label: string;
  value: string;
  options: readonly LiquidOption[];
  onChange: (value: string) => void;
  placeholder?: string;
  disabled?: boolean;
};

type Position = { left: number; top: number; width: number; maxHeight: number; above: boolean };
type Phase = "closed" | "open" | "closing";

function Chevron() {
  return <svg viewBox="0 0 24 24" className="liquid-select-chevron" aria-hidden="true">
    <path d="m6 9 6 6 6-6" />
  </svg>;
}

export function LiquidSelect({ label, value, options, onChange, placeholder = "Выбрать", disabled }: Props) {
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const transition = useRef(0);
  const search = useRef({ text: "", at: 0 });
  const [phase, setPhase] = useState<Phase>("closed");
  const [highlight, setHighlight] = useState(-1);
  const [position, setPosition] = useState<Position>();
  const selected = options.findIndex(item => item.value === value);
  const open = phase === "open";

  useEffect(() => {
    if (phase === "open") sound("menu_open");
    if (phase === "closing") sound("menu_close");
  }, [phase]);

  function close(restoreFocus = false) {
    if (!open) return;
    setPhase("closing");
    if (restoreFocus) trigger.current?.focus({ preventScroll: true });
    clearTimeout(transition.current);
    transition.current = window.setTimeout(() => setPhase("closed"), 180);
  }

  function first(direction = 1) {
    for (let i = direction > 0 ? 0 : options.length - 1; i >= 0 && i < options.length; i += direction) {
      if (!options[i].disabled) return i;
    }
    return -1;
  }

  function show(direction = 1) {
    if (disabled || first() < 0) return;
    clearTimeout(transition.current);
    setHighlight(selected >= 0 && !options[selected].disabled ? selected : first(direction));
    setPhase("open");
  }

  function choose(index: number) {
    const option = options[index];
    if (!option || option.disabled) return;
    close(true);
    if (option.value !== value) onChange(option.value);
  }

  function move(direction: number) {
    setHighlight(current => {
      for (let distance = 1; distance <= options.length; distance++) {
        const index = (current + options.length + direction * distance) % options.length;
        if (!options[index].disabled) return index;
      }
      return current;
    });
  }

  function keyboard(event: KeyboardEvent<HTMLButtonElement>) {
    switch (event.key) {
      case "ArrowDown":
      case "ArrowUp": {
        const direction = event.key === "ArrowDown" ? 1 : -1;
        event.preventDefault();
        if (open) move(direction); else show(direction);
        return;
      }
      case "Home":
      case "End":
        if (open) {
          event.preventDefault();
          setHighlight(first(event.key === "Home" ? 1 : -1));
        }
        return;
      case "Enter":
      case " ":
        event.preventDefault();
        if (open) choose(highlight); else show();
        return;
      case "Escape":
        if (open) {
          event.preventDefault();
          event.stopPropagation();
          close(true);
        }
        return;
      case "Tab":
        close();
        return;
    }
    if (event.key.length !== 1 || event.altKey || event.ctrlKey || event.metaKey) return;
    const at = performance.now();
    const character = event.key.toLocaleLowerCase();
    const text = at - search.current.at < 650 ? search.current.text + character : character;
    search.current = { text, at };
    const index = options.findIndex(option => !option.disabled && option.label.toLocaleLowerCase().startsWith(text));
    if (index >= 0) {
      if (!open) show();
      setHighlight(index);
    }
  }

  useLayoutEffect(() => {
    if (!open) return;
    function measure() {
      const rect = trigger.current?.getBoundingClientRect();
      if (!rect) return;
      const margin = 8;
      const spacing = 6;
      const width = Math.min(innerWidth - 2 * margin, Math.max(rect.width, 230));
      const below = innerHeight - rect.bottom - margin - spacing;
      const aboveSpace = rect.top - margin - spacing;
      const desired = Math.min(290, options.length * 38 + 12);
      const above = below < desired && aboveSpace > below;
      const maxHeight = Math.max(30, Math.min(290, above ? aboveSpace : below));
      const left = Math.max(margin, Math.min(rect.right - width, innerWidth - width - margin));
      const actualHeight = Math.min(maxHeight, menu.current?.scrollHeight ?? desired);
      const top = above ? Math.max(margin, rect.top - spacing - actualHeight) : rect.bottom + spacing;
      setPosition(previous => previous?.left === left && previous.top === top &&
        previous.width === width && previous.maxHeight === maxHeight && previous.above === above
        ? previous : { left, top, width, maxHeight, above });
    }
    measure();
    const observer = new ResizeObserver(measure);
    if (trigger.current) observer.observe(trigger.current);
    if (menu.current) observer.observe(menu.current);
    const outside = (event: PointerEvent) => {
      const target = event.target;
      if (target instanceof Node && !trigger.current?.contains(target) && !menu.current?.contains(target)) close();
    };
    window.addEventListener("resize", measure);
    document.addEventListener("scroll", measure, true);
    document.addEventListener("pointerdown", outside, true);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measure);
      document.removeEventListener("scroll", measure, true);
      document.removeEventListener("pointerdown", outside, true);
    };
  }, [open, options.length]);

  useLayoutEffect(() => {
    if (open && highlight >= 0) document.getElementById(`${id}-option-${highlight}`)?.scrollIntoView({ block: "nearest" });
  }, [highlight, id, open]);
  useLayoutEffect(() => () => clearTimeout(transition.current), []);

  const root = trigger.current?.closest(".app") ?? document.body;
  return <>
    <button ref={trigger} className="liquid-select" type="button" role="combobox"
      aria-label={label} aria-haspopup="listbox" aria-expanded={open} aria-controls={open ? id : undefined}
      aria-activedescendant={open && highlight >= 0 ? `${id}-option-${highlight}` : undefined}
      disabled={disabled || first() < 0} onKeyDown={keyboard} onClick={() => open ? close() : show()}>
      <span>{options[selected]?.label ?? placeholder}</span><Chevron />
    </button>
    {phase !== "closed" && createPortal(
      <div ref={menu} className={`liquid-options glass${phase === "closing" ? " closing" : ""}`}
        id={id} role="listbox" aria-label={label} aria-hidden={!open}
        data-above={position?.above || undefined}
        style={position ? { left: position.left, top: position.top, width: position.width, maxHeight: position.maxHeight } : { visibility: "hidden" }}
        onMouseDown={event => event.preventDefault()}>
        {options.map((option, index) => (
          <div className="liquid-option" key={option.value} id={`${id}-option-${index}`}
            role="option" aria-selected={selected === index} aria-disabled={option.disabled || undefined}
            data-highlighted={highlight === index || undefined} style={{ "--option-order": Math.min(index, 9) } as CSSProperties}
            onPointerMove={() => { if (!option.disabled) setHighlight(index); }} onClick={() => choose(index)}>
            <span>{option.label}</span>
            <svg viewBox="0 0 24 24" aria-hidden="true" className="liquid-option-check"><path d="m4 12 5 5L20 6" /></svg>
          </div>
        ))}
      </div>, root
    )}
  </>;
}
