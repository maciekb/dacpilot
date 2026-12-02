import { useEffect, useEffectEvent, useState } from "react";

import { btr17UserSlotLabel, isBtr17UserSlot } from "./btr17UserSlot";
import { BleCompanionPanel } from "./BleCompanionPanel";
import { UsbProfileSlotPicker } from "./UsbProfileSlotPicker";
import { UsbProfileRecoveryPanel } from "./UsbProfileRecoveryPanel";
import { UsbUnitPicker } from "./UsbUnitPicker";
import { UsbPresetSelect } from "./UsbPresetSelect";
import { AdvancedSettings } from "./AdvancedSettings";
import { CommitSlider } from "./CommitSlider";
import { tauriDacClient, type DacClient, type PeqTarget, type ProfileFeedback, type UsbSlotChoice } from "./dacClient";
import { DiagnosticsPanel } from "./DiagnosticsPanel";
import { PeqEditor, type UsbSlotDrafts } from "./PeqEditor";
import { ToggleSwitch } from "./ToggleSwitch";
import { useDacSession } from "./useDacSession";
import type { DeviceState, HeadphoneProfile, ProtocolFamily } from "./types";

type ActiveTab = "overview" | "equalizer" | "device" | "settings";

interface AppProps {
  client?: DacClient;
}

function formatProtocolLabel(p: ProtocolFamily): string {
  const map: Record<ProtocolFamily, string> = {
    fiio_gaia_v3_4: "GAIA v3.4",
    fiio_gaia_v3_1: "GAIA v3.1",
    fiio_usb_hid: "USB HID",
    fiio_gaia_legacy: "GAIA Legacy",
    qudelix: "Qudelix",
  };
  return map[p];
}

export function App({ client = tauriDacClient }: AppProps = {}) {
  const draftStore = useState<UsbSlotDrafts>({});
  const [activeTab, setActiveTab] = useState<ActiveTab>("overview");
  const {
    state,
    settings,
    profiles,
    nowPlaying,
    catalog,
    busy,
    error,
    setError,
    setState,
    setProfiles,
    runCmd,
    sendCommand,
    sendDanger,
    updateSetting,
    connect,
    disconnect,
    refresh,
  } = useDacSession(client);

  const [slotRequest, setSlotRequest] = useState<{
    profile: HeadphoneProfile; connection: number; unitId: string; target: PeqTarget; automatic?: boolean;
  } | null>(null);
  const [applied, setApplied] = useState<{ connection: number; slot: number; name: string } | null>(null);
  const usbUnit = state.usb_unit;
  const unitId = usbUnit?.id;
  const unitName = settings.named_usb_units.find((unit) => unit.id === unitId)?.name
    ?? (unitId?.startsWith("serial:") ? `BTR17 ${unitId.slice(7)}` : "BTR17");
  const suggestion = unitId && profiles.find((p) => p.id === settings.usb_profile_suggestion);
  const slotPicker = slotRequest && slotRequest.connection === usbUnit?.connection
    && slotRequest.unitId === usbUnit.id && slotRequest.target.generation === state.session_generation
    && (slotRequest.target.profile_revision == null || slotRequest.target.profile_revision === usbUnit.profile_revision)
    && slotRequest.target.preset === state.eq_preset ? slotRequest : null;

  useEffect(() => {
    if (slotRequest && !slotPicker && (state.session_generation ?? 0) >= slotRequest.target.generation) setSlotRequest(null);
  }, [slotPicker, slotRequest, state.session_generation]);

  useEffect(() => {
    if (applied && (state.session_generation ?? 0) >= applied.connection
        && (applied.connection !== usbUnit?.connection || applied.slot !== state.eq_preset)) {
      setApplied(null);
    }
  }, [applied, usbUnit?.connection, state.eq_preset, state.session_generation]);

  function recordAppliedProfile(profile: HeadphoneProfile, next: DeviceState) {
    if (!next.usb_unit || !isBtr17UserSlot(next.eq_preset)) return;
    const { connection } = next.usb_unit;
    const slot = next.eq_preset;
    setApplied({ connection, slot, name: profile.name });
    const key = `${connection}/${slot}`;
    draftStore[1]((prev) => {
      if (!prev[key]) return prev;
      const drafts = { ...prev };
      delete drafts[key];
      return drafts;
    });
  }

  const handleProfileFeedback = useEffectEvent((event: ProfileFeedback) => {
    setSlotRequest(null);
    setError(null);
    if (event.type === "failed") {
      setError(event.message);
    } else if (event.type === "choose_slot") {
      setSlotRequest({ profile: event.profile, connection: event.connection, unitId: event.unit_id, target: event.target });
    } else {
      const next = event.state;
      setState((current) => {
        if (next.usb_unit && current.usb_unit?.connection === next.usb_unit.connection
            && (current.session_generation ?? 0) <= (next.session_generation ?? 0)
            && (current.usb_unit.profile_revision ?? 0) < (next.usb_unit.profile_revision ?? 0)) return next;
        return current;
      });
      recordAppliedProfile(event.profile, next);
    }
  });

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | undefined;
    async function readFeedback() {
      try {
        const events = await client.takeProfileFeedback();
        if (active) events.forEach(handleProfileFeedback);
      } catch (error) {
        if (active) setError(String(error));
      }
    }
    void client.onProfileFeedback(readFeedback).then((stop) => {
      if (!active) return stop();
      unlisten = stop;
      // A native request may have reopened the window before it began listening.
      void readFeedback();
    }).catch((error) => { if (active) setError(String(error)); });
    return () => { active = false; unlisten?.(); };
  }, [client, setError]);

  async function applyProfile(profile: HeadphoneProfile, target: PeqTarget, choice?: UsbSlotChoice) {
    const next = await client.applyProfile(profile, target, choice);
    setState((current) => (current.session_generation ?? 0) <= (next.session_generation ?? 0) ? next : current);
    recordAppliedProfile(profile, next);
  }

  async function requestProfile(profile: HeadphoneProfile, target: PeqTarget = {
    generation: state.session_generation ?? 0, preset: state.eq_preset, profile_revision: usbUnit?.profile_revision,
  }) {
    if (usbUnit) {
      if (!usbUnit.id) throw new Error("Choose the connected BTR17 before applying a headphone profile.");
      if (settings.usb_profile_slots[usbUnit.id]?.[profile.id] === undefined) {
        if (state.eq_enabled === false) throw new Error("Enable EQ on the BTR17 and retry.");
        setSlotRequest({ profile, connection: usbUnit.connection, unitId: usbUnit.id, target });
        return;
      }
    }
    await applyProfile(profile, target);
  }

  function configureAutomaticUsbProfile(profileId: string | null, confirmSlot = false) {
    if (!usbUnit || !unitId) return;
    const profile = profileId && profiles.find((p) => p.id === profileId);
    if (profile && (confirmSlot || settings.usb_profile_slots[unitId]?.[profile.id] === undefined)) {
      setSlotRequest({ profile, connection: usbUnit.connection, unitId, automatic: true,
        target: { generation: state.session_generation ?? 0, preset: state.eq_preset, profile_revision: usbUnit.profile_revision } });
    } else {
      void runCmd(() => client.setAutomaticUsbProfile(usbUnit.connection, unitId, profileId));
    }
  }

  const caps = state.capabilities;
  const sections = state.display.sections;
  const canControl = state.connected;
  const isUsb = state.connected && state.transport === "usb_hid";
  const maxVol = state.volume_steps === "steps120" ? 120 : 60;
  const pillStatus = state.connected ? "connected" : state.stale ? "stale" : "idle";

  const showPeqTab = sections.peq_tab;
  const showDeviceTab = sections.device_tab;

  useEffect(() => {
    if (activeTab === "equalizer" && !showPeqTab) setActiveTab("overview");
    if (activeTab === "device" && !showDeviceTab) setActiveTab("overview");
  }, [activeTab, showPeqTab, showDeviceTab]);

  const activePresetLabel = state.display.active_eq_preset_label;

  const eqBadge =
    state.connected && state.eq_enabled && activePresetLabel && activePresetLabel !== "OFF"
      ? activePresetLabel
      : null;

  const showPlaybackControls = sections.overview_audio;
  const showQuickDeviceStrip = state.connected && sections.quick_device_strip;

  function stepVolume(delta: number) {
    if (!canControl || busy || state.volume === null) return;
    const next = Math.min(Math.max(state.volume + delta, 0), maxVol);
    if (next === state.volume) return;
    setState((s) => ({ ...s, volume: next }));
    void sendCommand({ type: "set_volume", value: next });
  }

  return (
    <div className="app-shell">
      <header className="app-chrome">
        <div className="chrome-inner">
          <div className="device-bar">
            <div className="device-identity">
              <span className="status-dot" data-status={pillStatus} aria-hidden="true" />
              <h1>{state.connected ? state.device_name || state.model : "DacPilot"}</h1>
              <span className="pill" data-status={pillStatus}>
                {state.connected
                  ? isUsb
                    ? `${state.ble_control_linked ? "USB + BLE" : "USB"} · ${state.display.usb_stream_label}`
                    : `BLE · ${state.display.codec_label}`
                  : state.stale
                    ? `${state.model} · Stale${settings.auto_switch ? " · Reconnecting…" : ""}`
                    : "Disconnected"}
              </span>
              {state.firmware_version && (
                <span className="meta-chip tabular">v{state.firmware_version}</span>
              )}
              {state.battery_percent !== null && (!caps || caps.has_battery) && (
                <span
                  className="battery-chip tabular"
                  data-low={state.battery_percent <= 20 ? "true" : "false"}
                  title={`Battery ${state.battery_percent}%`}
                >
                  <span className="battery-track" aria-hidden="true">
                    <span
                      className="battery-fill"
                      style={{ inlineSize: `${Math.min(Math.max(state.battery_percent, 0), 100)}%` }}
                    />
                  </span>
                  {state.battery_percent}%
                </span>
              )}
            </div>

            <div className="actions">
              {!state.connected ? (
                <>
                  <button
                    className="btn btn-primary"
                    disabled={busy}
                    onClick={() => void connect("auto")}
                  >
                    {busy ? "Connecting…" : "Auto Connect"}
                  </button>
                  <button
                    className="btn"
                    disabled={busy}
                    onClick={() => void connect("ble")}
                  >
                    BLE
                  </button>
                  <button
                    className="btn"
                    disabled={busy}
                    onClick={() => void connect("usb")}
                  >
                    USB
                  </button>
                </>
              ) : (
                <>
                  <button
                    className="btn btn-ghost"
                    disabled={busy}
                    onClick={() => void refresh()}
                  >
                    Refresh
                  </button>
                  <button
                    className="btn btn-ghost"
                    disabled={busy}
                    onClick={() => void disconnect()}
                  >
                    Disconnect
                  </button>
                </>
              )}
            </div>
          </div>

          <nav className="tabbar" role="tablist" aria-label="Main sections">
            <button
              role="tab"
              aria-selected={activeTab === "overview"}
              className="tab-btn"
              onClick={() => setActiveTab("overview")}
            >
              Overview
            </button>
            {showPeqTab && (
              <button
                role="tab"
                aria-selected={activeTab === "equalizer"}
                className="tab-btn"
                onClick={() => setActiveTab("equalizer")}
              >
                <span>Equalizer</span>
                {eqBadge && <span className="tab-badge">{eqBadge}</span>}
              </button>
            )}
            {showDeviceTab && (
              <button
                role="tab"
                aria-selected={activeTab === "device"}
                className="tab-btn"
                onClick={() => setActiveTab("device")}
              >
                Device
              </button>
            )}
            <button
              role="tab"
              aria-selected={activeTab === "settings"}
              className="tab-btn"
              onClick={() => setActiveTab("settings")}
            >
              <span>Settings</span>
              {settings.protocol_inspector_enabled && (
                <span className="tab-live-dot" title="Protocol Inspector active" aria-hidden="true" />
              )}
            </button>
          </nav>
        </div>
      </header>

      <div className="app-body">
        <main className="content-grid">
          {slotPicker && (
            <UsbProfileSlotPicker automatic={slotPicker.automatic} profile={slotPicker.profile} profiles={profiles} presets={catalog.eq_presets}
              unitName={unitName}
              assignments={settings.usb_profile_slots[slotPicker.unitId] ?? {}}
              onCancel={() => setSlotRequest(null)}
              onApply={(slot, previous_profile_id) => {
                setSlotRequest(null);
                void runCmd(() => applyProfile(slotPicker.profile, slotPicker.target, {
                  connection: slotPicker.connection, unit_id: slotPicker.unitId, slot, previous_profile_id,
                  ...(slotPicker.automatic ? { automatic: true } : {}),
                }));
              }} />
          )}
          {Object.entries(state.usb_profile_recoveries ?? {}).map(([id, interrupted]) => {
            const matching = isUsb && usbUnit?.id === id;
            if (state.connected && !matching) return null;
            const profile = profiles.find((p) => p.id === interrupted.profile_id);
            return <UsbProfileRecoveryPanel key={id} interrupted={interrupted}
              unitName={settings.named_usb_units.find((entry) => entry.id === id)?.name ?? `BTR17 (${id.replace(/^serial:/, "")})`}
              readback={matching ? state.usb_profile_readback : undefined} presets={catalog.eq_presets}
              assignedSlot={settings.usb_profile_slots[id]?.[interrupted.profile_id]} disabled={busy}
              onRead={matching ? refresh : undefined}
              onReapply={matching && profile ? () => { void runCmd(() => requestProfile(profile)); } : undefined} />;
          })}
          {applied && !state.usb_profile_recoveries?.[usbUnit?.id ?? ""] && applied.connection === usbUnit?.connection && applied.slot === state.eq_preset && (
            <p role="status">Applied {applied.name} to {btr17UserSlotLabel(applied.slot, catalog.eq_presets)}. Active curve verified.</p>
          )}
          {isUsb && state.usb_unit && (
            <UsbUnitPicker key={state.usb_unit.connection} unit={state.usb_unit}
              automaticProfile={(id) => state.usb_profile_recoveries?.[id] ? undefined : profiles.find((p) => p.id === settings.automatic_usb_profiles[id]
                && settings.usb_profile_slots[id]?.[p.id] !== undefined)}
              entries={settings.named_usb_units} busy={busy} onChoose={(connection, choice) => {
                void runCmd(() => client.chooseUsbUnit(connection, choice), (next) => {
                  const unit = next.usb_unit;
                  if (unit?.connection !== connection) return;
                  const profile = choice.type === "select" && unit.id === choice.id
                    && profiles.find((entry) => entry.id === choice.profile_id);
                  const verified = !!profile && !unit.automatic_notice && !next.usb_profile_recoveries?.[choice.id]
                    && settings.usb_profile_slots[choice.id]?.[profile.id] === next.eq_preset
                    && (unit.profile_revision ?? 0) > (usbUnit?.profile_revision ?? 0);
                  if (verified) recordAppliedProfile(profile, next);
                  setState((current) => {
                    if (current.usb_unit?.connection !== connection
                        || (current.usb_unit.profile_revision ?? 0) > (unit.profile_revision ?? 0)) return current;
                    if (verified && (current.session_generation ?? 0) <= (next.session_generation ?? 0)) return next;
                    return { ...current, usb_unit: unit };
                  });
                });
              }} />
          )}
          {usbUnit?.automatic_notice && <p role="status">{usbUnit.automatic_notice}</p>}
          {suggestion && (
            <section className="card">
              <h2>Automatic USB profile for {unitName}</h2>
              <p>Your previous USB profile was {suggestion.name}. Choose its USER slot to apply it on this unit.</p>
              <div className="actions">
                <button className="btn btn-primary" disabled={busy} onClick={() => configureAutomaticUsbProfile(suggestion.id, true)}>
                  Set up {suggestion.name} on {unitName}
                </button>
                <button className="btn" disabled={busy} onClick={() => configureAutomaticUsbProfile(null)}>Keep automatic profile off</button>
              </div>
            </section>
          )}
          {isUsb && state.ble_companion && (
            <BleCompanionPanel state={state} info={state.ble_companion} client={client}
              onError={setError} busy={busy} completeProfileSettings={(id) => runCmd(
                () => client.completeProfileSettings({ generation: state.session_generation ?? 0, preset: state.eq_preset, profile_revision: usbUnit?.profile_revision }, id),
                setState,
              )} />
          )}
          {error && (
            <div className="banner-error row">
              <span>{error}</span>
              <button className="btn btn-ghost btn-sm" onClick={() => setError(null)}>
                Dismiss
              </button>
            </div>
          )}

          {state.stale && !state.connected && (
            <div className="banner-warn">
              Device disconnected — showing last known state.
              {settings.auto_switch
                ? " Watching USB HID and BLE to reconnect automatically."
                : " Re-enable Auto-Switch or click Auto Connect."}
            </div>
          )}

          {activeTab === "overview" && (
            <div className="view-stack" role="tabpanel" aria-label="Overview">
              {settings.show_now_playing && nowPlaying && (
                <section className="now-playing-bar" aria-label="Now playing on host">
                  <span className="np-dot" data-playing={nowPlaying.playing ? "true" : "false"} />
                  <div className="np-meta">
                    <strong className="np-title">{nowPlaying.title}</strong>
                    {(nowPlaying.artist || nowPlaying.album) && (
                      <span className="label">
                        {[nowPlaying.artist, nowPlaying.album].filter(Boolean).join(" · ")}
                      </span>
                    )}
                  </div>
                  {nowPlaying.app && <span className="tag">{nowPlaying.app}</span>}
                </section>
              )}

              {showPlaybackControls ? (
                <article className="card">
                  <div className="card-header">
                    <h2>Playback &amp; Output</h2>
                  </div>

                  {(!caps || caps.has_volume) && (
                    <div className="volume-hero">
                      <div className="row">
                        <span className="label">Volume</span>
                        <div className="volume-readout">
                          <button
                            className="btn btn-icon btn-sm"
                            aria-label="Decrease volume"
                            disabled={!canControl || busy || state.volume === null || state.volume <= 0}
                            onClick={() => stepVolume(-1)}
                          >
                            −
                          </button>
                          <strong className="volume-number tabular">
                            {state.volume !== null ? state.volume : "—"}
                            <span className="volume-max"> / {maxVol}</span>
                          </strong>
                          <button
                            className="btn btn-icon btn-sm"
                            aria-label="Increase volume"
                            disabled={!canControl || busy || state.volume === null || state.volume >= maxVol}
                            onClick={() => stepVolume(1)}
                          >
                            +
                          </button>
                        </div>
                      </div>
                      <CommitSlider
                        ariaLabel="Master Volume"
                        min={0}
                        max={maxVol}
                        value={state.volume ?? 0}
                        disabled={!canControl || busy}
                        onDraftChange={(value) => setState((s) => ({ ...s, volume: value }))}
                        onCommit={(value) => void sendCommand({ type: "set_volume", value })}
                      />
                    </div>
                  )}

                  <div className="overview-controls">
                    {(!caps || caps.has_gain) && (
                      <div className="row">
                        <span className="label">Gain</span>
                        <div className="segmented">
                          <button
                            aria-pressed={state.gain === "low"}
                            disabled={!canControl || busy}
                            onClick={() => void sendCommand({ type: "set_gain", gain: "low" })}
                          >
                            Low
                          </button>
                          <button
                            aria-pressed={state.gain === "high"}
                            disabled={!canControl || busy}
                            onClick={() => void sendCommand({ type: "set_gain", gain: "high" })}
                          >
                            High
                          </button>
                        </div>
                      </div>
                    )}

                    {(!caps || caps.has_dac_filter) && (
                      <div className="row">
                        <span className="label">DAC Filter</span>
                        <select
                          aria-label="DAC Filter"
                          disabled={!canControl || busy}
                          value={state.dac_filter ?? 0}
                          onChange={(e) =>
                            void sendCommand({ type: "set_dac_filter", id: Number(e.target.value) })
                          }
                        >
                          {catalog.dac_filters.map((f) => (
                            <option key={f.id} value={f.id}>
                              {f.name}
                            </option>
                          ))}
                        </select>
                      </div>
                    )}

                    {!caps || caps.has_eq_switch ? (
                      <div className="row overview-eq-row">
                        <span className="label">Equalizer</span>
                        <div className="actions">
                          <select
                            aria-label="EQ Preset"
                            disabled={!canControl || busy}
                            value={state.eq_preset ?? 240}
                            onChange={(e) =>
                              void sendCommand({ type: "set_eq_preset", id: Number(e.target.value) })
                            }
                          >
                            {catalog.eq_presets.map((p) => (
                              <option key={p.id} value={p.id}>
                                {p.label}
                              </option>
                            ))}
                          </select>
                          <ToggleSwitch
                            label="Toggle Equalizer"
                            checked={state.eq_enabled === true}
                            disabled={!canControl || busy}
                            onChange={(enabled) =>
                              void sendCommand({ type: "set_eq_enabled", enabled })
                            }
                          />
                        </div>
                      </div>
                    ) : isUsb && caps?.has_peq ? (
                      <div className="row overview-eq-row">
                        <span className="label">USB PEQ Preset</span>
                        <div className="actions">
                          <UsbPresetSelect
                            state={state}
                            catalog={catalog}
                            disabled={busy}
                            onSelect={(id) => void sendCommand({ type: "set_eq_preset", id })}
                          />
                        </div>
                      </div>
                    ) : null}
                  </div>
                </article>
              ) : (
                <article className="card">
                  <div className="card-header">
                    <h2>USB Audio Output</h2>
                    <span className="pill" data-status="connected">
                      {state.display.usb_stream_label}
                    </span>
                  </div>
                  <div className="row wrap-row">
                    <span className="label">USB PEQ Preset</span>
                    <div className="actions">
                      <UsbPresetSelect
                        state={state}
                        catalog={catalog}
                        disabled={busy}
                        onSelect={(id) => void sendCommand({ type: "set_eq_preset", id })}
                      />
                      <button className="btn" onClick={() => setActiveTab("equalizer")}>
                        Open Equalizer →
                      </button>
                    </div>
                  </div>
                </article>
              )}

              {showPeqTab && (
                <article className="card">
                  <div className="card-header">
                    <h2>Headphone Profiles</h2>
                    <button className="btn btn-ghost btn-sm" onClick={() => setActiveTab("equalizer")}>
                      Edit in Equalizer →
                    </button>
                  </div>
                  {profiles.length === 0 ? (
                    <p className="muted-note">
                      No saved headphone profiles yet. Tune your curve in Equalizer and save a 1-click preset per headphone.
                    </p>
                  ) : (
                    <div className="profile-chips">
                      {profiles.map((p) => (
                        <button
                          key={p.id}
                          className="btn"
                          disabled={!canControl || busy}
                          title={`Apply ${p.name} (Preamp ${p.master_gain_db.toFixed(1)} dB)`}
                          onClick={() => void runCmd(() => requestProfile(p))}
                        >
                          {p.name}
                        </button>
                      ))}
                    </div>
                  )}
                </article>
              )}

              {showQuickDeviceStrip && (
                <article className="card card-compact">
                  <div className="quick-device-grid">
                    {caps?.has_display && (
                      <div className="quick-slider">
                        <span className="label">Brightness</span>
                        <CommitSlider
                          ariaLabel="Display Brightness"
                          min={1}
                          max={5}
                          value={state.brightness ?? 2}
                          disabled={!canControl || busy}
                          onDraftChange={(level) => setState((s) => ({ ...s, brightness: level }))}
                          onCommit={(level) => void sendCommand({ type: "set_brightness", level })}
                        />
                        <span className="tabular label">
                          {state.brightness !== null ? `${state.brightness}/5` : "—"}
                        </span>
                      </div>
                    )}

                    {caps?.has_charge_protection && (
                      <div className="row">
                        <span className="label">Charge Protection</span>
                        <ToggleSwitch
                          label="Charge Protection"
                          checked={state.charge_protection === true}
                          disabled={!canControl || busy}
                          onChange={(enabled) =>
                            void sendCommand({ type: "set_charge_protection", enabled })
                          }
                        />
                      </div>
                    )}

                    <button
                      className="btn btn-ghost btn-sm quick-more-btn"
                      onClick={() => setActiveTab("device")}
                    >
                      All Device Settings →
                    </button>
                  </div>
                </article>
              )}
            </div>
          )}

          {activeTab === "equalizer" && showPeqTab && (
            <div className="view-stack" role="tabpanel" aria-label="Equalizer">
              <PeqEditor
                draftStore={draftStore}
                client={client}
                state={state}
                catalog={catalog}
                profiles={profiles}
                busy={busy}
                onStateChange={setState}
                onLocalPatch={(updater) => setState(updater)}
                onApplyProfile={requestProfile}
                onProfilesChange={setProfiles}
                onError={setError}
                runCmd={runCmd}
              />
            </div>
          )}

          {activeTab === "device" && showDeviceTab && (
            <div className="view-stack" role="tabpanel" aria-label="Device settings">
              <AdvancedSettings
                state={state}
                catalog={catalog}
                busy={busy}
                onLocalPatch={(updater) => setState(updater)}
                onCommand={sendCommand}
                onDanger={sendDanger}
              />
            </div>
          )}

          {activeTab === "settings" && (
            <div className="view-stack" role="tabpanel" aria-label="Application settings">
              <article className="card">
                <h2>Desktop &amp; Automations</h2>
                <div className="settings-list">
                  <div className="row">
                    <div className="setting-copy">
                      <span>Auto-Switch BT ↔ USB</span>
                      <span className="label">Reconnect automatically when moving the hardware mode switch</span>
                    </div>
                    <ToggleSwitch
                      label="Auto-Switch BT and USB"
                      checked={settings.auto_switch}
                      disabled={busy}
                      onChange={(auto_switch) => updateSetting({ auto_switch })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Close Window to Tray</span>
                      <span className="label">Keep running in the menu bar when closing the window</span>
                    </div>
                    <ToggleSwitch
                      label="Close Window to Tray"
                      checked={settings.close_to_tray}
                      disabled={busy}
                      onChange={(close_to_tray) => updateSetting({ close_to_tray })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Launch at Login</span>
                      <span className="label">Start DacPilot automatically when you sign in</span>
                    </div>
                    <ToggleSwitch
                      label="Launch at Login"
                      checked={settings.autostart}
                      disabled={busy}
                      onChange={(autostart) => updateSetting({ autostart })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Now Playing Widget</span>
                      <span className="label">Show active host track in Overview</span>
                    </div>
                    <ToggleSwitch
                      label="Now Playing Widget"
                      checked={settings.show_now_playing}
                      disabled={busy}
                      onChange={(show_now_playing) => updateSetting({ show_now_playing })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Global Shortcuts</span>
                      <span className="label">
                        <kbd>{settings.shortcut_toggle_gain}</kbd> Gain ·{" "}
                        <kbd>{settings.shortcut_cycle_profile}</kbd> Cycle Profile
                      </span>
                    </div>
                    <ToggleSwitch
                      label="Global Shortcuts"
                      checked={settings.global_shortcuts_enabled}
                      disabled={busy}
                      onChange={(global_shortcuts_enabled) => updateSetting({ global_shortcuts_enabled })}
                    />
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Live Poll Interval</span>
                      <span className="label">BLE battery updates arrive instantly via push notifications</span>
                    </div>
                    <select
                      aria-label="Live Poll Interval"
                      disabled={busy}
                      value={settings.poll_interval_sec}
                      onChange={(e) => updateSetting({ poll_interval_sec: Number(e.target.value) })}
                    >
                      <option value={0}>Off (Manual)</option>
                      <option value={3}>Every 3s</option>
                      <option value={4}>Every 4s</option>
                      <option value={5}>Every 5s</option>
                      <option value={10}>Every 10s</option>
                      <option value={30}>Every 30s</option>
                    </select>
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>Auto-Profile on Bluetooth</span>
                      <span className="label">Apply a headphone profile automatically on BLE attach</span>
                    </div>
                    <select
                      aria-label="Auto-Profile on Bluetooth"
                      disabled={busy}
                      value={settings.auto_profile_ble_id ?? ""}
                      onChange={(e) =>
                        updateSetting({ auto_profile_ble_id: e.target.value ? e.target.value : null })
                      }
                    >
                      <option value="">None</option>
                      {profiles.map((p) => (
                        <option key={p.id} value={p.id}>
                          {p.name}
                        </option>
                      ))}
                    </select>
                  </div>

                  <div className="row">
                    <div className="setting-copy">
                      <span>{usbUnit ? `Automatic USB profile for ${unitName}` : "Auto-Profile on other USB DACs"}</span>
                      <span className="label">{usbUnit
                        ? unitId ? "Apply the assigned USER slot when this unit connects." : "Choose the connected BTR17 to configure its profile."
                        : "BTR17 profiles are configured per unit while connected."}</span>
                    </div>
                    <select
                      aria-label={usbUnit ? "Automatic USB profile" : "Auto-Profile on other USB DACs"}
                      disabled={busy || Boolean(usbUnit && !unitId)}
                      value={(usbUnit ? unitId && settings.automatic_usb_profiles[unitId] : settings.auto_profile_usb_id) ?? ""}
                      onChange={(e) => {
                        const id = e.target.value || null;
                        if (usbUnit) configureAutomaticUsbProfile(id);
                        else updateSetting({ auto_profile_usb_id: id });
                      }}
                    >
                      <option value="">Off</option>
                      {profiles.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}
                    </select>
                  </div>
                </div>
              </article>

              <DiagnosticsPanel
                client={client}
                inspectorEnabled={settings.protocol_inspector_enabled}
                onToggleInspector={(protocol_inspector_enabled) =>
                  updateSetting({ protocol_inspector_enabled })
                }
                busy={busy}
                onError={setError}
              />

              {catalog.supported_devices.length > 0 && (
                <details className="card devices-details">
                  <summary className="devices-summary">
                    <span>Supported DAC/AMP Drivers ({catalog.supported_devices.length})</span>
                    <span className="label">Multi-DAC Registry ▾</span>
                  </summary>
                  <div className="devices-grid">
                    {catalog.supported_devices.map((d) => {
                      const active = state.connected && state.driver_id === d.id;
                      return (
                        <div key={d.id} className="device-item" data-active={active ? "true" : "false"}>
                          <div className="row">
                            <strong>{d.model}</strong>
                            {d.verified_on_hardware && (
                              <span className="pill" data-status="connected">
                                Verified
                              </span>
                            )}
                          </div>
                          <div className="device-tags">
                            {d.ble_protocol && <span className="tag">{formatProtocolLabel(d.ble_protocol)}</span>}
                            {d.usb_protocol && <span className="tag">{formatProtocolLabel(d.usb_protocol)}</span>}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </details>
              )}
            </div>
          )}
        </main>
      </div>
    </div>
  );
}
