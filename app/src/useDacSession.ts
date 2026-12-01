import { useCallback, useEffect, useState } from "react";

import type { ConnectMode, DacClient } from "./dacClient";
import {
  DEFAULT_SETTINGS,
  EMPTY_CATALOG,
  EMPTY_STATE,
  type AppSettings,
  type DangerAction,
  type DeviceCatalog,
  type DeviceCommand,
  type DeviceState,
  type HeadphoneProfile,
  type NowPlayingInfo,
} from "./types";

export interface DacSession {
  client: DacClient;
  state: DeviceState;
  settings: AppSettings;
  profiles: HeadphoneProfile[];
  nowPlaying: NowPlayingInfo | null;
  catalog: DeviceCatalog;
  busy: boolean;
  error: string | null;
  setError: (msg: string | null) => void;
  setState: React.Dispatch<React.SetStateAction<DeviceState>>;
  setProfiles: React.Dispatch<React.SetStateAction<HeadphoneProfile[]>>;
  runCmd: <T>(fn: () => Promise<T>, onOk?: (res: T) => void) => Promise<void>;
  sendCommand: (command: DeviceCommand) => Promise<void>;
  sendDanger: (action: DangerAction) => Promise<void>;
  updateSetting: (patch: Partial<AppSettings>) => void;
  connect: (mode: ConnectMode) => Promise<void>;
  disconnect: () => Promise<void>;
  refresh: () => Promise<void>;
  applyProfile: (profile: HeadphoneProfile) => Promise<void>;
}

/**
 * Deep session hook owning event subscriptions, catalog refreshes, command dispatch,
 * optimistic local patches, and busy/error lifecycle over a `DacClient` seam.
 */
export function useDacSession(client: DacClient): DacSession {
  const [state, setState] = useState<DeviceState>(EMPTY_STATE);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [profiles, setProfiles] = useState<HeadphoneProfile[]>([]);
  const [nowPlaying, setNowPlaying] = useState<NowPlayingInfo | null>(null);
  const [catalog, setCatalog] = useState<DeviceCatalog>(EMPTY_CATALOG);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    client.getCatalog().then((c) => active && setCatalog(c)).catch(() => {});
    client.getState().then((s) => active && setState(s)).catch(() => {});
    client.getAppSettings().then((s) => active && setSettings(s)).catch(() => {});
    client.listProfiles().then((p) => active && setProfiles(p)).catch(() => {});
    client.getNowPlaying().then((np) => active && setNowPlaying(np)).catch(() => {});

    let unlistenState: (() => void) | undefined;
    let unlistenSettings: (() => void) | undefined;
    let unlistenNowPlaying: (() => void) | undefined;

    client.onDeviceState((s) => active && setState(s)).then((fn) => {
      if (!active) {
        fn();
      } else {
        unlistenState = fn;
      }
    });
    client.onAppSettings((s) => active && setSettings(s)).then((fn) => {
      if (!active) {
        fn();
      } else {
        unlistenSettings = fn;
      }
    });
    client.onNowPlaying((np) => active && setNowPlaying(np)).then((fn) => {
      if (!active) {
        fn();
      } else {
        unlistenNowPlaying = fn;
      }
    });

    return () => {
      active = false;
      unlistenState?.();
      unlistenSettings?.();
      unlistenNowPlaying?.();
    };
  }, [client]);

  useEffect(() => {
    let active = true;
    client.getCatalog().then((c) => active && setCatalog(c)).catch(() => {});
    return () => {
      active = false;
    };
  }, [client, state.driver_id, state.transport]);

  const runCmd = useCallback(async <T,>(fn: () => Promise<T>, onOk?: (res: T) => void) => {
    setBusy(true);
    setError(null);
    try {
      const res = await fn();
      onOk?.(res);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }, []);

  const sendCommand = useCallback(
    (command: DeviceCommand) => runCmd(() => client.executeCommand(command), setState),
    [client, runCmd],
  );

  const sendDanger = useCallback(
    (action: DangerAction) => runCmd(() => client.dangerAction(action, "CONFIRM"), setState),
    [client, runCmd],
  );

  const updateSetting = useCallback(
    (patch: Partial<AppSettings>) => {
      setSettings((prev) => {
        const next = { ...prev, ...patch };
        void runCmd(() => client.setAppSettings(next), setSettings);
        return next;
      });
    },
    [client, runCmd],
  );

  const connect = useCallback(
    (mode: ConnectMode) => runCmd(() => client.connectDevice(mode), setState),
    [client, runCmd],
  );

  const disconnect = useCallback(
    () => runCmd(() => client.disconnectDevice(), setState),
    [client, runCmd],
  );

  const refresh = useCallback(
    () => runCmd(() => client.refreshState(), setState),
    [client, runCmd],
  );

  const applyProfile = useCallback(
    (profile: HeadphoneProfile) => runCmd(() => client.applyProfile(profile), setState),
    [client, runCmd],
  );

  return {
    client,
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
    applyProfile,
  };
}
