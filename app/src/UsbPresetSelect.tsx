import type { DeviceCatalog, DeviceState } from "./types";

interface UsbPresetSelectProps {
  state: DeviceState;
  catalog: DeviceCatalog;
  disabled: boolean;
  onSelect: (id: number) => void;
}

export function UsbPresetSelect({ state, catalog, disabled, onSelect }: UsbPresetSelectProps) {
  const switchOnDevice = state.capabilities?.peq_switch_on_device;
  const presets = switchOnDevice
    ? catalog.eq_presets
    : catalog.eq_presets.filter((p) => p.custom || p.id === 240);
  const knownPreset = presets.some((p) => p.id === state.eq_preset)
    || (!switchOnDevice && state.eq_preset === 0);

  return (
    <>
      <select
        aria-label="USB PEQ Preset"
        disabled={disabled}
        value={state.eq_preset ?? ""}
        onChange={(e) => onSelect(Number(e.currentTarget.value))}
      >
        {!knownPreset && (
          <option disabled value={state.eq_preset ?? ""}>
            {state.eq_preset === null ? "—" : `#${state.eq_preset}`}
          </option>
        )}
        {!switchOnDevice && <option value={0}>OFF</option>}
        {presets.map((p) => (
          <option key={p.id} value={p.id}>{p.label}</option>
        ))}
      </select>
      {switchOnDevice && state.eq_enabled === false && (
        <span className="muted-note">EQ is OFF. Enable it on the BTR17 to hear the selected preset.</span>
      )}
    </>
  );
}
