import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import {
  Archive,
  Ban,
  Check,
  ChevronDown,
  ChevronRight,
  Cpu,
  Download,
  FileCode2,
  FolderOpen,
  Globe,
  Pencil,
  Plus,
  Power,
  Puzzle,
  RefreshCw,
  RotateCcw,
  Save,
  Shield,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Trash2,
  Upload,
  UserCheck,
  UserMinus,
  UserPlus,
  Users,
} from "lucide-react";
import Dropdown from "./Dropdown";
import ToggleSwitch from "./ToggleSwitch";
import type {
  AddonSearchHit,
  AutomationConfig,
  BackendCapabilities,
  ManagedServer,
  PlayerSnapshot,
  ResourceMode,
  ServerAddon,
  ServerBackup,
  ServerEngine,
  ServerWorldInfo,
  UpdateRecord,
} from "../model";

const DEFAULT_AUTOMATION: AutomationConfig = {
  auto_start: false,
  auto_stop_idle_minutes: 0,
  restart_on_crash: true,
  scheduled_backup_minutes: 0,
  scheduled_restart_minutes: 0,
  backup_retention_count: 5,
  backup_before_update: true,
  storage_limit_mb: 0,
  startup_commands: [],
  shutdown_commands: [],
};

/* ============================================================================
   PLAYERS PANEL
   ============================================================================ */

export function PlayersPanel({
  server,
  isRunning,
  onNotify,
  onError,
}: {
  server: ManagedServer;
  isRunning: boolean;
  onNotify: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const [snap, setSnap] = useState<PlayerSnapshot>({
    online: [],
    whitelist: [],
    ops: [],
    banned: [],
    history: [],
  });
  const [playerInput, setPlayerInput] = useState("");
  const [confirmAction, setConfirmAction] = useState<{ name: string; action: "kick" | "ban" } | null>(null);

  const refresh = () => {
    if (!isTauri()) return;
    invoke<PlayerSnapshot>("get_server_players", { serverId: server.id })
      .then(setSnap)
      .catch(() => {});
  };

  useEffect(() => {
    refresh();
  }, [server.id, isRunning]);

  const act = async (username: string, action: string) => {
    if (!isTauri()) return;
    try {
      await invoke("perform_player_action", {
        serverId: server.id,
        username,
        action,
        reason: null,
      });
      setConfirmAction(null);
      setPlayerInput("");
      refresh();
      onNotify(`${action.replace("_", " ")} applied to ${username}`);
    } catch (e: any) {
      onError(String(e));
    }
  };

  return (
    <div className="space-y-4">
      {/* Quick Player Action Bar */}
      <div className="fugo-panel p-4 flex flex-wrap items-center gap-2">
        <input
          type="text"
          value={playerInput}
          onChange={(e) => setPlayerInput(e.target.value)}
          placeholder="Player username..."
          maxLength={16}
          className="fugo-input flex-1 min-w-[160px] h-9 px-3 text-xs select-text"
        />
        <button
          type="button"
          disabled={!playerInput.trim()}
          onClick={() => act(playerInput, "whitelist_add")}
          className="fugo-secondary-btn cursor-pointer"
          title="Add to Whitelist"
        >
          <UserPlus className="w-3.5 h-3.5 text-emerald-400" />
          <span>Whitelist</span>
        </button>
        <button
          type="button"
          disabled={!playerInput.trim()}
          onClick={() => act(playerInput, "op")}
          className="fugo-secondary-btn cursor-pointer"
          title="Make Operator"
        >
          <Shield className="w-3.5 h-3.5 text-[#FFA048]" />
          <span>Op</span>
        </button>
        <button
          type="button"
          disabled={!playerInput.trim()}
          onClick={() => setConfirmAction({ name: playerInput.trim(), action: "ban" })}
          className="fugo-secondary-btn cursor-pointer"
          title="Ban Player"
        >
          <Ban className="w-3.5 h-3.5 text-rose-400" />
          <span>Ban</span>
        </button>
        <button type="button" onClick={refresh} className="fugo-secondary-btn cursor-pointer" title="Refresh">
          <RefreshCw className="w-3.5 h-3.5" />
        </button>
      </div>

      {confirmAction && (
        <div className="fugo-panel p-3.5 border-rose-400/40 bg-rose-500/12 flex items-center justify-between gap-3">
          <span className="text-xs font-semibold text-rose-100">
            {confirmAction.action === "ban" ? "Ban" : "Kick"} <strong>{confirmAction.name}</strong>?
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => setConfirmAction(null)}
              className="fugo-secondary-btn !h-7 !px-3 text-[11px] cursor-pointer"
            >
              Cancel
            </button>
            <button
              type="button"
              onClick={() => act(confirmAction.name, confirmAction.action)}
              className="h-7 px-3 rounded-[10px] bg-rose-600 hover:bg-rose-500 text-white text-[11px] font-bold cursor-pointer"
            >
              Confirm
            </button>
          </div>
        </div>
      )}

      {/* Online Players */}
      <div className="fugo-panel p-4 space-y-2.5">
        <div className="flex items-center justify-between text-xs font-bold text-white">
          <span className="flex items-center gap-2">
            <Users className="w-4 h-4 text-emerald-400" />
            Online
          </span>
          <span className="text-white/70 font-mono">{snap.online.length}</span>
        </div>
        {snap.online.length === 0 ? (
          <div className="text-xs text-white/55">None</div>
        ) : (
          <div className="space-y-1.5">
            {snap.online.map((name) => (
              <div
                key={name}
                className="flex items-center justify-between p-2.5 rounded-[12px] bg-white/[0.05] border border-white/10"
              >
                <span className="text-xs font-bold text-white">{name}</span>
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => act(name, "op")}
                    className="fugo-secondary-btn !h-7 !px-2 text-[11px] cursor-pointer"
                    title="Op"
                  >
                    <Shield className="w-3 h-3 text-[#FFA048]" />
                  </button>
                  <button
                    type="button"
                    onClick={() => setConfirmAction({ name, action: "kick" })}
                    className="fugo-secondary-btn !h-7 !px-2 text-[11px] cursor-pointer"
                    title="Kick"
                  >
                    <UserMinus className="w-3 h-3 text-amber-300" />
                  </button>
                  <button
                    type="button"
                    onClick={() => setConfirmAction({ name, action: "ban" })}
                    className="fugo-secondary-btn !h-7 !px-2 text-[11px] cursor-pointer"
                    title="Ban"
                  >
                    <Ban className="w-3 h-3 text-rose-400" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Whitelist, Ops, Bans */}
      <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
        <div className="fugo-panel p-4 space-y-2">
          <div className="flex items-center justify-between text-xs font-bold text-white">
            <span className="flex items-center gap-1.5">
              <UserCheck className="w-3.5 h-3.5 text-emerald-400" /> Whitelist
            </span>
            <span className="font-mono text-white/60">{snap.whitelist.length}</span>
          </div>
          {snap.whitelist.map((p) => (
            <div key={p.name} className="flex items-center justify-between text-xs py-1 border-t border-white/10">
              <span className="text-white truncate">{p.name}</span>
              <button
                type="button"
                onClick={() => act(p.name, "whitelist_remove")}
                className="text-white/50 hover:text-rose-300 cursor-pointer"
                title="Remove"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
          ))}
        </div>

        <div className="fugo-panel p-4 space-y-2">
          <div className="flex items-center justify-between text-xs font-bold text-white">
            <span className="flex items-center gap-1.5">
              <Shield className="w-3.5 h-3.5 text-[#FFA048]" /> Operators
            </span>
            <span className="font-mono text-white/60">{snap.ops.length}</span>
          </div>
          {snap.ops.map((p) => (
            <div key={p.name} className="flex items-center justify-between text-xs py-1 border-t border-white/10">
              <span className="text-white truncate">{p.name}</span>
              <button
                type="button"
                onClick={() => act(p.name, "deop")}
                className="text-white/50 hover:text-rose-300 cursor-pointer"
                title="Deop"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
          ))}
        </div>

        <div className="fugo-panel p-4 space-y-2">
          <div className="flex items-center justify-between text-xs font-bold text-white">
            <span className="flex items-center gap-1.5">
              <Ban className="w-3.5 h-3.5 text-rose-400" /> Banned
            </span>
            <span className="font-mono text-white/60">{snap.banned.length}</span>
          </div>
          {snap.banned.map((p) => (
            <div key={p.name} className="flex items-center justify-between text-xs py-1 border-t border-white/10">
              <span className="text-white truncate">{p.name}</span>
              <button
                type="button"
                onClick={() => act(p.name, "unban")}
                className="text-emerald-300 hover:text-emerald-200 text-[11px] font-semibold cursor-pointer"
              >
                Unban
              </button>
            </div>
          ))}
        </div>
      </div>

      {/* Player History */}
      {snap.history.length > 0 && (
        <div className="fugo-panel p-4 space-y-2">
          <div className="text-xs font-bold text-white">History</div>
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
            {snap.history.map((h) => (
              <div
                key={h.name}
                className="p-2.5 rounded-[12px] bg-white/[0.04] border border-white/10 flex items-center justify-between gap-2 text-xs"
              >
                <div className="min-w-0">
                  <div className="font-bold text-white truncate">{h.name}</div>
                  <div className="text-[10px] text-white/55 font-mono truncate">{h.uuid}</div>
                </div>
                <div className="text-right shrink-0 text-[10px] text-white/70">
                  {h.last_seen ?? "Cached"}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

/* ============================================================================
   WORLDS PANEL
   ============================================================================ */

export function WorldsPanel({
  server,
  isRunning,
  onStopServer,
  onNotify,
  onError,
}: {
  server: ManagedServer;
  isRunning: boolean;
  onStopServer: () => Promise<void>;
  onNotify: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const [worlds, setWorlds] = useState<ServerWorldInfo[]>([]);
  const [renaming, setRenaming] = useState<{ folder: string; next: string } | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [stopPrompt, setStopPrompt] = useState<{ label: string; run: () => Promise<void> } | null>(null);

  const refresh = () => {
    if (!isTauri()) return;
    invoke<ServerWorldInfo[]>("list_server_worlds", { serverId: server.id })
      .then(setWorlds)
      .catch(() => {});
  };

  useEffect(() => {
    refresh();
  }, [server.id, isRunning]);

  const guardRunning = (label: string, fn: () => Promise<void>) => {
    if (isRunning) {
      setStopPrompt({ label, run: fn });
    } else {
      fn();
    }
  };

  const handleImportWorld = async (fromZip: boolean) => {
    if (!isTauri()) return;
    const picked = await invoke<string | null>(fromZip ? "pick_zip_file" : "pick_directory");
    if (!picked) return;
    guardRunning("Import world", async () => {
      try {
        await invoke("import_server_world", { serverId: server.id, sourcePath: picked, worldName: null });
        refresh();
        onNotify("World imported");
      } catch (e: any) {
        onError(String(e));
      }
    });
  };

  const handleBackupWorld = async (folder: string) => {
    if (!isTauri()) return;
    try {
      await invoke("create_server_backup", { serverId: server.id, reason: "manual", worldOnly: folder });
      onNotify(`Backed up ${folder}`);
    } catch (e: any) {
      onError(String(e));
    }
  };

  const handleExportWorld = async (folder: string) => {
    if (!isTauri()) return;
    const dir = await invoke<string | null>("pick_directory");
    if (!dir) return;
    try {
      const destZip = `${dir}/${folder}-${server.name.replace(/\s+/g, "-")}.zip`;
      await invoke("export_server_world", { serverId: server.id, folder, destZip });
      onNotify(`Exported to ${destZip}`);
    } catch (e: any) {
      onError(String(e));
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-xs font-bold text-white flex items-center gap-2">
          <Globe className="w-4 h-4 text-emerald-400" />
          <span>Worlds ({worlds.length})</span>
        </div>
        <div className="flex items-center gap-2">
          <button type="button" onClick={() => handleImportWorld(false)} className="fugo-secondary-btn cursor-pointer">
            <FolderOpen className="w-3.5 h-3.5 text-[#FFA048]" />
            <span>Import Folder</span>
          </button>
          <button type="button" onClick={() => handleImportWorld(true)} className="fugo-secondary-btn cursor-pointer">
            <Upload className="w-3.5 h-3.5 text-[#FFA048]" />
            <span>Import Zip</span>
          </button>
        </div>
      </div>

      {stopPrompt && (
        <div className="fugo-panel p-3.5 border-amber-400/40 bg-amber-500/12 flex items-center justify-between gap-3">
          <span className="text-xs text-amber-100">
            Stop <strong>{server.name}</strong> to {stopPrompt.label.toLowerCase()}?
          </span>
          <div className="flex items-center gap-2">
            <button type="button" onClick={() => setStopPrompt(null)} className="fugo-secondary-btn !h-7 !px-3 text-[11px] cursor-pointer">
              Cancel
            </button>
            <button
              type="button"
              onClick={async () => {
                const action = stopPrompt.run;
                setStopPrompt(null);
                await onStopServer();
                setTimeout(action, 1500);
              }}
              className="fugo-btn-primary h-7 px-3 text-[11px] font-bold cursor-pointer"
            >
              Stop &amp; Continue
            </button>
          </div>
        </div>
      )}

      {worlds.length === 0 ? (
        <div className="fugo-panel p-8 text-center text-xs text-white/60">
          Start the server once to generate a world, or import an existing one.
        </div>
      ) : (
        <div className="space-y-2.5">
          {worlds.map((w) => (
            <div key={w.folder} className="fugo-panel p-4 flex flex-wrap items-center justify-between gap-3">
              <div className="space-y-1 min-w-0">
                <div className="flex items-center gap-2">
                  <span className="text-sm font-bold text-white">{w.name}</span>
                  {w.is_active && (
                    <span className="text-[10px] font-bold uppercase px-2 py-0.5 rounded-full bg-emerald-500/20 text-emerald-200 border border-emerald-400/35">
                      Active
                    </span>
                  )}
                </div>
                <div className="flex flex-wrap items-center gap-3 text-[11px] text-white/65 font-mono">
                  <span>{w.size_mb} MB</span>
                  {w.seed && <span>Seed: {w.seed}</span>}
                  <span>{w.dimensions.join(" · ")}</span>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-1.5">
                {!w.is_active && (
                  <button
                    type="button"
                    onClick={() =>
                      guardRunning("Switch active world", async () => {
                        await invoke("set_active_server_world", { serverId: server.id, folder: w.folder });
                        refresh();
                        onNotify(`Active world: ${w.folder}`);
                      })
                    }
                    className="fugo-secondary-btn !h-8 !px-3 text-[11px] cursor-pointer"
                  >
                    Set Active
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => handleBackupWorld(w.folder)}
                  className="fugo-secondary-btn !h-8 !px-2.5 text-[11px] cursor-pointer"
                  title="Backup World"
                >
                  <Archive className="w-3.5 h-3.5 text-emerald-400" />
                </button>
                <button
                  type="button"
                  onClick={() => handleExportWorld(w.folder)}
                  className="fugo-secondary-btn !h-8 !px-2.5 text-[11px] cursor-pointer"
                  title="Export World"
                >
                  <Download className="w-3.5 h-3.5 text-blue-300" />
                </button>
                <button
                  type="button"
                  onClick={() => setRenaming({ folder: w.folder, next: w.folder })}
                  className="fugo-secondary-btn !h-8 !px-2.5 text-[11px] cursor-pointer"
                  title="Rename"
                >
                  <Pencil className="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  onClick={() => setConfirmDelete(w.folder)}
                  className="fugo-secondary-btn !h-8 !px-2.5 text-[11px] cursor-pointer"
                  title="Delete"
                >
                  <Trash2 className="w-3.5 h-3.5 text-rose-400" />
                </button>
              </div>

              {renaming?.folder === w.folder && (
                <div className="w-full pt-2 border-t border-white/10 flex items-center gap-2">
                  <input
                    type="text"
                    value={renaming.next}
                    onChange={(e) => setRenaming({ folder: w.folder, next: e.target.value })}
                    className="fugo-input flex-1 h-8 px-3 text-xs select-text"
                  />
                  <button
                    type="button"
                    onClick={() =>
                      guardRunning("Rename world", async () => {
                        try {
                          await invoke("rename_server_world", {
                            serverId: server.id,
                            oldFolder: w.folder,
                            newFolder: renaming.next,
                          });
                          setRenaming(null);
                          refresh();
                          onNotify("World renamed");
                        } catch (e: any) {
                          onError(String(e));
                        }
                      })
                    }
                    className="fugo-btn-primary h-8 px-3 text-xs font-bold cursor-pointer"
                  >
                    Save
                  </button>
                  <button type="button" onClick={() => setRenaming(null)} className="fugo-secondary-btn !h-8 !px-3 text-xs cursor-pointer">
                    Cancel
                  </button>
                </div>
              )}

              {confirmDelete === w.folder && (
                <div className="w-full pt-2 border-t border-rose-400/30 flex items-center justify-between gap-2">
                  <span className="text-xs text-rose-200">Delete world <strong>{w.folder}</strong> permanently?</span>
                  <div className="flex items-center gap-2">
                    <button type="button" onClick={() => setConfirmDelete(null)} className="fugo-secondary-btn !h-7 !px-3 text-[11px] cursor-pointer">
                      Cancel
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        guardRunning("Delete world", async () => {
                          try {
                            await invoke("delete_server_world", { serverId: server.id, folder: w.folder });
                            setConfirmDelete(null);
                            refresh();
                            onNotify("World deleted");
                          } catch (e: any) {
                            onError(String(e));
                          }
                        })
                      }
                      className="h-7 px-3 rounded-[10px] bg-rose-600 hover:bg-rose-500 text-white text-[11px] font-bold cursor-pointer"
                    >
                      Delete
                    </button>
                  </div>
                </div>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/* ============================================================================
   ADDONS PANEL (PLUGINS OR MODS + CONFIG ACCESS)
   ============================================================================ */

export function AddonsPanel({
  server,
  caps,
  onNotify,
  onError,
}: {
  server: ManagedServer;
  caps: BackendCapabilities;
  onNotify: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const [installed, setInstalled] = useState<ServerAddon[]>([]);
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<AddonSearchHit[]>([]);
  const [searching, setSearching] = useState(false);
  const [installingId, setInstallingId] = useState<string | null>(null);
  const [updatingAll, setUpdatingAll] = useState(false);
  const [configs, setConfigs] = useState<string[]>([]);
  const [activeConfig, setActiveConfig] = useState<string | null>(null);
  const [configText, setConfigText] = useState("");
  const [showConfigs, setShowConfigs] = useState(false);

  const label = caps.supports_plugins ? "Plugins" : "Mods";

  const refresh = () => {
    if (!isTauri()) return;
    invoke<ServerAddon[]>("list_server_addons", { serverId: server.id })
      .then(setInstalled)
      .catch(() => setInstalled([]));
    invoke<string[]>("list_server_config_files", { serverId: server.id })
      .then(setConfigs)
      .catch(() => setConfigs([]));
  };

  useEffect(() => {
    if (caps.supports_plugins || caps.supports_mods) {
      refresh();
    }
  }, [server.id, server.engine]);

  if (!caps.supports_plugins && !caps.supports_mods) {
    return (
      <div className="fugo-panel p-8 text-center space-y-2">
        <Puzzle className="w-7 h-7 mx-auto text-white/45" />
        <div className="text-sm font-bold text-white">Not Available on {caps.label}</div>
        <p className="text-xs text-white/60 max-w-md mx-auto">{caps.compatibility_note}</p>
      </div>
    );
  }

  const handleSearch = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!isTauri()) return;
    setSearching(true);
    try {
      const hits = await invoke<AddonSearchHit[]>("search_server_addons", {
        serverId: server.id,
        query,
      });
      setResults(hits);
    } catch (e: any) {
      onError(String(e));
    } finally {
      setSearching(false);
    }
  };

  const handleInstall = async (hit: AddonSearchHit) => {
    if (!isTauri()) return;
    setInstallingId(hit.project_id);
    try {
      await invoke("install_server_addon", { serverId: server.id, projectId: hit.project_id });
      refresh();
      onNotify(`Installed ${hit.title}`);
    } catch (e: any) {
      onError(String(e));
    } finally {
      setInstallingId(null);
    }
  };

  const handleUpdateAll = async () => {
    if (!isTauri()) return;
    setUpdatingAll(true);
    try {
      const count = await invoke<number>("update_server_addons", { serverId: server.id });
      refresh();
      onNotify(count > 0 ? `Updated ${count} ${label.toLowerCase()}` : `${label} up to date`);
    } catch (e: any) {
      onError(String(e));
    } finally {
      setUpdatingAll(false);
    }
  };

  const openConfig = async (relPath: string) => {
    if (!isTauri()) return;
    try {
      const content = await invoke<string>("read_server_config_file", {
        serverId: server.id,
        relPath,
      });
      setActiveConfig(relPath);
      setConfigText(content);
    } catch (e: any) {
      onError(String(e));
    }
  };

  const saveConfig = async () => {
    if (!activeConfig || !isTauri()) return;
    try {
      await invoke("save_server_config_file", {
        serverId: server.id,
        relPath: activeConfig,
        content: configText,
      });
      onNotify(`Saved ${activeConfig}`);
    } catch (e: any) {
      onError(String(e));
    }
  };

  return (
    <div className="space-y-4">
      {/* Installed Addons */}
      <div className="fugo-panel p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="text-xs font-bold text-white flex items-center gap-2">
            <Puzzle className="w-4 h-4 text-[#FFA048]" />
            <span>Installed {label} ({installed.length})</span>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={updatingAll || installed.length === 0}
              onClick={handleUpdateAll}
              className="fugo-secondary-btn !h-8 text-xs cursor-pointer"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${updatingAll ? "animate-spin" : ""}`} />
              <span>Update All</span>
            </button>
            <button
              type="button"
              onClick={() => setShowConfigs((v) => !v)}
              className="fugo-secondary-btn !h-8 text-xs cursor-pointer"
            >
              <FileCode2 className="w-3.5 h-3.5 text-blue-300" />
              <span>Configs ({configs.length})</span>
            </button>
          </div>
        </div>

        {installed.length === 0 ? (
          <div className="text-xs text-white/55">None installed</div>
        ) : (
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2 max-h-60 overflow-y-auto pr-1">
            {installed.map((item) => (
              <div
                key={item.filename}
                className={`p-2.5 rounded-[12px] border flex items-center justify-between gap-2 ${
                  item.enabled ? "bg-white/[0.05] border-white/12" : "bg-white/[0.02] border-white/5 opacity-55"
                }`}
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  {item.icon_url ? (
                    <img src={item.icon_url} alt="" className="w-7 h-7 rounded-lg object-cover shrink-0" />
                  ) : (
                    <div className="w-7 h-7 rounded-lg bg-white/10 flex items-center justify-center text-[11px] font-bold text-white shrink-0">
                      {item.name.charAt(0)}
                    </div>
                  )}
                  <div className="min-w-0">
                    <div className="text-xs font-bold text-white truncate">{item.name}</div>
                    <div className="text-[10px] text-white/55 font-mono truncate">
                      {item.version_number ?? item.filename}
                    </div>
                  </div>
                </div>
                <div className="flex items-center gap-2 shrink-0">
                  <ToggleSwitch
                    ariaLabel={`Toggle ${item.name}`}
                    checked={item.enabled}
                    onChange={async (en) => {
                      await invoke("toggle_server_addon", {
                        serverId: server.id,
                        filename: item.filename,
                        enabled: en,
                      });
                      refresh();
                    }}
                  />
                  <button
                    type="button"
                    onClick={async () => {
                      await invoke("delete_server_addon", {
                        serverId: server.id,
                        filename: item.filename,
                      });
                      refresh();
                    }}
                    className="text-white/50 hover:text-rose-300 cursor-pointer"
                    title="Remove"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Config Files Drawer */}
      {showConfigs && (
        <div className="fugo-panel p-4 space-y-3">
          <div className="text-xs font-bold text-white">Configuration Files</div>
          <div className="flex flex-wrap gap-1.5">
            {configs.map((c) => (
              <button
                key={c}
                type="button"
                onClick={() => openConfig(c)}
                className={`px-2.5 py-1 rounded-[10px] text-[11px] font-mono border cursor-pointer ${
                  activeConfig === c
                    ? "bg-[#E86A17]/25 border-[#E86A17]/60 text-white"
                    : "bg-white/[0.04] border-white/10 text-white/70 hover:text-white"
                }`}
              >
                {c}
              </button>
            ))}
          </div>
          {activeConfig && (
            <div className="space-y-2">
              <textarea
                value={configText}
                onChange={(e) => setConfigText(e.target.value)}
                rows={10}
                className="fugo-input w-full p-3 font-mono text-[11px] select-text"
              />
              <div className="flex justify-end">
                <button type="button" onClick={saveConfig} className="fugo-btn-primary h-8 px-4 text-xs font-bold flex items-center gap-1.5 cursor-pointer">
                  <Save className="w-3.5 h-3.5" />
                  <span>Save</span>
                </button>
              </div>
            </div>
          )}
        </div>
      )}

      {/* Search Modrinth */}
      <div className="fugo-panel p-4 space-y-3">
        <form onSubmit={handleSearch} className="flex items-center gap-2">
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={`Search Modrinth ${label.toLowerCase()}...`}
            className="fugo-input flex-1 h-9 px-3 text-xs select-text"
          />
          <button type="submit" disabled={searching} className="fugo-btn-primary h-9 px-4 text-xs font-bold cursor-pointer">
            {searching ? "..." : "Search"}
          </button>
        </form>

        {results.length > 0 && (
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5 max-h-72 overflow-y-auto pr-1">
            {results.map((hit) => (
              <div key={hit.project_id} className="p-3 rounded-[12px] bg-white/[0.04] border border-white/10 flex items-center justify-between gap-3">
                <div className="flex items-center gap-2.5 min-w-0">
                  {hit.icon_url ? (
                    <img src={hit.icon_url} alt="" className="w-8 h-8 rounded-lg object-cover shrink-0" />
                  ) : (
                    <div className="w-8 h-8 rounded-lg bg-[#E86A17]/20 flex items-center justify-center text-xs font-bold text-[#FFA048] shrink-0">
                      {hit.title.charAt(0)}
                    </div>
                  )}
                  <div className="min-w-0">
                    <div className="text-xs font-bold text-white truncate">{hit.title}</div>
                    <div className="text-[10px] text-white/55 truncate">{hit.author} · {hit.downloads.toLocaleString()}</div>
                  </div>
                </div>
                <button
                  type="button"
                  disabled={installingId === hit.project_id}
                  onClick={() => handleInstall(hit)}
                  className="fugo-secondary-btn !h-7 !px-3 text-[11px] shrink-0 cursor-pointer"
                >
                  {installingId === hit.project_id ? "..." : "Install"}
                </button>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

/* ============================================================================
   BACKUPS PANEL
   ============================================================================ */

export function BackupsPanel({
  server,
  isRunning,
  onNotify,
  onError,
}: {
  server: ManagedServer;
  isRunning: boolean;
  onNotify: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const [backups, setBackups] = useState<ServerBackup[]>([]);
  const [busy, setBusy] = useState(false);
  const [confirmRestore, setConfirmRestore] = useState<string | null>(null);

  const refresh = () => {
    if (!isTauri()) return;
    invoke<ServerBackup[]>("list_server_backups", { serverId: server.id })
      .then(setBackups)
      .catch(() => {});
  };

  useEffect(() => {
    refresh();
  }, [server.id]);

  const createBackup = async () => {
    if (!isTauri()) return;
    setBusy(true);
    try {
      await invoke("create_server_backup", { serverId: server.id, reason: "manual", worldOnly: null });
      refresh();
      onNotify("Backup created");
    } catch (e: any) {
      onError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex items-center justify-between">
        <div className="text-xs font-bold text-white flex items-center gap-2">
          <Archive className="w-4 h-4 text-[#FFA048]" />
          <span>Backups ({backups.length})</span>
        </div>
        <button
          type="button"
          disabled={busy}
          onClick={createBackup}
          className="fugo-btn-primary h-9 px-4 text-xs font-bold flex items-center gap-1.5 cursor-pointer"
        >
          <Plus className="w-3.5 h-3.5" />
          <span>{busy ? "Backing up..." : "Create Backup"}</span>
        </button>
      </div>

      {backups.length === 0 ? (
        <div className="fugo-panel p-8 text-center text-xs text-white/60">No backups yet.</div>
      ) : (
        <div className="space-y-2">
          {backups.map((b) => (
            <div key={b.id} className="fugo-panel p-4 flex flex-wrap items-center justify-between gap-3">
              <div className="space-y-0.5 min-w-0">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-bold text-white">{b.created_at}</span>
                  <span className="text-[10px] font-bold uppercase px-2 py-0.5 rounded-full bg-white/10 text-white/80">
                    {b.reason}
                  </span>
                  <span className="text-[10px] font-mono text-white/60">{b.scope}</span>
                </div>
                <div className="text-[11px] font-mono text-white/55">
                  {(b.size_bytes / (1024 * 1024)).toFixed(1)} MB · {b.sha256.slice(0, 10)}
                </div>
              </div>

              <div className="flex items-center gap-1.5">
                <button
                  type="button"
                  onClick={async () => {
                    try {
                      await invoke("verify_server_backup", { serverId: server.id, backupId: b.id });
                      onNotify("Backup verified");
                    } catch (e: any) {
                      onError(String(e));
                    }
                  }}
                  className="fugo-secondary-btn !h-8 !px-2.5 text-[11px] cursor-pointer"
                  title="Verify integrity"
                >
                  <ShieldCheck className="w-3.5 h-3.5 text-emerald-400" />
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    const dir = await invoke<string | null>("pick_directory");
                    if (!dir) return;
                    try {
                      await invoke("export_server_backup", {
                        serverId: server.id,
                        backupId: b.id,
                        destPath: `${dir}/${b.filename}`,
                      });
                      onNotify("Backup exported");
                    } catch (e: any) {
                      onError(String(e));
                    }
                  }}
                  className="fugo-secondary-btn !h-8 !px-2.5 text-[11px] cursor-pointer"
                  title="Export"
                >
                  <Download className="w-3.5 h-3.5 text-blue-300" />
                </button>
                <button
                  type="button"
                  disabled={isRunning}
                  onClick={() => setConfirmRestore(b.id)}
                  className="fugo-secondary-btn !h-8 !px-3 text-[11px] cursor-pointer"
                >
                  <RotateCcw className="w-3.5 h-3.5 text-[#FFA048]" />
                  <span>Restore</span>
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    await invoke("delete_server_backup", { serverId: server.id, backupId: b.id });
                    refresh();
                  }}
                  className="fugo-secondary-btn !h-8 !px-2.5 text-[11px] cursor-pointer"
                  title="Delete"
                >
                  <Trash2 className="w-3.5 h-3.5 text-rose-400" />
                </button>
              </div>

              {confirmRestore === b.id && (
                <div className="w-full pt-2 border-t border-white/10 flex items-center justify-between gap-2">
                  <span className="text-xs text-amber-200">
                    Restore this backup? Fugo saves a safety snapshot first.
                  </span>
                  <div className="flex items-center gap-2">
                    <button type="button" onClick={() => setConfirmRestore(null)} className="fugo-secondary-btn !h-7 !px-3 text-[11px] cursor-pointer">
                      Cancel
                    </button>
                    <button
                      type="button"
                      onClick={async () => {
                        try {
                          await invoke("restore_server_backup", { serverId: server.id, backupId: b.id });
                          setConfirmRestore(null);
                          refresh();
                          onNotify("Backup restored");
                        } catch (e: any) {
                          onError(String(e));
                        }
                      }}
                      className="fugo-btn-primary h-7 px-3 text-[11px] font-bold cursor-pointer"
                    >
                      Restore
                    </button>
                  </div>
                </div>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/* ============================================================================
   SERVER SETTINGS, RESOURCE PRIORITY, AUTOMATION & UPDATES PANEL
   ============================================================================ */

export function ServerSettingsPanel({
  draft,
  caps,
  isRunning,
  onChange,
  onSave,
  onDelete,
  onUpdatedServer,
  onNotify,
  onError,
}: {
  draft: ManagedServer;
  caps: BackendCapabilities;
  isRunning: boolean;
  onChange: (next: ManagedServer) => void;
  onSave: () => void;
  onDelete: () => void;
  onUpdatedServer: (srv: ManagedServer) => void;
  onNotify: (msg: string) => void;
  onError: (msg: string) => void;
}) {
  const [showAutomation, setShowAutomation] = useState(false);
  const [showUpdates, setShowUpdates] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [targetEngine, setTargetEngine] = useState<ServerEngine>(draft.engine);
  const [targetVersion, setTargetVersion] = useState(draft.game_version);
  const [versions, setVersions] = useState<string[]>([draft.game_version]);
  const [history, setHistory] = useState<UpdateRecord[]>([]);
  const [updating, setUpdating] = useState(false);

  const auto = draft.automation ?? DEFAULT_AUTOMATION;
  const setAuto = (patch: Partial<AutomationConfig>) =>
    onChange({ ...draft, automation: { ...auto, ...patch } });

  useEffect(() => {
    setTargetEngine(draft.engine);
    setTargetVersion(draft.game_version);
    if (isTauri()) {
      invoke<UpdateRecord[]>("get_update_history", { serverId: draft.id })
        .then(setHistory)
        .catch(() => {});
    }
  }, [draft.id]);

  useEffect(() => {
    if (!showUpdates || !isTauri()) return;
    invoke<string[]>("list_server_versions", { engine: targetEngine })
      .then((list) => {
        if (list.length > 0) {
          setVersions(list);
          if (!list.includes(targetVersion)) setTargetVersion(list[0]);
        }
      })
      .catch(() => {});
  }, [showUpdates, targetEngine]);

  const handleApplyUpdate = async () => {
    if (!isTauri()) return;
    setUpdating(true);
    try {
      const updated = await invoke<ManagedServer>("update_server_software", {
        serverId: draft.id,
        targetEngine,
        targetVersion,
      });
      onUpdatedServer(updated);
      onNotify(`Updated to ${targetEngine} ${targetVersion}`);
    } catch (e: any) {
      onError(String(e));
    } finally {
      setUpdating(false);
    }
  };

  return (
    <div className="space-y-4">
      {/* General Settings */}
      <div className="fugo-panel p-5 space-y-4">
        <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
          <div>
            <label className="text-xs font-semibold text-white/75">Name</label>
            <input
              type="text"
              value={draft.name}
              onChange={(e) => onChange({ ...draft, name: e.target.value })}
              className="fugo-input w-full h-9 px-3 text-sm mt-1 select-text"
            />
          </div>
          <div>
            <label className="text-xs font-semibold text-white/75">Port</label>
            <input
              type="number"
              min={1024}
              max={65535}
              value={draft.port}
              onChange={(e) => onChange({ ...draft, port: Number(e.target.value) })}
              className="fugo-input w-full h-9 px-3 text-sm mt-1 font-mono select-text"
            />
          </div>
          <div>
            <label className="text-xs font-semibold text-white/75">MOTD</label>
            <input
              type="text"
              value={draft.motd}
              onChange={(e) => onChange({ ...draft, motd: e.target.value })}
              className="fugo-input w-full h-9 px-3 text-sm mt-1 select-text"
            />
          </div>
          <div>
            <label className="text-xs font-semibold text-white/75">Max Players</label>
            <input
              type="number"
              min={1}
              max={200}
              value={draft.max_players}
              onChange={(e) => onChange({ ...draft, max_players: Number(e.target.value) })}
              className="fugo-input w-full h-9 px-3 text-sm mt-1 select-text"
            />
          </div>
          <div>
            <label className="text-xs font-semibold text-white/75 block mb-1">Gamemode</label>
            <Dropdown
              ariaLabel="Gamemode"
              value={draft.gamemode}
              onChange={(v) => onChange({ ...draft, gamemode: v })}
              options={[
                { value: "survival", label: "Survival" },
                { value: "creative", label: "Creative" },
                { value: "adventure", label: "Adventure" },
                { value: "spectator", label: "Spectator" },
              ]}
            />
          </div>
          <div>
            <label className="text-xs font-semibold text-white/75 block mb-1">Difficulty</label>
            <Dropdown
              ariaLabel="Difficulty"
              value={draft.difficulty}
              onChange={(v) => onChange({ ...draft, difficulty: v })}
              options={[
                { value: "peaceful", label: "Peaceful" },
                { value: "easy", label: "Easy" },
                { value: "normal", label: "Normal" },
                { value: "hard", label: "Hard" },
              ]}
            />
          </div>
        </div>

        {caps.supports_jvm_heap && (
          <div>
            <div className="flex items-center justify-between text-xs">
              <span className="font-semibold text-white/75">Memory</span>
              <span className="text-[#FFA048] font-bold font-mono">{draft.memory_mb} MB</span>
            </div>
            <input
              type="range"
              min={512}
              max={16384}
              step={512}
              value={draft.memory_mb}
              onChange={(e) => onChange({ ...draft, memory_mb: Number(e.target.value) })}
              className="w-full mt-2 accent-[#E86A17] cursor-pointer"
            />
          </div>
        )}

        {/* Resource Priority Mode */}
        <div className="space-y-1.5 pt-2 border-t border-white/10">
          <div className="text-xs font-semibold text-white/75 flex items-center gap-1.5">
            <Cpu className="w-3.5 h-3.5 text-[#FFA048]" />
            <span>Performance Mode</span>
          </div>
          <div className="grid grid-cols-3 gap-2">
            {(
              [
                { id: "client_priority", label: "Smooth Playing" },
                { id: "balanced", label: "Balanced" },
                { id: "server_priority", label: "Server Priority" },
              ] as { id: ResourceMode; label: string }[]
            ).map((m) => (
              <button
                key={m.id}
                type="button"
                onClick={() => onChange({ ...draft, resource_mode: m.id })}
                className={`py-2 px-3 rounded-[12px] text-xs font-bold border transition-all cursor-pointer ${
                  (draft.resource_mode ?? "client_priority") === m.id
                    ? "bg-[#E86A17]/20 text-[#FFA048] border-[#E86A17]/60"
                    : "bg-white/[0.04] text-white/70 border-white/12 hover:bg-white/[0.08]"
                }`}
              >
                {m.label}
              </button>
            ))}
          </div>
        </div>

        <div className="space-y-3 pt-2 border-t border-white/10">
          <div className="flex items-center justify-between">
            <span className="text-xs font-semibold text-white">Online Mode</span>
            <ToggleSwitch ariaLabel="Online Mode" checked={draft.online_mode} onChange={(v) => onChange({ ...draft, online_mode: v })} />
          </div>
          <div className="flex items-center justify-between">
            <span className="text-xs font-semibold text-white">Approve Invitees</span>
            <ToggleSwitch ariaLabel="Approve Invitees" checked={draft.requires_approval} onChange={(v) => onChange({ ...draft, requires_approval: v })} />
          </div>
          <div className="flex items-center justify-between">
            <span className="text-xs font-semibold text-white">Whitelist</span>
            <ToggleSwitch ariaLabel="Whitelist" checked={draft.white_list} onChange={(v) => onChange({ ...draft, white_list: v })} />
          </div>
        </div>
      </div>

      {/* Expandable Automation */}
      <div className="fugo-panel p-4 space-y-3">
        <button
          type="button"
          onClick={() => setShowAutomation((v) => !v)}
          className="w-full flex items-center justify-between text-xs font-bold text-white cursor-pointer"
        >
          <span className="flex items-center gap-2">
            <Power className="w-4 h-4 text-[#FFA048]" />
            Automation
          </span>
          {showAutomation ? <ChevronDown className="w-4 h-4" /> : <ChevronRight className="w-4 h-4" />}
        </button>

        {showAutomation && (
          <div className="space-y-3 pt-2 border-t border-white/10">
            <div className="flex items-center justify-between">
              <span className="text-xs text-white">Auto-start with Fugo</span>
              <ToggleSwitch ariaLabel="Auto start" checked={auto.auto_start} onChange={(v) => setAuto({ auto_start: v })} />
            </div>
            <div className="flex items-center justify-between">
              <span className="text-xs text-white">Restart after crash</span>
              <ToggleSwitch ariaLabel="Restart on crash" checked={auto.restart_on_crash} onChange={(v) => setAuto({ restart_on_crash: v })} />
            </div>
            <div className="flex items-center justify-between">
              <span className="text-xs text-white">Backup before updates</span>
              <ToggleSwitch ariaLabel="Backup before update" checked={auto.backup_before_update} onChange={(v) => setAuto({ backup_before_update: v })} />
            </div>

            <div className="grid grid-cols-2 sm:grid-cols-4 gap-3 pt-1">
              <div>
                <label className="text-[11px] text-white/65">Idle Stop (min)</label>
                <input
                  type="number"
                  min={0}
                  value={auto.auto_stop_idle_minutes}
                  onChange={(e) => setAuto({ auto_stop_idle_minutes: Number(e.target.value) })}
                  className="fugo-input w-full h-8 px-2.5 text-xs font-mono mt-1 select-text"
                />
              </div>
              <div>
                <label className="text-[11px] text-white/65">Auto Backup (min)</label>
                <input
                  type="number"
                  min={0}
                  value={auto.scheduled_backup_minutes}
                  onChange={(e) => setAuto({ scheduled_backup_minutes: Number(e.target.value) })}
                  className="fugo-input w-full h-8 px-2.5 text-xs font-mono mt-1 select-text"
                />
              </div>
              <div>
                <label className="text-[11px] text-white/65">Auto Restart (min)</label>
                <input
                  type="number"
                  min={0}
                  value={auto.scheduled_restart_minutes}
                  onChange={(e) => setAuto({ scheduled_restart_minutes: Number(e.target.value) })}
                  className="fugo-input w-full h-8 px-2.5 text-xs font-mono mt-1 select-text"
                />
              </div>
              <div>
                <label className="text-[11px] text-white/65">Keep Backups</label>
                <input
                  type="number"
                  min={1}
                  max={50}
                  value={auto.backup_retention_count}
                  onChange={(e) => setAuto({ backup_retention_count: Number(e.target.value) })}
                  className="fugo-input w-full h-8 px-2.5 text-xs font-mono mt-1 select-text"
                />
              </div>
            </div>

            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <div>
                <label className="text-[11px] text-white/65">Startup Commands</label>
                <input
                  type="text"
                  value={auto.startup_commands.join("; ")}
                  onChange={(e) =>
                    setAuto({
                      startup_commands: e.target.value.split(";").map((s) => s.trim()).filter(Boolean),
                    })
                  }
                  placeholder="say Server ready"
                  className="fugo-input w-full h-8 px-2.5 text-xs font-mono mt-1 select-text"
                />
              </div>
              <div>
                <label className="text-[11px] text-white/65">Shutdown Commands</label>
                <input
                  type="text"
                  value={auto.shutdown_commands.join("; ")}
                  onChange={(e) =>
                    setAuto({
                      shutdown_commands: e.target.value.split(";").map((s) => s.trim()).filter(Boolean),
                    })
                  }
                  placeholder="say Closing in 5s"
                  className="fugo-input w-full h-8 px-2.5 text-xs font-mono mt-1 select-text"
                />
              </div>
            </div>
          </div>
        )}
      </div>

      {/* Expandable Updates & Backend Switch */}
      <div className="fugo-panel p-4 space-y-3">
        <button
          type="button"
          onClick={() => setShowUpdates((v) => !v)}
          className="w-full flex items-center justify-between text-xs font-bold text-white cursor-pointer"
        >
          <span className="flex items-center gap-2">
            <Sparkles className="w-4 h-4 text-[#FFA048]" />
            Updates &amp; Version
          </span>
          {showUpdates ? <ChevronDown className="w-4 h-4" /> : <ChevronRight className="w-4 h-4" />}
        </button>

        {showUpdates && (
          <div className="space-y-3 pt-2 border-t border-white/10">
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div>
                <label className="text-[11px] text-white/65 block mb-1">Backend</label>
                <Dropdown
                  ariaLabel="Backend"
                  value={targetEngine}
                  onChange={(v) => setTargetEngine(v as ServerEngine)}
                  options={[draft.engine, ...caps.compatible_switch_targets].map((eng) => ({
                    value: eng,
                    label: eng.toUpperCase(),
                  }))}
                />
              </div>
              <div>
                <label className="text-[11px] text-white/65 block mb-1">Version</label>
                <Dropdown
                  ariaLabel="Version"
                  value={targetVersion}
                  onChange={setTargetVersion}
                  options={versions.map((v) => ({ value: v, label: v }))}
                />
              </div>
            </div>

            <div className="flex justify-end">
              <button
                type="button"
                disabled={isRunning || updating}
                onClick={handleApplyUpdate}
                className="fugo-btn-primary h-8 px-4 text-xs font-bold cursor-pointer"
              >
                {updating ? "Updating..." : isRunning ? "Stop server to update" : "Update"}
              </button>
            </div>

            {history.length > 0 && (
              <div className="space-y-1 pt-2 border-t border-white/10">
                {history.slice(0, 5).map((h, i) => (
                  <div key={i} className="text-[11px] font-mono text-white/65 flex justify-between">
                    <span>{h.from} → {h.to}</span>
                    <span>{h.timestamp}</span>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Save & Danger Zone */}
      <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
        {confirmDelete ? (
          <div className="flex items-center gap-2">
            <span className="text-xs text-rose-200 flex items-center gap-1">
              <ShieldAlert className="w-3.5 h-3.5 text-rose-400" />
              Delete server &amp; worlds?
            </span>
            <button type="button" onClick={() => setConfirmDelete(false)} className="fugo-secondary-btn !h-8 !px-3 text-xs cursor-pointer">
              Cancel
            </button>
            <button
              type="button"
              onClick={onDelete}
              className="h-8 px-3 rounded-[10px] bg-rose-600 hover:bg-rose-500 text-white text-xs font-bold cursor-pointer"
            >
              Delete
            </button>
          </div>
        ) : (
          <button
            type="button"
            disabled={isRunning}
            onClick={() => setConfirmDelete(true)}
            className="px-3.5 py-2 rounded-[12px] bg-rose-500/15 border border-rose-400/30 text-rose-200 text-xs font-semibold hover:bg-rose-500/25 disabled:opacity-40 flex items-center gap-1.5 cursor-pointer"
          >
            <Trash2 className="w-3.5 h-3.5" />
            <span>Delete</span>
          </button>
        )}

        <button type="button" onClick={onSave} className="fugo-btn-primary px-5 py-2 text-xs font-bold flex items-center gap-1.5 cursor-pointer">
          <Check className="w-3.5 h-3.5" />
          <span>Save</span>
        </button>
      </div>
    </div>
  );
}
