import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

import type { DeviceState, StaticCatalog } from "./types";

interface AdvancedSettingsProps {
  state: DeviceState;
  catalog: StaticCatalog;
  busy: boolean;
  onStateChange: (next: DeviceState) => void;
  onLocalPatch: (updater: (prev: DeviceState) => DeviceState) => void;
  runCmd: <T>(fn: () => Promise<T>, onOk?: (res: T) => void) => Promise<void>;
}

type DangerActionKind = "power_off" | "clear_pairing" | "factory_reset";

const PREV_SINGLE_OPTS = [
  { id: 0, label: "Volume +" },
  { id: 1, label: "Previous Track" },
  { id: 3, label: "Switch EQ" },
];

const PREV_DOUBLE_OPTS = [
  { id: 0, label: "Volume +" },
  { id: 1, label: "Previous Track" },
  { id: 2, label: "Switch EQ" },
];

const NEXT_OPTS = [
  { id: 0, label: "Volume −" },
  { id: 1, label: "Next Track" },
  { id: 2, label: "Switch EQ" },
];

const WHEEL_DOUBLE_OPTS = [
  { id: 0, label: "Default" },
  { id: 1, label: "Next Track" },
];

export function AdvancedSettings({
  state,
  catalog,
  busy,
  onStateChange,
  onLocalPatch,
  runCmd,
}: AdvancedSettingsProps) {
  const caps = state.capabilities;
  const canControl = state.connected;
  const maxVol = state.volume_steps === "steps120" ? 120 : 60;
  const [nameDraft, setNameDraft] = useState(state.device_name ?? "");
  const [armedDanger, setArmedDanger] = useState<DangerActionKind | null>(null);

  const showAudioCard =
    !state.connected ||
    !caps ||
    caps.has_channel_balance ||
    caps.has_volume_limit ||
    caps.has_call_tip_volume ||
    caps.has_distortion_comp;

  const showBtButtonsCard =
    !state.connected ||
    !caps ||
    caps.has_device_rename ||
    caps.has_bt_codec_mask ||
    caps.has_idle_power_off ||
    caps.has_button_mapping ||
    caps.has_danger_zone;

  useEffect(() => {
    if (state.device_name !== null) {
      setNameDraft(state.device_name);
    }
  }, [state.device_name]);

  useEffect(() => {
    if (!armedDanger) return;
    const t = window.setTimeout(() => setArmedDanger(null), 8000);
    return () => window.clearTimeout(t);
  }, [armedDanger]);

  if (!showAudioCard && !showBtButtonsCard) {
    return null;
  }

  const bal = state.channel_balance_db ?? 0;
  const balLabel = bal === 0 ? "Center (0 dB)" : bal < 0 ? `L ${Math.abs(bal)} dB` : `R ${bal} dB`;
  const h2 = state.distortion_h2 ?? 0;
  const h3 = state.distortion_h3 ?? 0;
  const enabledMask = state.bt_codecs_mask ?? 0;
  const supportedMask = state.bt_codecs_supported_mask ?? 0x7f;

  function toggleCodecBit(bit: number) {
    const next = (enabledMask & bit) !== 0 ? enabledMask & ~bit : enabledMask | bit;
    if (next === 0) return; // keep at least one codec enabled
    runCmd(() => invoke<DeviceState>("set_bt_codecs_mask", { mask: next }), onStateChange);
  }

  function renderDangerButton(kind: DangerActionKind, label: string, confirmLabel: string) {
    const armed = armedDanger === kind;
    return armed ? (
      <div className="actions">
        <button
          className="btn btn-danger"
          disabled={!canControl || busy}
          onClick={() => {
            setArmedDanger(null);
            runCmd(
              () => invoke<DeviceState>("danger_action", { action: kind, confirmToken: "CONFIRM" }),
              onStateChange,
            );
          }}
        >
          {confirmLabel}
        </button>
        <button className="btn" disabled={busy} onClick={() => setArmedDanger(null)}>
          Cancel
        </button>
      </div>
    ) : (
      <button
        className="btn btn-danger-outline"
        disabled={!canControl || busy}
        onClick={() => setArmedDanger(kind)}
      >
        {label}
      </button>
    );
  }

  return (
    <section className="cards-grid">
      {showAudioCard && (
        <article className="card">
          <h2>Audio Fine-Tuning</h2>

          {(!caps || caps.has_channel_balance) && (
            <div className="row-col">
              <div className="row">
                <span className="label">Channel Balance</span>
                <span className="tabular">{balLabel}</span>
              </div>
              <input
                type="range"
                min={-12}
                max={12}
                step={1}
                value={bal}
                disabled={!canControl || busy}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  onLocalPatch((s) => ({ ...s, channel_balance_db: v }));
                }}
                onPointerUp={(e) =>
                  runCmd(
                    () => invoke<DeviceState>("set_channel_balance", { db: Number((e.target as HTMLInputElement).value) }),
                    onStateChange,
                  )
                }
                onKeyUp={(e) =>
                  runCmd(
                    () => invoke<DeviceState>("set_channel_balance", { db: Number((e.target as HTMLInputElement).value) }),
                    onStateChange,
                  )
                }
              />
            </div>
          )}

          {(!caps || caps.has_volume_limit) && (
            <div className="row-col">
              <div className="row">
                <span className="label">Volume Limit</span>
                <span className="tabular">{state.volume_limit !== null ? `${state.volume_limit} / ${maxVol}` : "—"}</span>
              </div>
              <input
                type="range"
                min={20}
                max={maxVol}
                step={1}
                value={state.volume_limit ?? maxVol}
                disabled={!canControl || busy}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  onLocalPatch((s) => ({ ...s, volume_limit: v }));
                }}
                onPointerUp={(e) =>
                  runCmd(
                    () => invoke<DeviceState>("set_volume_limit", { limit: Number((e.target as HTMLInputElement).value) }),
                    onStateChange,
                  )
                }
                onKeyUp={(e) =>
                  runCmd(
                    () => invoke<DeviceState>("set_volume_limit", { limit: Number((e.target as HTMLInputElement).value) }),
                    onStateChange,
                  )
                }
              />
            </div>
          )}

          {(!caps || caps.has_call_tip_volume) && (
            <>
              <div className="row-col">
                <div className="row">
                  <span className="label">Call Volume</span>
                  <span className="tabular">{state.call_volume !== null ? `${state.call_volume} / ${maxVol}` : "—"}</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={maxVol}
                  step={1}
                  value={state.call_volume ?? 0}
                  disabled={!canControl || busy}
                  onChange={(e) => {
                    const v = Number(e.target.value);
                    onLocalPatch((s) => ({ ...s, call_volume: v }));
                  }}
                  onPointerUp={(e) =>
                    runCmd(
                      () => invoke<DeviceState>("set_call_volume", { value: Number((e.target as HTMLInputElement).value) }),
                      onStateChange,
                    )
                  }
                  onKeyUp={(e) =>
                    runCmd(
                      () => invoke<DeviceState>("set_call_volume", { value: Number((e.target as HTMLInputElement).value) }),
                      onStateChange,
                    )
                  }
                />
              </div>

              <div className="row-col">
                <div className="row">
                  <span className="label">Prompt / Tip Volume</span>
                  <span className="tabular">{state.tip_volume !== null ? `${state.tip_volume} / ${maxVol}` : "—"}</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={maxVol}
                  step={1}
                  value={state.tip_volume ?? 0}
                  disabled={!canControl || busy}
                  onChange={(e) => {
                    const v = Number(e.target.value);
                    onLocalPatch((s) => ({ ...s, tip_volume: v }));
                  }}
                  onPointerUp={(e) =>
                    runCmd(
                      () => invoke<DeviceState>("set_tip_volume", { value: Number((e.target as HTMLInputElement).value) }),
                      onStateChange,
                    )
                  }
                  onKeyUp={(e) =>
                    runCmd(
                      () => invoke<DeviceState>("set_tip_volume", { value: Number((e.target as HTMLInputElement).value) }),
                      onStateChange,
                    )
                  }
                />
              </div>
            </>
          )}

          {(!caps || caps.has_distortion_comp) && (
            <>
              <div className="row-col">
                <div className="row">
                  <span className="label">Harmonic Distortion H2</span>
                  <span className="tabular">{h2} / 5</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={5}
                  step={1}
                  value={h2}
                  disabled={!canControl || busy}
                  onChange={(e) => {
                    const nextH2 = Number(e.target.value);
                    onLocalPatch((s) => ({ ...s, distortion_h2: nextH2 }));
                  }}
                  onPointerUp={(e) =>
                    runCmd(
                      () =>
                        invoke<DeviceState>("set_distortion_comp", {
                          h2: Number((e.target as HTMLInputElement).value),
                          h3,
                        }),
                      onStateChange,
                    )
                  }
                  onKeyUp={(e) =>
                    runCmd(
                      () =>
                        invoke<DeviceState>("set_distortion_comp", {
                          h2: Number((e.target as HTMLInputElement).value),
                          h3,
                        }),
                      onStateChange,
                    )
                  }
                />
              </div>

              <div className="row-col">
                <div className="row">
                  <span className="label">Harmonic Distortion H3</span>
                  <span className="tabular">{h3} / 5</span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={5}
                  step={1}
                  value={h3}
                  disabled={!canControl || busy}
                  onChange={(e) => {
                    const nextH3 = Number(e.target.value);
                    onLocalPatch((s) => ({ ...s, distortion_h3: nextH3 }));
                  }}
                  onPointerUp={(e) =>
                    runCmd(
                      () =>
                        invoke<DeviceState>("set_distortion_comp", {
                          h2,
                          h3: Number((e.target as HTMLInputElement).value),
                        }),
                      onStateChange,
                    )
                  }
                  onKeyUp={(e) =>
                    runCmd(
                      () =>
                        invoke<DeviceState>("set_distortion_comp", {
                          h2,
                          h3: Number((e.target as HTMLInputElement).value),
                        }),
                      onStateChange,
                    )
                  }
                />
              </div>
            </>
          )}
        </article>
      )}

      {showBtButtonsCard && (
        <article className="card">
          <h2>Bluetooth, Buttons &amp; Power</h2>

          {(!caps || caps.has_device_rename) && (
            <div className="row-col">
              <span className="label">Bluetooth Device Name</span>
              <div className="actions">
                <input
                  className="text-input grow-input"
                  type="text"
                  maxLength={24}
                  placeholder="FIIO BTR17"
                  disabled={!canControl || busy}
                  value={nameDraft}
                  onChange={(e) => setNameDraft(e.target.value)}
                />
                <button
                  className="btn"
                  disabled={!canControl || busy || nameDraft.trim().length === 0}
                  onClick={() =>
                    runCmd(() => invoke<DeviceState>("set_device_name", { name: nameDraft }), onStateChange)
                  }
                >
                  Rename
                </button>
              </div>
            </div>
          )}

          {(!caps || caps.has_bt_codec_mask) && (
            <div className="row-col">
              <span className="label">Enabled Bluetooth Codecs</span>
              <div className="codec-pills">
                {catalog.bt_codec_bits.map((c) => {
                  const supported = (supportedMask & c.bit) !== 0;
                  const active = (enabledMask & c.bit) !== 0;
                  return (
                    <button
                      key={c.bit}
                      className="chip-toggle"
                      aria-pressed={active}
                      disabled={!canControl || busy || !supported}
                      title={supported ? c.label : `${c.label} (not supported by firmware)`}
                      onClick={() => toggleCodecBit(c.bit)}
                    >
                      {c.label}
                    </button>
                  );
                })}
              </div>
            </div>
          )}

          {(!caps || caps.has_display) && (
            <div className="row">
              <span className="label">Wake Screen</span>
              <div className="segmented">
                <button
                  aria-pressed={state.wake_screen_power_only === false}
                  disabled={!canControl || busy}
                  onClick={() =>
                    runCmd(() => invoke<DeviceState>("set_wake_screen", { powerOnly: false }), onStateChange)
                  }
                >
                  Any Button
                </button>
                <button
                  aria-pressed={state.wake_screen_power_only === true}
                  disabled={!canControl || busy}
                  onClick={() =>
                    runCmd(() => invoke<DeviceState>("set_wake_screen", { powerOnly: true }), onStateChange)
                  }
                >
                  Power Only
                </button>
              </div>
            </div>
          )}

          {(!caps || caps.has_idle_power_off) && (
            <div className="row-col">
              <div className="row">
                <span className="label">Idle Auto Power-Off</span>
                <span className="tabular">
                  {state.idle_power_off_min === null
                    ? "—"
                    : state.idle_power_off_min === 0
                      ? "OFF"
                      : `${state.idle_power_off_min} min`}
                </span>
              </div>
              <input
                type="range"
                min={0}
                max={30}
                step={1}
                value={state.idle_power_off_min ?? 0}
                disabled={!canControl || busy}
                onChange={(e) => {
                  const v = Number(e.target.value);
                  onLocalPatch((s) => ({ ...s, idle_power_off_min: v }));
                }}
                onPointerUp={(e) =>
                  runCmd(
                    () =>
                      invoke<DeviceState>("set_idle_power_off", {
                        minutes: Number((e.target as HTMLInputElement).value),
                      }),
                    onStateChange,
                  )
                }
                onKeyUp={(e) =>
                  runCmd(
                    () =>
                      invoke<DeviceState>("set_idle_power_off", {
                        minutes: Number((e.target as HTMLInputElement).value),
                      }),
                    onStateChange,
                  )
                }
              />
            </div>
          )}

          {(!caps || caps.has_button_mapping) && (
            <>
              <div className="row">
                <span className="label">Lockscreen Buttons</span>
                <div className="segmented">
                  <button
                    aria-pressed={state.lockscreen_buttons === false}
                    disabled={!canControl || busy}
                    onClick={() =>
                      runCmd(() => invoke<DeviceState>("set_lockscreen_buttons", { enabled: false }), onStateChange)
                    }
                  >
                    OFF
                  </button>
                  <button
                    aria-pressed={state.lockscreen_buttons === true}
                    disabled={!canControl || busy}
                    onClick={() =>
                      runCmd(() => invoke<DeviceState>("set_lockscreen_buttons", { enabled: true }), onStateChange)
                    }
                  >
                    ON
                  </button>
                </div>
              </div>

              <div className="row">
                <span className="label">Prev Button (1× / 2×)</span>
                <div className="actions">
                  <select
                    aria-label="Prev single press"
                    disabled={!canControl || busy}
                    value={state.prev_single_action ?? 1}
                    onChange={(e) =>
                      runCmd(
                        () =>
                          invoke<DeviceState>("set_button_mapping", {
                            slot: "prev_single",
                            action: Number(e.target.value),
                          }),
                        onStateChange,
                      )
                    }
                  >
                    {PREV_SINGLE_OPTS.map((o) => (
                      <option key={o.id} value={o.id}>
                        1× {o.label}
                      </option>
                    ))}
                  </select>
                  <select
                    aria-label="Prev double press"
                    disabled={!canControl || busy}
                    value={state.prev_double_action ?? 2}
                    onChange={(e) =>
                      runCmd(
                        () =>
                          invoke<DeviceState>("set_button_mapping", {
                            slot: "prev_double",
                            action: Number(e.target.value),
                          }),
                        onStateChange,
                      )
                    }
                  >
                    {PREV_DOUBLE_OPTS.map((o) => (
                      <option key={o.id} value={o.id}>
                        2× {o.label}
                      </option>
                    ))}
                  </select>
                </div>
              </div>

              <div className="row">
                <span className="label">Next Button (1× / 2×)</span>
                <div className="actions">
                  <select
                    aria-label="Next single press"
                    disabled={!canControl || busy}
                    value={state.next_single_action ?? 1}
                    onChange={(e) =>
                      runCmd(
                        () =>
                          invoke<DeviceState>("set_button_mapping", {
                            slot: "next_single",
                            action: Number(e.target.value),
                          }),
                        onStateChange,
                      )
                    }
                  >
                    {NEXT_OPTS.map((o) => (
                      <option key={o.id} value={o.id}>
                        1× {o.label}
                      </option>
                    ))}
                  </select>
                  <select
                    aria-label="Next double press"
                    disabled={!canControl || busy}
                    value={state.next_double_action ?? 2}
                    onChange={(e) =>
                      runCmd(
                        () =>
                          invoke<DeviceState>("set_button_mapping", {
                            slot: "next_double",
                            action: Number(e.target.value),
                          }),
                        onStateChange,
                      )
                    }
                  >
                    {NEXT_OPTS.map((o) => (
                      <option key={o.id} value={o.id}>
                        2× {o.label}
                      </option>
                    ))}
                  </select>
                </div>
              </div>

              <div className="row">
                <span className="label">Volume Wheel (2×)</span>
                <select
                  aria-label="Wheel double press"
                  disabled={!canControl || busy}
                  value={state.wheel_double_action ?? 0}
                  onChange={(e) =>
                    runCmd(
                      () =>
                        invoke<DeviceState>("set_button_mapping", {
                          slot: "wheel_double",
                          action: Number(e.target.value),
                        }),
                      onStateChange,
                    )
                  }
                >
                  {WHEEL_DOUBLE_OPTS.map((o) => (
                    <option key={o.id} value={o.id}>
                      {o.label}
                    </option>
                  ))}
                </select>
              </div>
            </>
          )}

          {(!caps || caps.has_danger_zone) && (
            <div className="danger-zone">
              <span className="danger-title">Danger Zone</span>
              <div className="actions">
                {renderDangerButton("power_off", "Power Off", "Confirm Power Off")}
                {renderDangerButton("clear_pairing", "Clear Pairings", "Confirm Clear Pairings")}
                {renderDangerButton("factory_reset", "Factory Reset", "Confirm Factory Reset")}
              </div>
            </div>
          )}
        </article>
      )}
    </section>
  );
}
