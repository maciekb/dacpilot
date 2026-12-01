import { useEffect, useState } from "react";

import { CommitSlider } from "./CommitSlider";
import { ToggleSwitch } from "./ToggleSwitch";
import type {
  DangerAction,
  DeviceCatalog,
  DeviceCommand,
  DeviceState,
  ScreenRotation,
} from "./types";

interface AdvancedSettingsProps {
  state: DeviceState;
  catalog: DeviceCatalog;
  busy: boolean;
  onLocalPatch: (updater: (prev: DeviceState) => DeviceState) => void;
  onCommand: (command: DeviceCommand) => Promise<void>;
  onDanger: (action: DangerAction) => Promise<void>;
}

const ROTATION_OPTIONS: { rotation: ScreenRotation; label: string }[] = [
  { rotation: "deg0", label: "0°" },
  { rotation: "deg90", label: "90°" },
  { rotation: "deg180", label: "180°" },
  { rotation: "deg270", label: "270°" },
];

export function AdvancedSettings({
  state,
  catalog,
  busy,
  onLocalPatch,
  onCommand,
  onDanger,
}: AdvancedSettingsProps) {
  const caps = state.capabilities;
  const sections = state.display.sections;
  const canControl = state.connected;
  const maxVol = state.volume_steps === "steps120" ? 120 : 60;
  const [nameDraft, setNameDraft] = useState(state.device_name ?? "");
  const [armedDanger, setArmedDanger] = useState<DangerAction | null>(null);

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

  const bal = state.channel_balance_db ?? 0;
  const balLabel = bal === 0 ? "Center (0 dB)" : bal < 0 ? `L ${Math.abs(bal)} dB` : `R ${bal} dB`;
  const h2 = state.distortion_h2 ?? 0;
  const h3 = state.distortion_h3 ?? 0;
  const enabledMask = state.bt_codecs_mask ?? 0;
  const supportedMask = state.bt_codecs_supported_mask ?? 0x7f;

  function toggleCodecBit(bit: number) {
    const next = (enabledMask & bit) !== 0 ? enabledMask & ~bit : enabledMask | bit;
    if (next === 0) return;
    void onCommand({ type: "set_bt_codecs_mask", mask: next });
  }

  function renderDangerButton(kind: DangerAction, label: string, confirmLabel: string) {
    const armed = armedDanger === kind;
    return armed ? (
      <div className="actions">
        <button
          className="btn btn-danger"
          disabled={!canControl || busy}
          onClick={() => {
            setArmedDanger(null);
            void onDanger(kind);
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
    <>
      {sections.display_power_card && (
        <article className="card">
          <h2>Display &amp; Power</h2>
          <div className="settings-list">
            {(!caps || caps.has_display) && (
              <>
                <div className="row-col">
                  <div className="row">
                    <span>Display Brightness</span>
                    <span className="tabular label">
                      {state.brightness !== null ? `${state.brightness} / 5` : "—"}
                    </span>
                  </div>
                  <CommitSlider
                    ariaLabel="Display Brightness"
                    min={1}
                    max={5}
                    value={state.brightness ?? 2}
                    disabled={!canControl || busy}
                    onDraftChange={(level) => onLocalPatch((s) => ({ ...s, brightness: level }))}
                    onCommit={(level) => void onCommand({ type: "set_brightness", level })}
                  />
                </div>

                <div className="row">
                  <span>Screen Timeout</span>
                  <select
                    aria-label="Screen Timeout"
                    disabled={!canControl || busy}
                    value={state.screen_timeout_sec ?? 15}
                    onChange={(e) =>
                      void onCommand({ type: "set_screen_timeout", seconds: Number(e.target.value) })
                    }
                  >
                    {(() => {
                      const base = [5, 10, 15, 20, 25, 30];
                      const cur = state.screen_timeout_sec;
                      const opts =
                        cur !== null && !base.includes(cur) ? [...base, cur].sort((a, b) => a - b) : base;
                      return opts.map((s) => (
                        <option key={s} value={s}>
                          {s === 0 ? "Never" : `${s}s`}
                        </option>
                      ));
                    })()}
                  </select>
                </div>

                <div className="row">
                  <span>Wake Screen</span>
                  <div className="segmented">
                    <button
                      aria-pressed={state.wake_screen_power_only === false}
                      disabled={!canControl || busy}
                      onClick={() =>
                        void onCommand({ type: "set_wake_screen_power_only", power_only: false })
                      }
                    >
                      Any Button
                    </button>
                    <button
                      aria-pressed={state.wake_screen_power_only === true}
                      disabled={!canControl || busy}
                      onClick={() =>
                        void onCommand({ type: "set_wake_screen_power_only", power_only: true })
                      }
                    >
                      Power Only
                    </button>
                  </div>
                </div>
              </>
            )}

            {(!caps || caps.has_screen_rotation) && (
              <div className="row">
                <span>Screen Rotation</span>
                <div className="segmented">
                  {ROTATION_OPTIONS.map((r) => (
                    <button
                      key={r.rotation}
                      aria-pressed={state.screen_rotation === r.rotation}
                      disabled={!canControl || busy}
                      onClick={() =>
                        void onCommand({ type: "set_screen_rotation", rotation: r.rotation })
                      }
                    >
                      {r.label}
                    </button>
                  ))}
                </div>
              </div>
            )}

            {(!caps || caps.has_charge_protection) && (
              <div className="row">
                <div className="setting-copy">
                  <span>Charge Protection</span>
                  <span className="label">Limit battery charge to extend long-term battery health</span>
                </div>
                <ToggleSwitch
                  label="Charge Protection"
                  checked={state.charge_protection === true}
                  disabled={!canControl || busy}
                  onChange={(enabled) => void onCommand({ type: "set_charge_protection", enabled })}
                />
              </div>
            )}

            {(!caps || caps.has_idle_power_off) && (
              <div className="row-col">
                <div className="row">
                  <span>Idle Auto Power-Off</span>
                  <span className="tabular label">
                    {state.idle_power_off_min === null
                      ? "—"
                      : state.idle_power_off_min === 0
                        ? "OFF"
                        : `${state.idle_power_off_min} min`}
                  </span>
                </div>
                <CommitSlider
                  ariaLabel="Idle Auto Power-Off"
                  min={0}
                  max={30}
                  value={state.idle_power_off_min ?? 0}
                  disabled={!canControl || busy}
                  onDraftChange={(minutes) =>
                    onLocalPatch((s) => ({ ...s, idle_power_off_min: minutes }))
                  }
                  onCommit={(minutes) => void onCommand({ type: "set_idle_power_off", minutes })}
                />
              </div>
            )}

            {(!caps || caps.has_car_mode) && (
              <div className="row">
                <div className="setting-copy">
                  <span>Car Mode</span>
                  <span className="label">Power on and off automatically with USB power</span>
                </div>
                <ToggleSwitch
                  label="Car Mode"
                  checked={state.car_mode === true}
                  disabled={!canControl || busy}
                  onChange={(enabled) => void onCommand({ type: "set_car_mode", enabled })}
                />
              </div>
            )}
          </div>
        </article>
      )}

      {sections.audio_card && (
        <article className="card">
          <h2>Audio Fine-Tuning</h2>
          <div className="settings-list">
            {(!caps || caps.volume_scales.length > 1) && (
              <div className="row">
                <div className="setting-copy">
                  <span>Volume Steps</span>
                  <span className="label">Granularity of the hardware volume wheel</span>
                </div>
                <div className="segmented">
                  <button
                    aria-pressed={state.volume_steps === "steps60"}
                    disabled={!canControl || busy}
                    onClick={() => void onCommand({ type: "set_volume_steps", steps: "steps60" })}
                  >
                    60
                  </button>
                  <button
                    aria-pressed={state.volume_steps === "steps120"}
                    disabled={!canControl || busy}
                    onClick={() => void onCommand({ type: "set_volume_steps", steps: "steps120" })}
                  >
                    120
                  </button>
                </div>
              </div>
            )}

            {(!caps || caps.has_volume_limit) && (
              <div className="row-col">
                <div className="row">
                  <span>Volume Limit</span>
                  <span className="tabular label">
                    {state.volume_limit !== null ? `${state.volume_limit} / ${maxVol}` : "—"}
                  </span>
                </div>
                <CommitSlider
                  ariaLabel="Volume Limit"
                  min={20}
                  max={maxVol}
                  value={state.volume_limit ?? maxVol}
                  disabled={!canControl || busy}
                  onDraftChange={(limit) => onLocalPatch((s) => ({ ...s, volume_limit: limit }))}
                  onCommit={(limit) => void onCommand({ type: "set_volume_limit", limit })}
                />
              </div>
            )}

            {(!caps || caps.has_channel_balance) && (
              <div className="row-col">
                <div className="row">
                  <span>Channel Balance</span>
                  <span className="tabular label">{balLabel}</span>
                </div>
                <CommitSlider
                  ariaLabel="Channel Balance"
                  min={-12}
                  max={12}
                  value={bal}
                  disabled={!canControl || busy}
                  onDraftChange={(db) => onLocalPatch((s) => ({ ...s, channel_balance_db: db }))}
                  onCommit={(db) => void onCommand({ type: "set_channel_balance", db })}
                />
              </div>
            )}

            {(!caps || caps.has_call_tip_volume) && (
              <div className="dual-sliders">
                <div className="row-col">
                  <div className="row">
                    <span>Call Volume</span>
                    <span className="tabular label">
                      {state.call_volume !== null ? `${state.call_volume} / ${maxVol}` : "—"}
                    </span>
                  </div>
                  <CommitSlider
                    ariaLabel="Call Volume"
                    min={0}
                    max={maxVol}
                    value={state.call_volume ?? 0}
                    disabled={!canControl || busy}
                    onDraftChange={(value) => onLocalPatch((s) => ({ ...s, call_volume: value }))}
                    onCommit={(value) => void onCommand({ type: "set_call_volume", value })}
                  />
                </div>

                <div className="row-col">
                  <div className="row">
                    <span>Prompt / Tip Volume</span>
                    <span className="tabular label">
                      {state.tip_volume !== null ? `${state.tip_volume} / ${maxVol}` : "—"}
                    </span>
                  </div>
                  <CommitSlider
                    ariaLabel="Prompt / Tip Volume"
                    min={0}
                    max={maxVol}
                    value={state.tip_volume ?? 0}
                    disabled={!canControl || busy}
                    onDraftChange={(value) => onLocalPatch((s) => ({ ...s, tip_volume: value }))}
                    onCommit={(value) => void onCommand({ type: "set_tip_volume", value })}
                  />
                </div>
              </div>
            )}

            {(!caps || caps.has_distortion_comp) && (
              <div className="dual-sliders">
                <div className="row-col">
                  <div className="row">
                    <span>Harmonic Distortion H2</span>
                    <span className="tabular label">{h2} / 5</span>
                  </div>
                  <CommitSlider
                    ariaLabel="Harmonic Distortion H2"
                    min={0}
                    max={5}
                    value={h2}
                    disabled={!canControl || busy}
                    onDraftChange={(nextH2) =>
                      onLocalPatch((s) => ({ ...s, distortion_h2: nextH2 }))
                    }
                    onCommit={(nextH2) =>
                      void onCommand({ type: "set_distortion_comp", h2: nextH2, h3 })
                    }
                  />
                </div>

                <div className="row-col">
                  <div className="row">
                    <span>Harmonic Distortion H3</span>
                    <span className="tabular label">{h3} / 5</span>
                  </div>
                  <CommitSlider
                    ariaLabel="Harmonic Distortion H3"
                    min={0}
                    max={5}
                    value={h3}
                    disabled={!canControl || busy}
                    onDraftChange={(nextH3) =>
                      onLocalPatch((s) => ({ ...s, distortion_h3: nextH3 }))
                    }
                    onCommit={(nextH3) =>
                      void onCommand({ type: "set_distortion_comp", h2, h3: nextH3 })
                    }
                  />
                </div>
              </div>
            )}
          </div>
        </article>
      )}

      {sections.bt_buttons_card && (
        <article className="card">
          <h2>Bluetooth, USB &amp; Hardware Buttons</h2>
          <div className="settings-list">
            {(!caps || caps.has_device_rename) && (
              <div className="row-col">
                <span>Bluetooth Device Name</span>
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
                    onClick={() => void onCommand({ type: "set_device_name", name: nameDraft })}
                  >
                    Rename
                  </button>
                </div>
              </div>
            )}

            {(!caps || caps.has_bt_codec_mask) && (
              <div className="row-col">
                <span>Enabled Bluetooth Codecs</span>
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

            {(!caps || caps.has_bt_multipoint) && (
              <div className="row">
                <div className="setting-copy">
                  <span>BT Multipoint</span>
                  <span className="label">Connect to two Bluetooth source devices simultaneously</span>
                </div>
                <ToggleSwitch
                  label="BT Multipoint"
                  checked={state.bt_multipoint === true}
                  disabled={!canControl || busy}
                  onChange={(enabled) => void onCommand({ type: "set_bt_multipoint", enabled })}
                />
              </div>
            )}

            {(!caps || caps.has_uac_mode) && (
              <div className="row">
                <div className="setting-copy">
                  <span>USB Audio Class</span>
                  <span className="label">UAC 2.0 for Hi-Res PCM/DSD, UAC 1.0 for consoles</span>
                </div>
                <div className="segmented">
                  <button
                    aria-pressed={state.uac_mode === "uac1"}
                    disabled={!canControl || busy}
                    onClick={() => void onCommand({ type: "set_uac_mode", mode: "uac1" })}
                  >
                    UAC 1.0
                  </button>
                  <button
                    aria-pressed={state.uac_mode === "uac2"}
                    disabled={!canControl || busy}
                    onClick={() => void onCommand({ type: "set_uac_mode", mode: "uac2" })}
                  >
                    UAC 2.0
                  </button>
                </div>
              </div>
            )}

            {(!caps || caps.has_button_mapping) && (
              <>
                <div className="row">
                  <span>Lockscreen Buttons</span>
                  <ToggleSwitch
                    label="Lockscreen Buttons"
                    checked={state.lockscreen_buttons === true}
                    disabled={!canControl || busy}
                    onChange={(enabled) =>
                      void onCommand({ type: "set_lockscreen_buttons", enabled })
                    }
                  />
                </div>

                <div className="row wrap-row">
                  <span>Prev Button (1× / 2×)</span>
                  <div className="actions">
                    <select
                      aria-label="Prev single press"
                      disabled={!canControl || busy}
                      value={state.prev_single_action ?? 1}
                      onChange={(e) =>
                        void onCommand({
                          type: "set_button_mapping",
                          slot: "prev_single",
                          action: Number(e.target.value),
                        })
                      }
                    >
                      {catalog.button_options.prev_single.map((o) => (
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
                        void onCommand({
                          type: "set_button_mapping",
                          slot: "prev_double",
                          action: Number(e.target.value),
                        })
                      }
                    >
                      {catalog.button_options.prev_double.map((o) => (
                        <option key={o.id} value={o.id}>
                          2× {o.label}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                <div className="row wrap-row">
                  <span>Next Button (1× / 2×)</span>
                  <div className="actions">
                    <select
                      aria-label="Next single press"
                      disabled={!canControl || busy}
                      value={state.next_single_action ?? 1}
                      onChange={(e) =>
                        void onCommand({
                          type: "set_button_mapping",
                          slot: "next_single",
                          action: Number(e.target.value),
                        })
                      }
                    >
                      {catalog.button_options.next.map((o) => (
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
                        void onCommand({
                          type: "set_button_mapping",
                          slot: "next_double",
                          action: Number(e.target.value),
                        })
                      }
                    >
                      {catalog.button_options.next.map((o) => (
                        <option key={o.id} value={o.id}>
                          2× {o.label}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>

                <div className="row">
                  <span>Volume Wheel (2×)</span>
                  <select
                    aria-label="Wheel double press"
                    disabled={!canControl || busy}
                    value={state.wheel_double_action ?? 0}
                    onChange={(e) =>
                      void onCommand({
                        type: "set_button_mapping",
                        slot: "wheel_double",
                        action: Number(e.target.value),
                      })
                    }
                  >
                    {catalog.button_options.wheel_double.map((o) => (
                      <option key={o.id} value={o.id}>
                        {o.label}
                      </option>
                    ))}
                  </select>
                </div>
              </>
            )}
          </div>
        </article>
      )}

      {sections.danger_zone && (
        <details className="card danger-card">
          <summary className="devices-summary">
            <span className="danger-title">Danger Zone</span>
            <span className="label">Power Off, Clear Pairings, Factory Reset ▾</span>
          </summary>
          <div className="danger-body">
            <p className="muted-note">
              Destructive hardware actions require two-step confirmation before sending commands to the device.
            </p>
            <div className="actions">
              {renderDangerButton("power_off", "Power Off", "Confirm Power Off")}
              {renderDangerButton("clear_pairing", "Clear Pairings", "Confirm Clear Pairings")}
              {renderDangerButton("factory_reset", "Factory Reset", "Confirm Factory Reset")}
            </div>
          </div>
        </details>
      )}
    </>
  );
}
