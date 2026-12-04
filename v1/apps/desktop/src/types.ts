export type ChannelHealth =
  | { state: "ready" }
  | { state: "degraded"; code: string; hint: string }
  | { state: "unavailable"; code: string; hint: string }
  | { state: "not_applicable" };

/** The 0416:0602 USB receiver's own driver state (Windows), independent of the active remote. */
export interface UsbReceiverState {
  present: boolean;
  taken_over: boolean;
}

export interface SourceStatus {
  source_id: string;
  transport: string;
  keys: ChannelHealth;
  voice: ChannelHealth;
  exclusive_keys: boolean;
}

export interface GridCellData {
  title: string;
  action: ActionData;
}

export interface MacroStepData {
  action: ActionData;
  delay_ms: number;
}

export interface ActionData {
  kind: string;
  keys?: string[];
  target?: string;
  application?: string;
  text?: string;
  enter?: boolean;
  cells?: GridCellData[];
  steps?: MacroStepData[];
  spec?: Record<string, unknown>;
}

export interface RawKeyPacketData {
  source?: string;
  transport?: string;
  vendor?: number;
  product?: number;
  interface?: number | null;
  report_id?: number | null;
  usage_page?: number | null;
  usage?: number | null;
  press_hex?: string;
  release_hex?: string;
}

export interface ButtonData {
  id: string;
  name: string;
  trigger: string;
  extra_triggers?: string[];
  role?: string;
  rect: [number, number, number, number];
  action: ActionData;
  double_action: ActionData;
  long_action: ActionData;
  raw_packet?: RawKeyPacketData | null;
}

export type GestureSlot = "single" | "double" | "long";

export interface AppLayerData {
  id: string;
  app_id: string;
  name: string;
  enabled: boolean;
  overrides: Record<string, Partial<Record<GestureSlot, ActionData>>>;
}

export interface ProfileData {
  id: string;
  name: string;
  vendor: number;
  product: number;
  image?: string;
  version: number;
  buttons: ButtonData[];
  app_layers: AppLayerData[];
}

export interface ConnectionData {
  transport: "USB" | "蓝牙";
  vendor: number;
  product: number;
  units?: string[];
  vendor_id_source?: number | null;
}

export interface VoiceConfigData {
  mic_source: "disabled" | "computer" | "remote";
  preset: "system_dictation" | "wechat" | "doubao" | "iflytek" | "custom";
  trigger_keys: string[];
  trigger_mode: "hold" | "toggle" | "manual";
  record_mode: "hold" | "toggle";
  input_routing?: "auto" | "fixed";
  output_device?: string;
  gain_db: number;
  auto_focus: boolean;
  app_layers_enabled: boolean;
}

export interface RemoteData {
  id: string;
  name: string;
  connections: ConnectionData[];
  voice_protocol?: string | null;
  voice: VoiceConfigData;
  active_profile_id: string;
  profiles: ProfileData[];
}

export interface RemoteLibraryData {
  version: number;
  active: string;
  remotes: RemoteData[];
  settings?: Record<string, unknown>;
}

export interface PermissionsSnapshot {
  accessibility_granted: boolean;
  input_monitoring_granted: boolean;
  virtual_mic_installed: boolean;
  driver_service_installed: boolean;
  platform: string;
}

export interface DetectedDevice {
  id: string;
  name: string;
  transport: string;
  vendor: number;
  product: number;
  vendor_id_source?: number | null;
  voice_protocol?: string | null;
  exclusive_ready: boolean;
  needs_takeover: boolean;
  instance_id?: string | null;
}

/** Connected HID device without readable key interfaces (「没检测到我的设备？」). */
export interface UnlistedDevice {
  name: string;
  transport: string;
  vendor: number;
  product: number;
  collections: [number, number][];
  pages: number[];
  listed: boolean;
  /** Paired with the computer's own Bluetooth, but the OS refused to load its keys. */
  rejected_by_system?: boolean;
}

export interface DiscoveredBtDongle {
  vendor: number;
  product: number;
  is_rtk: boolean;
  label: string;
  instance_id?: string | null;
  /** Windows only: `direct` (the app drives it), `system` (Windows Bluetooth driver) or `failed`
   * (the Windows driver did not load). Absent on macOS, where no switch is needed. */
  mode?: "direct" | "system" | "failed";
}

export interface CommonActionEntry {
  target: string;
  name: string;
}

export interface RunningAppInfo {
  app_id: string;
  name: string;
  pid: number;
}

export interface LaunchableAppInfo {
  name: string;
  path: string;
  source?: string;
}

export interface AppMenuEntry {
  path: string[];
  display: string;
  shortcut?: string;
}

export interface ChatFocusAppEntry {
  name: string;
  mode: "auto" | "manual" | string;
  enabled: boolean;
  spec?: {
    app_name?: string;
    role: string;
    label: string;
    signature: string;
  } | null;
  locator?: unknown;
  /** Learned message-history area; absent = found automatically. */
  history_spec?: {
    app_name?: string;
    role: string;
    label: string;
    signature: string;
  } | null;
  /** 「翻页键滚动聊天记录」 */
  page_scroll?: boolean;
}

/** Latest chat-focus outcome for one app (runtime only, not saved). */
export interface ChatFocusStatusEntry {
  app: string;
  code: string;
  message: string;
  at_ms: number;
}

export interface ChatFocusConfigData {
  enabled: boolean;
  voice_auto_focus: boolean;
  apps: Record<string, ChatFocusAppEntry>;
}

export type HudSnapshot =
  | { kind: "hidden" }
  | {
      kind: "grid";
      title: string;
      cells: { index: number; title: string; action_kind: string; empty: boolean }[];
      selected: number;
    }
  | {
      kind: "nine_key";
      mode_label: string;
      draft: string;
      candidates: string[];
      selected: number;
      symbol_mode: boolean;
      notice: string;
      /** Pinyin spelled by the selected candidate. */
      pinyin?: string;
      /** Keypad digit just pressed (lit briefly). */
      highlight?: string;
      /** Remote key names for the control slots (left/right/confirm/mode/back). */
      key_names?: Record<string, string>;
    }
  | {
      kind: "cheat_sheet";
      remote_name: string;
      profile_name: string;
      entries: { name: string; tap: string; double: string; hold: string; rect: number[] }[];
      remote_id?: string;
      profile_id?: string;
      /** Active app layer id; empty for the global layer. */
      layer_id?: string;
    }
  | { kind: "app_switcher" }
  | { kind: "voice_status"; label: string; remote_mic: boolean; level: number }
  | {
      kind: "mouse_move";
      active_dir?: string;
      left_held?: boolean;
      opener_label?: string;
      ok_label?: string;
      back_label?: string;
    }
  | { kind: "toast"; message: string; is_error: boolean };

export interface ImportSummaryData {
  imported_remotes: number;
  imported_profiles: number;
  imported_buttons: number;
  raw_packets_present: number;
  photos_present: number;
}

export interface ImportBackupResponse {
  library: RemoteLibraryData;
  summary: ImportSummaryData;
  revision?: string | null;
}

export type UiNotification =
  | { type: "toast"; message: string; is_error: boolean }
  | ({ type: "hud_changed"; kind?: string } & Record<string, unknown>)
  | ({ type: "status_changed" } & Record<string, unknown>)
  | { type: "learned_key"; trigger: string; down?: boolean; raw_packet?: RawKeyPacketData | null }
  | {
      type: "key_pressed";
      button_id: string;
      button_name: string;
      down: boolean;
      configured: boolean;
      layer_name?: string | null;
    }
  | { type: "library_changed" }
  | { type: "keys_dropped"; vendor: number; product: number }
  | { type: "voice_active"; active: boolean }
  | { type: "voice_level"; level: number }
  | { type: "battery"; remote_id: string; percent: number | null };

export interface DiagnosticsBundle {
  version: string;
  platform: string;
  source_status: SourceStatus;
  permissions?: PermissionsSnapshot;
  recent_events: unknown[];
}

export interface ReleaseInfoData {
  version: string;
  published_at: string;
  notes: string;
  release_url: string;
  asset_name: string;
  download_url: string;
  expected_sha256?: string | null;
  checksums_url?: string | null;
  signature_url?: string | null;
  signature_verified?: boolean;
  size_bytes?: number | null;
}

export interface UpdateSettingsSnapshot {
  current_version: string;
  platform_target: string;
  auto_check: boolean;
  feed_url: string;
  default_feed_url: string;
  skipped_version: string;
  backups_dir: string;
}

export interface UpdateCheckResult {
  current_version: string;
  platform_target: string;
  available: boolean;
  skipped: boolean;
  feed_url: string;
  release?: ReleaseInfoData | null;
}

export interface UpdateProgressEvent {
  stage: "backing_up" | "downloading" | "verifying" | "ready" | "cancelled" | "error" | string;
  downloaded_bytes: number;
  total_bytes?: number | null;
  percent: number;
  message: string;
}

export interface DownloadedUpdateData {
  version: string;
  asset_name: string;
  file_path: string;
  sha256: string;
  sha256_verified: boolean;
  signature_verified?: boolean;
  size_bytes: number;
  backup_path?: string | null;
}
