export interface Instance {
  id: string;
  name: string;
  edition: "rust" | "java";
  game_version: string;
  loader: string;
  game_dir: string;
  banner: string;
  icon: string;
  memory_min_mb: number;
  memory_max_mb: number;
  java_args: string;
  created_at: string;
  last_played: string | null;
  loader_version?: string | null;
}

export type Tab = "home" | "instances" | "mods" | "customize" | "settings" | "servers";

/** The edition name shown on play buttons and instance tiles. */
export function editionLabel(edition: Instance["edition"]): string {
  return edition === "rust" ? "Rust Edition" : "Java Edition";
}

export interface Account {
  id: string;
  username: string;
  uuid: string;
  is_offline: boolean;
  skin_preset: string | null;
  cape_preset: string | null;
  skin_url?: string | null;
  cape_data?: string | null;
  skin_slim?: boolean;
  is_active: boolean;
}

export type ServerBackend = "java" | "pumpkin";
export type ServerEngine = "vanilla" | "paper" | "pufferfish" | "fabric" | "forge" | "neoforge" | "pumpkin";
export type ResourceMode = "client_priority" | "balanced" | "server_priority";

export interface AutomationConfig {
  auto_start: boolean;
  auto_stop_idle_minutes: number;
  restart_on_crash: boolean;
  scheduled_backup_minutes: number;
  scheduled_restart_minutes: number;
  backup_retention_count: number;
  backup_before_update: boolean;
  storage_limit_mb: number;
  startup_commands: string[];
  shutdown_commands: string[];
}

export interface BackendCapabilities {
  backend: ServerBackend;
  engine: ServerEngine;
  label: string;
  supports_plugins: boolean;
  supports_mods: boolean;
  supports_tps_query: boolean;
  supports_eula: boolean;
  supports_jvm_heap: boolean;
  supports_worlds: boolean;
  config_file: string;
  addon_kind?: "plugin" | "mod" | null;
  compatible_switch_targets: ServerEngine[];
  compatibility_note: string;
}

export interface ManagedServer {
  id: string;
  name: string;
  backend: ServerBackend;
  engine: ServerEngine;
  game_version: string;
  loader_version?: string | null;
  port: number;
  memory_mb: number;
  motd: string;
  max_players: number;
  online_mode: boolean;
  white_list: boolean;
  gamemode: string;
  difficulty: string;
  eula_accepted: boolean;
  requires_approval: boolean;
  custom_binary_path?: string | null;
  resource_mode?: ResourceMode;
  automation?: AutomationConfig;
  shared_players?: string[];
  share_all_fugo?: boolean;
  server_dir: string;
  created_at: string;
}

export interface ConnectivityCandidate {
  kind: string;
  addr: string;
  priority: number;
}

export interface ConnectivityCheck {
  method: string;
  status: "ok" | "unavailable" | "failed" | string;
  detail: string;
}

export interface ConnectivityReport {
  mode: string;
  reachable_externally: boolean;
  summary: string;
  fallback_reason?: string | null;
  checks: ConnectivityCheck[];
  candidates: ConnectivityCandidate[];
}

export interface TunnelerTool {
  id: string;
  label: string;
  available: boolean;
  binary_path?: string | null;
  note: string;
  can_auto_install?: boolean;
}

export interface TunnelerInfo {
  tool: string;
  public_addr?: string | null;
  running: boolean;
  status: string;
}

export interface PendingJoinRequest {
  request_id: string;
  username: string;
  p2p_udp_candidate?: string | null;
  status: string;
}

export interface PerformanceSample {
  timestamp: number;
  cpu_percent: number;
  memory_mb: number;
  tps?: number | null;
  mspt?: number | null;
  players: number;
}

export interface ServerMetrics {
  uptime_secs: number;
  cpu_percent: number;
  memory_mb: number;
  memory_limit_mb: number;
  disk_mb: number;
  tps?: number | null;
  mspt?: number | null;
  online_players: string[];
  player_count: number;
  max_players: number;
  crash_restarts: number;
  history: PerformanceSample[];
}

export interface ServerRuntimeStatus {
  server_id: string;
  running: boolean;
  pid?: number | null;
  invite_code?: string | null;
  invite_expires_at?: string | null;
  coord_error?: string | null;
  connectivity?: ConnectivityReport | null;
  tunneler?: TunnelerInfo | null;
  pending_requests: PendingJoinRequest[];
  metrics?: ServerMetrics | null;
}

export interface PlayerRecord {
  name: string;
  uuid: string;
  last_seen?: string | null;
  joins: number;
  level?: number | null;
  reason?: string | null;
}

export interface PlayerSnapshot {
  online: string[];
  whitelist: PlayerRecord[];
  ops: PlayerRecord[];
  banned: PlayerRecord[];
  history: PlayerRecord[];
}

export interface ServerWorldInfo {
  name: string;
  folder: string;
  is_active: boolean;
  size_mb: number;
  seed?: string | null;
  dimensions: string[];
}

export interface ServerAddon {
  filename: string;
  name: string;
  enabled: boolean;
  size_bytes: number;
  project_id?: string | null;
  version_id?: string | null;
  version_number?: string | null;
  icon_url?: string | null;
}

export interface AddonSearchHit {
  project_id: string;
  title: string;
  description: string;
  downloads: number;
  icon_url?: string | null;
  author: string;
  slug: string;
}

export interface ServerBackup {
  id: string;
  filename: string;
  created_at: string;
  reason: string;
  scope: string;
  size_bytes: number;
  sha256: string;
}

export interface UpdateRecord {
  timestamp: string;
  from: string;
  to: string;
}

export interface ServerLogEvent {
  server_id: string;
  text: string;
  level: string;
  timestamp: string;
}

export interface ServerInstallStepEvent {
  server_id: string;
  step_index: number;
  total_steps: number;
  title: string;
  status: "running" | "done" | "failed" | string;
  detail: string;
}

export interface JoinSessionResult {
  server_name: string;
  backend: string;
  engine: string;
  game_version: string;
  online_mode: boolFallback;
  connect_address: string;
  method_used: string;
  local_tunnel_active: boolean;
  detail: string;
}

export interface SharedServerIp {
  id: string;
  server_name: string;
  engine: string;
  game_version: string;
  online_mode: boolean;
  player_count: number;
  max_players: number;
  is_public: boolean;
  public_ip?: string | null;
  lan_ip?: string | null;
  method: string;
  status_text: string;
  source: string;
}

type boolFallback = boolean;

export interface ServerNetworkSettings {
  coordination_url: string;
  stun_servers: string[];
  preferred_tunneler: string;
  custom_tunneler_cmd?: string | null;
  custom_pumpkin_path?: string | null;
}
