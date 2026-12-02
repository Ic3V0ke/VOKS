export type Endpoint = { id: string; name: string; isDefault: boolean };
export type Endpoints = { inputs: Endpoint[]; outputs: Endpoint[] };

export function EndpointSelect({ label, devices, value, disabled, select, systemDefault }: {
  label: string;
  devices: Endpoint[];
  value: string;
  disabled?: boolean;
  select: (id: string) => void;
  systemDefault?: boolean;
}) {
  return (
    <div className="select-field">
      <span>{label}</span>
      <LiquidSelect label={label} value={value} disabled={disabled} onChange={select}
        placeholder="Устройства не найдены"
        options={[
          ...(systemDefault ? [{ value: "", label: "Системное устройство по умолчанию" }] : []),
          ...devices.map(device => ({ value: device.id, label: device.name + (device.isDefault ? " (по умолчанию)" : "") })),
        ]}
      />
    </div>
  );
}
import { LiquidSelect } from "./liquid-select";
