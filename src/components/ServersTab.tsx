import { useEffect, useMemo, useRef, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  AlertTriangle,
  Archive,
  ArrowLeft,
  ArrowRight,
  Check,
  CheckCircle2,
  Clock,
  Copy,
  CopyPlus,
  Cpu,
  FolderInput,
  FolderOpen,
  Globe,
  HardDrive,
  Loader2,
  MoreHorizontal,
  Network,
  OctagonX,
  Play,
  Plus,
  Puzzle,
  RefreshCw,
  RotateCw,
  Send,
  Server,
  Settings2,
  ShieldCheck,
  Square,
  Star,
  Terminal,
  UserCheck,
  Users,
  Wifi,
  Wrench,
  X,
  XCircle,
} from "lucide-react";
import Dropdown from "./Dropdown";
import ToggleSwitch from "./ToggleSwitch";
import {
  AddonsPanel,
  BackupsPanel,
  PlayersPanel,
  ServerSettingsPanel,
  WorldsPanel,
} from "./ServerPanels";
import type {
  Account,
  BackendCapabilities,
  Instance,
  JoinSessionResult,
  ManagedServer,
  ServerBackend,
  ServerEngine,
  ServerInstallStepEvent,
  ServerLogEvent,
  ServerNetworkSettings,
  ServerRuntimeStatus,
  SharedServerIp,
  TunnelerTool,
} from "../model";

interface ServersTabProps {
  activeAccount: Account;
  instances: Instance[];
  selectedInstanceId: string;
  onSelectInstance: (id: string) => void;
  onLaunchedInstance: (instanceId: string) => void;
}

type ViewMode = "main" | "install" | "network";
type InstallStep = 1 | 2 | 3 | 4;
type DetailTab = "overview" | "console" | "players" | "worlds" | "addons" | "backups" | "settings";

interface InstallProgressRow {
  title: string;
  status: "pending" | "running" | "done" | "failed";
  detail: string;
}

const DEFAULT_NET_SETTINGS: ServerNetworkSettings = {
  coordination_url: "http://127.0.0.1:8787",
  stun_servers: ["stun.cloudflare.com:3478", "stun.l.google.com:19302"],
  preferred_tunneler: "auto",
  custom_tunneler_cmd: null,
  custom_pumpkin_path: null,
};

const FALLBACK_CAPS: BackendCapabilities[] = [
  { backend: "java", engine: "vanilla", label: "Vanilla", supports_plugins: false, supports_mods: false, supports_tps_query: false, supports_eula: true, supports_jvm_heap: true, supports_worlds: true, config_file: "server.properties", addon_kind: null, compatible_switch_targets: ["paper", "pufferfish", "fabric"], compatibility_note: "Official Mojang server." },
  { backend: "java", engine: "paper", label: "Paper", supports_plugins: true, supports_mods: false, supports_tps_query: true, supports_eula: true, supports_jvm_heap: true, supports_worlds: true, config_file: "server.properties", addon_kind: "plugin", compatible_switch_targets: ["pufferfish", "vanilla"], compatibility_note: "Supports Paper plugins." },
  { backend: "java", engine: "pufferfish", label: "Pufferfish", supports_plugins: true, supports_mods: false, supports_tps_query: true, supports_eula: true, supports_jvm_heap: true, supports_worlds: true, config_file: "server.properties", addon_kind: "plugin", compatible_switch_targets: ["paper", "vanilla"], compatibility_note: "Optimized Paper fork." },
  { backend: "java", engine: "fabric", label: "Fabric", supports_plugins: false, supports_mods: true, supports_tps_query: false, supports_eula: true, supports_jvm_heap: true, supports_worlds: true, config_file: "server.properties", addon_kind: "mod", compatible_switch_targets: ["vanilla"], compatibility_note: "Supports Fabric mods." },
  { backend: "java", engine: "forge", label: "Forge", supports_plugins: false, supports_mods: true, supports_tps_query: true, supports_eula: true, supports_jvm_heap: true, supports_worlds: true, config_file: "server.properties", addon_kind: "mod", compatible_switch_targets: [], compatibility_note: "Supports Forge mods." },
  { backend: "java", engine: "neoforge", label: "NeoForge", supports_plugins: false, supports_mods: true, supports_tps_query: true, supports_eula: true, supports_jvm_heap: true, supports_worlds: true, config_file: "server.properties", addon_kind: "mod", compatible_switch_targets: [], compatibility_note: "Supports NeoForge mods." },
  { backend: "pumpkin", engine: "pumpkin", label: "Pumpkin", supports_plugins: false, supports_mods: false, supports_tps_query: false, supports_eula: false, supports_jvm_heap: false, supports_worlds: true, config_file: "pumpkin.toml", addon_kind: null, compatible_switch_targets: [], compatibility_note: "Pumpkin (Rust) uses pumpkin.toml and supports recent Java/Bedrock releases (e.g. Java 26.3 & Bedrock 1.26.63)." },
];

function pumpkinClientsLabel(tag: string): string {
  const m = /\+(\d+\.\d+(?:\.\d+)?)-(\d+\.\d+)/.exec(tag);
  if (m) return `Java ${m[1]} · Bedrock 1.${m[2]}`;
  return "Java 26.3 · Bedrock 1.26.63";
}

function formatUptime(secs: number): string {
  if (secs < 60) return `${secs}s`;
  const m = Math.floor(secs / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  return `${h}h ${m % 60}m`;
}

function initialStepsFor(backend: ServerBackend): InstallProgressRow[] {
  if (backend === "pumpkin") {
    return [
      { title: "Prepare folder", status: "pending", detail: "Waiting..." },
      { title: "Install Pumpkin", status: "pending", detail: "Waiting..." },
      { title: "Verify binary", status: "pending", detail: "Waiting..." },
    ];
  }
  return [
    { title: "Prepare folder", status: "pending", detail: "Waiting..." },
    { title: "Accept EULA", status: "pending", detail: "Waiting..." },
    { title: "Install software", status: "pending", detail: "Waiting..." },
    { title: "Verify runtime", status: "pending", detail: "Waiting..." },
  ];
}

export default function ServersTab({
  activeAccount,
  instances,
  selectedInstanceId,
  onSelectInstance,
  onLaunchedInstance,
}: ServersTabProps) {
  const [viewMode, setViewMode] = useState<ViewMode>("main");
  const [servers, setServers] = useState<ManagedServer[]>([]);
  const [serversLoaded, setServersLoaded] = useState(!isTauri());
  const [capabilities, setCapabilities] = useState<BackendCapabilities[]>(FALLBACK_CAPS);
  const [statuses, setStatuses] = useState<Record<string, ServerRuntimeStatus>>({});
  const [selectedServerId, setSelectedServerId] = useState<string | null>(null);
  const [detailTab, setDetailTab] = useState<DetailTab>("overview");
  const [logsByServer, setLogsByServer] = useState<Record<string, ServerLogEvent[]>>({});
  const [consoleInput, setConsoleInput] = useState("");
  const [cmdHistory, setCmdHistory] = useState<string[]>([]);
  const [cmdHistIdx, setCmdHistIdx] = useState(-1);
  const [showMoreMenu, setShowMoreMenu] = useState(false);
  const [showNetDetails, setShowNetDetails] = useState(false);
  const [showNatGuide, setShowNatGuide] = useState(false);
  const [recheckingNet, setRecheckingNet] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const logEndRef = useRef<HTMLDivElement>(null);

  // Network & coordination state
  const [netSettings, setNetSettings] = useState<ServerNetworkSettings>(DEFAULT_NET_SETTINGS);
  const [coordHealth, setCoordHealth] = useState<{ ok: boolean; detail: string }>({
    ok: false,
    detail: "Offline",
  });
  const [tunnelers, setTunnelers] = useState<TunnelerTool[]>([]);
  const [netSavedNotice, setNetSavedNotice] = useState(false);

  // Share IP & View Shared IPs state
  const [joinInput, setJoinInput] = useState("");
  const [joining, setJoining] = useState(false);
  const [joinError, setJoinError] = useState<string | null>(null);
  const [joinSession, setJoinSession] = useState<JoinSessionResult | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const [joinLaunchNote, setJoinLaunchNote] = useState<string | null>(null);
  const [showSharedIps, setShowSharedIps] = useState(false);
  const [sharedIps, setSharedIps] = useState<SharedServerIp[]>([]);
  const [loadingSharedIps, setLoadingSharedIps] = useState(false);
  const [sharePlayerInput, setSharePlayerInput] = useState("");

  // Step-by-step inline installer state (no overlay)
  const [installStep, setInstallStep] = useState<InstallStep>(1);
  const [newName, setNewName] = useState("");
  const [newBackend, setNewBackend] = useState<ServerBackend>("java");
  const [newEngine, setNewEngine] = useState<ServerEngine>("paper");
  const [newVersion, setNewVersion] = useState("1.21.4");
  const [availableVersions, setAvailableVersions] = useState<string[]>(["1.21.4", "1.21.1", "1.20.4"]);
  const [newPort, setNewPort] = useState(25565);
  const [newMemoryMb, setNewMemoryMb] = useState(2048);
  const [newOnlineMode, setNewOnlineMode] = useState(true);
  const [newRequiresApproval] = useState(false);
  const [newSharingMode, setNewSharingMode] = useState<"tunneler" | "router">("tunneler");
  const [newTunnelerTool, setNewTunnelerTool] = useState<string>("pinggy");
  const [newEulaAccepted, setNewEulaAccepted] = useState(false);
  const [newCustomBinary, setNewCustomBinary] = useState("");
  const [installingServerId, setInstallingServerId] = useState<string | null>(null);
  const [installRows, setInstallRows] = useState<InstallProgressRow[]>([]);
  const [installDone, setInstallDone] = useState(false);
  const [installError, setInstallError] = useState<string | null>(null);

  const [editDraft, setEditDraft] = useState<ManagedServer | null>(null);

  const selectedServer = useMemo(
    () => servers.find((s) => s.id === selectedServerId) ?? servers[0] ?? null,
    [servers, selectedServerId]
  );
  const activeStatus = selectedServer ? statuses[selectedServer.id] : undefined;
  const activeSharingMethod = useMemo(() => {
    if (!activeStatus?.running) return { label: "Offline", shareable: false };
    if (activeStatus.tunneler?.running && activeStatus.tunneler.public_addr) {
      return { label: activeStatus.tunneler.tool, shareable: true };
    }
    if (activeStatus.tunneler?.running) {
      return { label: `${activeStatus.tunneler.tool}...`, shareable: false };
    }
    switch (activeStatus.connectivity?.mode) {
      case "ipv6_direct":
        return { label: "IPv6", shareable: true };
      case "upnp_direct":
        return { label: "UPnP", shareable: true };
      case "natpmp_direct":
        return { label: "NAT-PMP", shareable: true };
      case "p2p_nat_traversal":
        return activeStatus.connectivity.reachable_externally
          ? { label: "P2P Code", shareable: true }
          : { label: "LAN Only", shareable: false };
      default:
        return { label: "LAN Only", shareable: false };
    }
  }, [activeStatus]);

  const currentServerIp = useMemo(() => {
    if (!selectedServer || !activeStatus?.running) return null;
    if (activeStatus.tunneler?.public_addr) {
      return { label: "Public IP", addr: activeStatus.tunneler.public_addr };
    }
    const cands = activeStatus.connectivity?.candidates ?? [];
    for (const [kind, label] of [
      ["upnp_ipv4", "Public IP"],
      ["natpmp_ipv4", "Public IP"],
      ["ipv6_direct", "Public IP"],
      ["lan_ipv4", "LAN IP"],
    ] as const) {
      const found = cands.find((c) => c.kind === kind);
      if (found) return { label, addr: found.addr };
    }
    return { label: "Local IP", addr: `127.0.0.1:${selectedServer.port}` };
  }, [selectedServer, activeStatus]);
  const activeCaps = useMemo(() => {
    if (!selectedServer) return FALLBACK_CAPS[0];
    return (
      capabilities.find((c) => c.engine === selectedServer.engine) ??
      capabilities.find((c) => c.backend === selectedServer.backend) ??
      FALLBACK_CAPS[0]
    );
  }, [selectedServer, capabilities]);

  const notify = (msg: string) => {
    setNotice(msg);
    setTimeout(() => setNotice(null), 2400);
  };

  useEffect(() => {
    setEditDraft(selectedServer ? { ...selectedServer } : null);
    setShowMoreMenu(false);
    if (selectedServer && detailTab === "addons" && !activeCaps.supports_plugins && !activeCaps.supports_mods) {
      setDetailTab("overview");
    }
  }, [selectedServer?.id]);

  const refreshCoordHealth = async (url: string) => {
    if (!isTauri()) return;
    try {
      const res = await invoke<{ ok?: boolean; active_sessions?: number }>("check_coordination_health", {
        coordUrl: url,
      });
      setCoordHealth({
        ok: Boolean(res?.ok),
        detail: res?.ok ? `Online (${res?.active_sessions ?? 0})` : "Offline",
      });
    } catch {
      setCoordHealth({ ok: false, detail: "Offline" });
    }
  };

  useEffect(() => {
    if (!isTauri()) return;
    invoke<BackendCapabilities[]>("get_all_backend_capabilities")
      .then(setCapabilities)
      .catch(() => {});
    invoke<ManagedServer[]>("get_servers")
      .then((list) => {
        setServers(list);
        if (list.length > 0) setSelectedServerId((prev) => prev ?? list[0].id);
      })
      .catch(console.error)
      .finally(() => setServersLoaded(true));
    invoke<ServerRuntimeStatus[]>("get_server_statuses")
      .then((list) => {
        const next: Record<string, ServerRuntimeStatus> = {};
        for (const st of list) next[st.server_id] = st;
        setStatuses(next);
      })
      .catch(console.error);
    invoke<ServerNetworkSettings>("get_server_network_settings")
      .then((cfg) => {
        setNetSettings(cfg);
        refreshCoordHealth(cfg.coordination_url);
      })
      .catch(console.error);
    invoke<TunnelerTool[]>("detect_tunnelers").then(setTunnelers).catch(console.error);

    const unlistenLog = listen<ServerLogEvent>("server-log", (event) => {
      const entry = event.payload;
      setLogsByServer((prev) => {
        const list = prev[entry.server_id] ?? [];
        const clipped = list.length > 300 ? list.slice(-300) : list;
        return { ...prev, [entry.server_id]: [...clipped, entry] };
      });
    });

    const unlistenStatus = listen<ServerRuntimeStatus>("server-status", (event) => {
      const st = event.payload;
      setStatuses((prev) => ({ ...prev, [st.server_id]: st }));
    });

    const unlistenInstall = listen<ServerInstallStepEvent>("server-install-step", (event) => {
      const ev = event.payload;
      setInstallRows((prev) => {
        const next =
          prev.length === ev.total_steps
            ? [...prev]
            : Array.from({ length: ev.total_steps }, (_, idx) => ({
                title: idx === ev.step_index ? ev.title : `Step ${idx + 1}`,
                status: "pending" as const,
                detail: "Waiting...",
              }));
        next[ev.step_index] = {
          title: ev.title,
          status: (ev.status as InstallProgressRow["status"]) || "running",
          detail: ev.detail,
        };
        return next;
      });
    });

    return () => {
      unlistenLog.then((f) => f());
      unlistenStatus.then((f) => f());
      unlistenInstall.then((f) => f());
    };
  }, []);

  useEffect(() => {
    logEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [logsByServer, selectedServer?.id, detailTab]);

  useEffect(() => {
    if (viewMode !== "install" || !isTauri()) return;
    const engine = newBackend === "pumpkin" ? "pumpkin" : newEngine;
    invoke<string[]>("list_server_versions", { engine })
      .then((list) => {
        if (list.length > 0) {
          setAvailableVersions(list);
          const preferred =
            list.find((v) => !v.includes("-rc") && !v.includes("-pre") && !v.includes("-snapshot")) ?? list[0];
          setNewVersion(preferred);
        }
      })
      .catch(() => {});
  }, [viewMode, newBackend, newEngine]);

  const copyText = async (key: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedKey(key);
      setTimeout(() => setCopiedKey(null), 1600);
    } catch {
      // Clipboard blocked
    }
  };

  const toggleDefaultTunneler = async (toolId: string) => {
    const nextTool = netSettings.preferred_tunneler === toolId ? "manual" : toolId;
    const updated = { ...netSettings, preferred_tunneler: nextTool };
    setNetSettings(updated);
    if (isTauri()) {
      await invoke("save_server_network_settings", { settings: updated }).catch((e) =>
        setActionError(String(e))
      );
    }
  };

  const refreshSharedIps = async () => {
    if (!isTauri()) return;
    setLoadingSharedIps(true);
    try {
      const list = await invoke<SharedServerIp[]>("list_shared_ips", {
        playerUsername: activeAccount.username,
      });
      setSharedIps(list);
    } catch {
      setSharedIps([]);
    } finally {
      setLoadingSharedIps(false);
    }
  };

  const saveServerSharing = async (serverId: string, nextPlayers: string[], nextAll: boolean) => {
    if (!isTauri()) return;
    try {
      const updated = await invoke<ManagedServer>("update_server_sharing", {
        serverId,
        sharedPlayers: nextPlayers,
        shareAllFugo: nextAll,
      });
      setServers((prev) => prev.map((s) => (s.id === updated.id ? updated : s)));
    } catch (err: any) {
      setActionError(String(err));
    }
  };

  const joinDirectIp = async (ip: string) => {
    setJoinInput(ip);
    setJoining(true);
    setJoinError(null);
    setJoinSession(null);
    setJoinLaunchNote(null);
    try {
      const res = await invoke<JoinSessionResult>("join_server_by_input", {
        input: ip,
        username: activeAccount.username,
      });
      setJoinSession(res);
    } catch (err: any) {
      setJoinError(String(err));
    } finally {
      setJoining(false);
    }
  };

  const openInstallerWizard = () => {
    setInstallStep(1);
    setInstallError(null);
    setInstallDone(false);
    setInstallingServerId(null);
    setInstallRows([]);
    setNewSharingMode(netSettings.preferred_tunneler === "manual" ? "router" : "tunneler");
    setNewTunnelerTool(
      ["pinggy", "bore", "playit", "cloudflared"].includes(netSettings.preferred_tunneler)
        ? netSettings.preferred_tunneler
        : "pinggy"
    );
    setViewMode("install");
  };

  const runStepByStepInstall = async (existingServer?: ManagedServer) => {
    setInstallError(null);
    setInstallDone(false);
    if (!isTauri()) {
      setInstallError("Desktop app required.");
      return;
    }

    const targetBackend = existingServer ? existingServer.backend : newBackend;
    setInstallRows(initialStepsFor(targetBackend));
    setInstallStep(4);

    try {
      let target = existingServer;
      if (!target) {
        const chosenPreferred = newSharingMode === "tunneler" ? newTunnelerTool : "manual";
        const updatedNet = { ...netSettings, preferred_tunneler: chosenPreferred };
        setNetSettings(updatedNet);
        await invoke("save_server_network_settings", { settings: updatedNet }).catch(() => {});

        target = await invoke<ManagedServer>("create_server", {
          req: {
            name: newName.trim(),
            backend: newBackend,
            engine: newBackend === "pumpkin" ? "pumpkin" : newEngine,
            game_version: newVersion,
            loader_version: null,
            port: newPort,
            memory_mb: newMemoryMb,
            motd: `${newName.trim()} — Hosted with Fugo`,
            max_players: 10,
            online_mode: newOnlineMode,
            white_list: false,
            gamemode: "survival",
            difficulty: "normal",
            eula_accepted: newBackend === "pumpkin" ? true : newEulaAccepted,
            requires_approval: newRequiresApproval,
            custom_binary_path: newCustomBinary.trim() || null,
            resource_mode: "client_priority",
          },
        });
        setServers((prev) => [...prev, target!]);
        setSelectedServerId(target.id);
      }

      setInstallingServerId(target.id);
      await invoke("install_server", { serverId: target.id });
      setInstallDone(true);
    } catch (e: any) {
      setInstallError(String(e));
    }
  };

  const handleStartStop = async (server: ManagedServer) => {
    setActionError(null);
    if (!isTauri()) return;
    const isRunning = Boolean(statuses[server.id]?.running);
    try {
      if (isRunning) {
        await invoke("stop_server", { serverId: server.id });
      } else {
        setDetailTab("overview");
        await invoke("start_server", { serverId: server.id });
      }
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleRestart = async (server: ManagedServer) => {
    setActionError(null);
    if (!isTauri()) return;
    try {
      await invoke("restart_server", { serverId: server.id });
      notify("Restarting server");
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleForceStop = async (server: ManagedServer) => {
    setActionError(null);
    if (!isTauri()) return;
    try {
      await invoke("force_stop_server", { serverId: server.id });
      notify("Server force stopped");
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleImportServer = async () => {
    if (!isTauri()) return;
    const picked = await invoke<string | null>("pick_directory");
    if (!picked) return;
    try {
      const imported = await invoke<ManagedServer>("import_server_directory", {
        sourcePath: picked,
        nameOverride: null,
      });
      setServers((prev) => [...prev, imported]);
      setSelectedServerId(imported.id);
      notify(`Imported ${imported.name}`);
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleDuplicateServer = async (id: string) => {
    if (!isTauri()) return;
    try {
      const copy = await invoke<ManagedServer>("duplicate_server", { id });
      setServers((prev) => [...prev, copy]);
      setSelectedServerId(copy.id);
      notify(`Duplicated ${copy.name}`);
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleQuickBackup = async (id: string) => {
    if (!isTauri()) return;
    try {
      await invoke("create_server_backup", { serverId: id, reason: "manual", worldOnly: null });
      notify("Backup created");
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleSaveDraft = async () => {
    if (!editDraft || !isTauri()) return;
    setActionError(null);
    try {
      const updated = await invoke<ManagedServer>("update_server", { server: editDraft });
      setServers((prev) => prev.map((s) => (s.id === updated.id ? updated : s)));
      notify("Saved");
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleDeleteServer = async (id: string) => {
    if (!isTauri()) return;
    setActionError(null);
    try {
      await invoke("delete_server", { id });
      setServers((prev) => {
        const rest = prev.filter((s) => s.id !== id);
        if (selectedServerId === id) setSelectedServerId(rest[0]?.id ?? null);
        return rest;
      });
      notify("Server deleted");
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleSendConsole = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedServer || !consoleInput.trim() || !isTauri()) return;
    const cmd = consoleInput.trim();
    setCmdHistory((prev) => [cmd, ...prev.filter((c) => c !== cmd)].slice(0, 40));
    setCmdHistIdx(-1);
    setConsoleInput("");
    setLogsByServer((prev) => ({
      ...prev,
      [selectedServer.id]: [
        ...(prev[selectedServer.id] ?? []),
        {
          server_id: selectedServer.id,
          text: `> ${cmd}`,
          level: "info",
          timestamp: new Date().toLocaleTimeString(),
        },
      ],
    }));
    try {
      await invoke("send_server_command", { serverId: selectedServer.id, command: cmd });
    } catch (err: any) {
      setActionError(String(err));
    }
  };

  const handleConsoleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowUp" && cmdHistory.length > 0) {
      e.preventDefault();
      const nextIdx = Math.min(cmdHistIdx + 1, cmdHistory.length - 1);
      setCmdHistIdx(nextIdx);
      setConsoleInput(cmdHistory[nextIdx]);
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      if (cmdHistIdx <= 0) {
        setCmdHistIdx(-1);
        setConsoleInput("");
      } else {
        const nextIdx = cmdHistIdx - 1;
        setCmdHistIdx(nextIdx);
        setConsoleInput(cmdHistory[nextIdx]);
      }
    }
  };

  const loadLogTail = async () => {
    if (!selectedServer || !isTauri()) return;
    try {
      const lines = await invoke<string[]>("read_server_log_tail", {
        serverId: selectedServer.id,
        maxLines: 150,
      });
      setLogsByServer((prev) => ({
        ...prev,
        [selectedServer.id]: lines.map((text) => ({
          server_id: selectedServer.id,
          text,
          level: "info",
          timestamp: "log",
        })),
      }));
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const handleJoin = async (e: React.FormEvent) => {
    e.preventDefault();
    setJoinError(null);
    setJoinLaunchNote(null);
    setJoinSession(null);
    const clean = joinInput.trim();
    if (!clean) {
      setJoinError("Enter an invite code or server address.");
      return;
    }
    if (!isTauri()) {
      setJoinError("Requires the Fugo desktop app.");
      return;
    }
    setJoining(true);
    try {
      const res = await invoke<JoinSessionResult>("join_server_by_input", {
        input: clean,
        username: activeAccount.username,
      });
      setJoinSession(res);
    } catch (err: any) {
      setJoinError(String(err));
    } finally {
      setJoining(false);
    }
  };

  const handleLaunchAndJoin = async () => {
    if (!joinSession || !isTauri()) return;
    const inst = instances.find((i) => i.id === selectedInstanceId) ?? instances[0];
    if (!inst) {
      setJoinLaunchNote("Select an instance first.");
      return;
    }
    await copyText("join-addr", joinSession.connect_address);
    try {
      await invoke("launch_instance_to_server", {
        instanceId: inst.id,
        serverAddr: joinSession.connect_address,
      });
      onLaunchedInstance(inst.id);
      setJoinLaunchNote(
        inst.edition === "rust"
          ? `Address copied (${joinSession.connect_address})`
          : `Joining ${joinSession.connect_address}`
      );
    } catch (err: any) {
      setJoinLaunchNote(String(err));
    }
  };

  const saveNetSettings = async () => {
    if (!isTauri()) return;
    try {
      await invoke("save_server_network_settings", { settings: netSettings });
      setNetSavedNotice(true);
      setTimeout(() => setNetSavedNotice(false), 2000);
      refreshCoordHealth(netSettings.coordination_url);
    } catch (e: any) {
      setActionError(String(e));
    }
  };

  const selectedInstance = instances.find((i) => i.id === selectedInstanceId) ?? instances[0];
  const javaCaps = capabilities.filter((c) => c.backend === "java");

  /* ============================================================================
     INLINE VIEW 1: STEP-BY-STEP SERVER INSTALLATION (NO OVERLAY)
     ============================================================================ */
  if (viewMode === "install") {
    const stepLabels = [
      { n: 1 as InstallStep, title: "Backend" },
      { n: 2 as InstallStep, title: "Configure" },
      { n: 3 as InstallStep, title: "Review" },
      { n: 4 as InstallStep, title: "Install" },
    ];

    return (
      <div className="fugo-tab-enter px-8 pb-12 pt-26 max-w-4xl mx-auto space-y-5 overflow-y-auto h-full">
        <div className="flex items-center gap-3 border-b border-white/15 pb-4">
          <button type="button" onClick={() => setViewMode("main")} className="fugo-secondary-btn cursor-pointer">
            <ArrowLeft className="w-3.5 h-3.5 text-[#FFA048]" />
            <span>Back</span>
          </button>
          <h1 className="text-[20px] font-bold text-white tracking-tight">New Server</h1>
        </div>

        <div className="fugo-panel p-2.5 grid grid-cols-4 gap-2">
          {stepLabels.map(({ n, title }) => {
            const active = installStep === n;
            const completed = installStep > n || (n === 4 && installDone);
            return (
              <div
                key={n}
                className={`flex items-center gap-2 px-3 py-2 rounded-[12px] border transition-all ${
                  active
                    ? "bg-white/12 border-white/30 text-white"
                    : completed
                    ? "bg-emerald-500/15 border-emerald-400/30 text-emerald-200"
                    : "bg-white/[0.03] border-white/[0.06] text-white/55"
                }`}
              >
                <span
                  className={`w-5 h-5 rounded-full text-[11px] font-bold flex items-center justify-center shrink-0 ${
                    completed ? "bg-emerald-500 text-white" : active ? "bg-[#E86A17] text-white" : "bg-white/10 text-white/65"
                  }`}
                >
                  {completed ? <Check className="w-3 h-3" /> : n}
                </span>
                <span className="text-xs font-bold truncate">{title}</span>
              </div>
            );
          })}
        </div>

        {installStep === 1 && (
          <div className="fugo-panel p-6 space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
              <button
                type="button"
                onClick={() => setNewBackend("java")}
                className={`p-4 rounded-[16px] border text-left space-y-1 transition-all cursor-pointer ${
                  newBackend === "java" ? "bg-[#E86A17]/20 border-[#E86A17]/70" : "bg-white/[0.04] border-white/12 hover:bg-white/[0.08]"
                }`}
              >
                <div className="text-sm font-bold text-white">Java Server</div>
                <div className="text-xs text-white/70">Vanilla · Paper · Pufferfish · Fabric · Forge · NeoForge</div>
              </button>

              <button
                type="button"
                onClick={() => setNewBackend("pumpkin")}
                className={`p-4 rounded-[16px] border text-left space-y-1 transition-all cursor-pointer ${
                  newBackend === "pumpkin" ? "bg-amber-500/20 border-amber-400/70" : "bg-white/[0.04] border-white/12 hover:bg-white/[0.08]"
                }`}
              >
                <div className="text-sm font-bold text-white">Pumpkin (Rust)</div>
                <div className="text-xs text-white/70">Native Rust server · Java 26.3 & Bedrock 1.26.63</div>
              </button>
            </div>

            {newBackend === "java" && (
              <div className="grid grid-cols-3 sm:grid-cols-6 gap-2">
                {javaCaps.map((c) => (
                  <button
                    key={c.engine}
                    type="button"
                    onClick={() => setNewEngine(c.engine)}
                    className={`py-2 px-2 rounded-[12px] text-xs font-bold border transition-all cursor-pointer ${
                      newEngine === c.engine
                        ? "bg-[#E86A17]/22 text-[#FFA048] border-[#E86A17]/70"
                        : "bg-white/[0.04] text-white/70 border-white/12 hover:bg-white/[0.08]"
                    }`}
                  >
                    {c.label}
                  </button>
                ))}
              </div>
            )}

            <div className="flex justify-end pt-2 border-t border-white/12">
              <button type="button" onClick={() => setInstallStep(2)} className="fugo-btn-primary px-5 py-2 text-xs font-bold flex items-center gap-1.5 cursor-pointer">
                <span>Next</span>
                <ArrowRight className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        )}

        {installStep === 2 && (
          <div className="fugo-panel p-6 space-y-4">
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
              <div>
                <label className="text-xs font-semibold text-white/75">Name</label>
                <input
                  type="text"
                  placeholder="Survival World"
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                  className="fugo-input w-full h-9 px-3 text-sm mt-1 select-text"
                />
              </div>
              <div>
                <label className="text-xs font-semibold text-white/75 block mb-1">
                  {newBackend === "pumpkin" ? "Pumpkin Build" : "Version"}
                </label>
                <Dropdown
                  ariaLabel={newBackend === "pumpkin" ? "Pumpkin Build" : "Version"}
                  value={newVersion}
                  onChange={setNewVersion}
                  options={availableVersions.map((v) => ({
                    value: v,
                    label: newBackend === "pumpkin" ? `${v} (${pumpkinClientsLabel(v)})` : v,
                  }))}
                />
                {newBackend === "pumpkin" && (
                  <div className="text-[11px] text-[#FFA048] mt-1">
                    Join with {pumpkinClientsLabel(newVersion)}
                  </div>
                )}
              </div>
              <div>
                <label className="text-xs font-semibold text-white/75">Port</label>
                <input
                  type="number"
                  min={1024}
                  max={65535}
                  value={newPort}
                  onChange={(e) => setNewPort(Number(e.target.value))}
                  className="fugo-input w-full h-9 px-3 text-sm font-mono mt-1 select-text"
                />
              </div>
              <div>
                <label className="text-xs font-semibold text-white/75">Custom File (optional)</label>
                <input
                  type="text"
                  value={newCustomBinary}
                  onChange={(e) => setNewCustomBinary(e.target.value)}
                  placeholder="Auto"
                  className="fugo-input w-full h-9 px-3 font-mono text-xs mt-1 select-text"
                />
              </div>
            </div>

            {newBackend === "java" && (
              <div>
                <div className="flex items-center justify-between text-xs">
                  <span className="font-semibold text-white/75">Memory</span>
                  <span className="text-[#FFA048] font-bold font-mono">{newMemoryMb} MB</span>
                </div>
                <input
                  type="range"
                  min={1024}
                  max={16384}
                  step={512}
                  value={newMemoryMb}
                  onChange={(e) => setNewMemoryMb(Number(e.target.value))}
                  className="w-full mt-2 accent-[#E86A17] cursor-pointer"
                />
              </div>
            )}

            <div className="space-y-3 pt-2 border-t border-white/12">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-white">Online Mode</span>
                <ToggleSwitch ariaLabel="Online Mode" checked={newOnlineMode} onChange={setNewOnlineMode} />
              </div>

              <div className="space-y-2">
                <label className="text-xs font-semibold text-white block">Server Sharing</label>
                <div className="grid grid-cols-2 gap-2">
                  <button
                    type="button"
                    onClick={() => setNewSharingMode("tunneler")}
                    className={`p-2.5 rounded-[12px] border text-left transition-all cursor-pointer ${
                      newSharingMode === "tunneler"
                        ? "bg-[#E86A17]/20 border-[#E86A17]/70 text-white"
                        : "bg-white/[0.04] border-white/12 text-white/75 hover:bg-white/[0.08]"
                    }`}
                  >
                    <div className="text-xs font-bold">Tunneler (Free)</div>
                    <div className="text-[10px] text-white/65">No router setup needed</div>
                  </button>
                  <button
                    type="button"
                    onClick={() => setNewSharingMode("router")}
                    className={`p-2.5 rounded-[12px] border text-left transition-all cursor-pointer ${
                      newSharingMode === "router"
                        ? "bg-[#E86A17]/20 border-[#E86A17]/70 text-white"
                        : "bg-white/[0.04] border-white/12 text-white/75 hover:bg-white/[0.08]"
                    }`}
                  >
                    <div className="text-xs font-bold">Router Setup</div>
                    <div className="text-[10px] text-white/65">UPnP / port forward :{newPort}</div>
                  </button>
                </div>

                {newSharingMode === "tunneler" && (
                  <div className="grid grid-cols-4 gap-1.5">
                    {[
                      { id: "pinggy", label: "Pinggy" },
                      { id: "bore", label: "bore" },
                      { id: "playit", label: "playit.gg" },
                      { id: "cloudflared", label: "Cloudflare" },
                    ].map((opt) => (
                      <button
                        key={opt.id}
                        type="button"
                        onClick={() => setNewTunnelerTool(opt.id)}
                        className={`py-1.5 px-2 rounded-[10px] text-[11px] font-bold border transition-colors cursor-pointer ${
                          newTunnelerTool === opt.id
                            ? "bg-[#E86A17]/22 border-[#FFA048]/60 text-[#FFA048]"
                            : "bg-white/[0.04] border-white/12 text-white/70 hover:bg-white/[0.08]"
                        }`}
                      >
                        {opt.label}
                      </button>
                    ))}
                  </div>
                )}
              </div>
            </div>

            <div className="flex items-center justify-between pt-2 border-t border-white/12">
              <button type="button" onClick={() => setInstallStep(1)} className="fugo-secondary-btn cursor-pointer">
                <ArrowLeft className="w-3.5 h-3.5" />
                <span>Back</span>
              </button>
              <button type="button" disabled={!newName.trim()} onClick={() => setInstallStep(3)} className="fugo-btn-primary px-5 py-2 text-xs font-bold flex items-center gap-1.5 cursor-pointer">
                <span>Next</span>
                <ArrowRight className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        )}

        {installStep === 3 && (
          <div className="fugo-panel p-6 space-y-4">
            <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
              <div className="p-3 rounded-[12px] bg-white/[0.05] border border-white/12">
                <span className="text-[10px] uppercase text-white/55 block">Name</span>
                <span className="text-xs font-bold text-white truncate block">{newName}</span>
              </div>
              <div className="p-3 rounded-[12px] bg-white/[0.05] border border-white/12">
                <span className="text-[10px] uppercase text-white/55 block">Backend</span>
                <span className="text-xs font-bold text-[#FFA048] uppercase block">
                  {newBackend === "pumpkin" ? "Pumpkin" : newEngine}
                </span>
              </div>
              <div className="p-3 rounded-[12px] bg-white/[0.05] border border-white/12">
                <span className="text-[10px] uppercase text-white/55 block">Version</span>
                <span className="text-xs font-bold text-white font-mono block">{newVersion}</span>
              </div>
              <div className="p-3 rounded-[12px] bg-white/[0.05] border border-white/12">
                <span className="text-[10px] uppercase text-white/55 block">Port</span>
                <span className="text-xs font-bold text-white font-mono block">{newPort}</span>
              </div>
            </div>

            {newBackend === "java" && (
              <label className="flex items-center gap-3 p-3.5 rounded-[12px] bg-white/[0.05] border border-white/15 text-xs text-white cursor-pointer">
                <input
                  type="checkbox"
                  checked={newEulaAccepted}
                  onChange={(e) => setNewEulaAccepted(e.target.checked)}
                  className="w-4 h-4 accent-[#E86A17] cursor-pointer"
                />
                <span>Accept Minecraft EULA (aka.ms/MinecraftEULA)</span>
              </label>
            )}

            <div className="flex items-center justify-between pt-2 border-t border-white/12">
              <button type="button" onClick={() => setInstallStep(2)} className="fugo-secondary-btn cursor-pointer">
                <ArrowLeft className="w-3.5 h-3.5" />
                <span>Back</span>
              </button>
              <button
                type="button"
                disabled={newBackend === "java" && !newEulaAccepted}
                onClick={() => runStepByStepInstall()}
                className="fugo-btn-primary px-6 py-2 text-xs font-bold flex items-center gap-1.5 cursor-pointer"
              >
                <span>Install</span>
                <ArrowRight className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        )}

        {installStep === 4 && (
          <div className="fugo-panel p-6 space-y-4">
            <div className="space-y-2">
              {installRows.map((row, idx) => (
                <div
                  key={idx}
                  className={`p-3 rounded-[12px] border flex items-center gap-3 ${
                    row.status === "done"
                      ? "bg-emerald-500/10 border-emerald-400/30"
                      : row.status === "failed"
                      ? "bg-rose-500/12 border-rose-400/35"
                      : row.status === "running"
                      ? "bg-[#E86A17]/15 border-[#E86A17]/45"
                      : "bg-white/[0.03] border-white/10 opacity-70"
                  }`}
                >
                  {row.status === "done" ? (
                    <CheckCircle2 className="w-4 h-4 text-emerald-400 shrink-0" />
                  ) : row.status === "failed" ? (
                    <XCircle className="w-4 h-4 text-rose-400 shrink-0" />
                  ) : row.status === "running" ? (
                    <Loader2 className="w-4 h-4 text-[#FFA048] animate-spin shrink-0" />
                  ) : (
                    <span className="w-4 h-4 rounded-full border border-white/30 shrink-0" />
                  )}
                  <div className="min-w-0 flex-1">
                    <div className="text-xs font-bold text-white">{row.title}</div>
                    <div className="text-[11px] text-white/70 truncate">{row.detail}</div>
                  </div>
                </div>
              ))}
            </div>

            {installError && (
              <div className="p-3 rounded-[12px] bg-rose-500/15 border border-rose-400/35 text-xs text-rose-200">
                {installError}
              </div>
            )}

            <div className="flex items-center justify-between pt-2 border-t border-white/12">
              <button type="button" onClick={() => setViewMode("main")} className="fugo-secondary-btn cursor-pointer">
                <span>Done</span>
              </button>
              {installError && installingServerId && (
                <button
                  type="button"
                  onClick={() => {
                    const existing = servers.find((s) => s.id === installingServerId);
                    if (existing) runStepByStepInstall(existing);
                  }}
                  className="fugo-btn-primary px-5 py-2 text-xs font-bold cursor-pointer"
                >
                  Retry
                </button>
              )}
              {installDone && installingServerId && (
                <button
                  type="button"
                  onClick={() => {
                    const srv = servers.find((s) => s.id === installingServerId);
                    setViewMode("main");
                    if (srv) handleStartStop(srv);
                  }}
                  className="fugo-btn-primary px-5 py-2 text-xs font-bold flex items-center gap-1.5 cursor-pointer"
                >
                  <Play className="w-3.5 h-3.5 fill-current" />
                  <span>Start</span>
                </button>
              )}
            </div>
          </div>
        )}
      </div>
    );
  }

  /* ============================================================================
     INLINE VIEW 2: COORDINATION SETTINGS (NO OVERLAY)
     ============================================================================ */
  if (viewMode === "network") {
    return (
      <div className="fugo-tab-enter px-8 pb-12 pt-26 max-w-3xl mx-auto space-y-5 overflow-y-auto h-full">
        <div className="flex items-center gap-3 border-b border-white/15 pb-4">
          <button type="button" onClick={() => setViewMode("main")} className="fugo-secondary-btn cursor-pointer">
            <ArrowLeft className="w-3.5 h-3.5 text-[#FFA048]" />
            <span>Back</span>
          </button>
          <h1 className="text-[20px] font-bold text-white tracking-tight flex items-center gap-2">
            <ShieldCheck className="w-5 h-5 text-[#E86A17]" />
            <span>Network Settings</span>
          </h1>
        </div>

        <div className="fugo-panel p-6 space-y-4">
          {netSavedNotice && (
            <div className="p-2.5 rounded-[12px] bg-emerald-500/15 border border-emerald-400/30 text-xs font-semibold text-emerald-200">
              Saved
            </div>
          )}

          <div>
            <label className="text-xs font-semibold text-white/75">Coordination URL</label>
            <div className="flex gap-2 mt-1">
              <input
                type="text"
                value={netSettings.coordination_url}
                onChange={(e) => setNetSettings({ ...netSettings, coordination_url: e.target.value })}
                className="fugo-input flex-1 h-9 px-3 font-mono text-xs select-text"
              />
              <button type="button" onClick={() => refreshCoordHealth(netSettings.coordination_url)} className="fugo-secondary-btn cursor-pointer">
                Test
              </button>
            </div>
          </div>

          <div>
            <label className="text-xs font-semibold text-white/75 block mb-1">Default Tunneler</label>
            <Dropdown
              ariaLabel="Default Tunneler"
              value={netSettings.preferred_tunneler}
              onChange={(v) => setNetSettings({ ...netSettings, preferred_tunneler: v })}
              options={[
                { value: "auto", label: "Auto (when LAN-only)" },
                { value: "manual", label: "Manual only" },
                { value: "pinggy", label: "Pinggy (Free)" },
                { value: "bore", label: "bore (Free)" },
                { value: "playit", label: "playit.gg (Free)" },
                { value: "cloudflared", label: "Cloudflare (Free)" },
                { value: "ngrok", label: "ngrok" },
                { value: "custom", label: "Custom Command" },
              ]}
            />
          </div>

          <div>
            <label className="text-xs font-semibold text-white/75">Custom Tunneler Command</label>
            <input
              type="text"
              value={netSettings.custom_tunneler_cmd ?? ""}
              onChange={(e) => setNetSettings({ ...netSettings, custom_tunneler_cmd: e.target.value || null })}
              placeholder="bore local {port} --to bore.pub"
              className="fugo-input w-full h-9 px-3 font-mono text-xs mt-1 select-text"
            />
          </div>

          <div>
            <label className="text-xs font-semibold text-white/75">Default Pumpkin Binary</label>
            <input
              type="text"
              value={netSettings.custom_pumpkin_path ?? ""}
              onChange={(e) => setNetSettings({ ...netSettings, custom_pumpkin_path: e.target.value || null })}
              placeholder="Auto"
              className="fugo-input w-full h-9 px-3 font-mono text-xs mt-1 select-text"
            />
          </div>

          <div className="flex justify-end gap-2 pt-2 border-t border-white/12">
            <button type="button" onClick={saveNetSettings} className="fugo-btn-primary px-5 py-2 text-xs font-bold cursor-pointer">
              Save
            </button>
          </div>
        </div>
      </div>
    );
  }

  /* ============================================================================
     MAIN SERVERS VIEW (PRESERVED LAYOUT + APPLE SIMPLICITY)
     ============================================================================ */
  return (
    <div className="fugo-tab-enter px-8 pb-10 pt-26 max-w-6xl mx-auto space-y-5 overflow-y-auto h-full">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-white/15 pb-4">
        <div className="flex items-center gap-3">
          <h1 className="text-[20px] font-bold text-white tracking-tight">Servers</h1>
          <span className="text-[11px] font-bold text-white/75 bg-white/[0.08] border border-white/15 px-2.5 py-0.5 rounded-full">
            {servers.length}
          </span>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => setViewMode("network")}
            className="fugo-secondary-btn cursor-pointer"
            title="Network Settings"
          >
            <span className={`w-2 h-2 rounded-full ${coordHealth.ok ? "bg-emerald-400" : "bg-amber-400"}`} />
            <Settings2 className="w-3.5 h-3.5 text-white/75" />
          </button>

          <button type="button" onClick={handleImportServer} className="fugo-secondary-btn cursor-pointer" title="Import Server">
            <FolderInput className="w-3.5 h-3.5 text-[#FFA048]" />
            <span>Import</span>
          </button>

          <button
            type="button"
            onClick={openInstallerWizard}
            className="fugo-btn-primary h-[34px] px-4 text-xs font-bold flex items-center gap-1.5 cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>New Server</span>
          </button>
        </div>
      </div>

      {/* Feedback Banner */}
      {notice && (
        <div className="p-3 rounded-[12px] bg-emerald-500/15 border border-emerald-400/30 text-xs font-semibold text-emerald-200 flex items-center gap-2">
          <Check className="w-4 h-4 shrink-0" />
          <span>{notice}</span>
        </div>
      )}
      {actionError && (
        <div className="p-3 rounded-[12px] bg-rose-500/15 border border-rose-400/35 text-xs text-rose-200 flex items-center justify-between">
          <span>{actionError}</span>
          <button type="button" onClick={() => setActionError(null)} className="cursor-pointer">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* Share / Join Server Bar (Direct IP + View Shared IPs) */}
      <section className="fugo-panel p-4 space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-2 text-sm font-bold text-white">
            <Globe className="w-4 h-4 text-[#FFA048]" />
            <span>Join Server</span>
          </div>

          <div className="flex flex-wrap items-center gap-2 flex-1 max-w-xl justify-end">
            <form onSubmit={handleJoin} className="flex items-center gap-2 flex-1 min-w-[200px]">
              <input
                type="text"
                placeholder="Server IP (host:port)"
                value={joinInput}
                onChange={(e) => setJoinInput(e.target.value)}
                className="fugo-input h-9 flex-1 px-3 font-mono text-xs select-text"
              />
              <button type="submit" disabled={joining || !joinInput.trim()} className="fugo-btn-primary h-9 px-4 text-xs font-bold flex items-center gap-1.5 cursor-pointer">
                {joining ? <RefreshCw className="w-3.5 h-3.5 animate-spin" /> : <Wifi className="w-3.5 h-3.5" />}
                <span>Join</span>
              </button>
            </form>
            <button
              type="button"
              onClick={() => {
                const next = !showSharedIps;
                setShowSharedIps(next);
                if (next) refreshSharedIps();
              }}
              className="fugo-secondary-btn h-9 cursor-pointer"
            >
              <Network className="w-3.5 h-3.5 text-[#FFA048]" />
              <span>{showSharedIps ? "Hide Shared IPs" : "View Shared IPs"}</span>
            </button>
          </div>
        </div>

        {showSharedIps && (
          <div className="p-3 rounded-[14px] bg-white/[0.04] border border-white/12 space-y-2">
            <div className="flex items-center justify-between">
              <span className="text-xs font-bold text-white">Shared IPs</span>
              <button
                type="button"
                onClick={refreshSharedIps}
                disabled={loadingSharedIps}
                className="fugo-secondary-btn h-7 px-2.5 text-[11px] cursor-pointer"
              >
                <RefreshCw className={`w-3 h-3 text-[#FFA048] ${loadingSharedIps ? "animate-spin" : ""}`} />
                <span>Refresh</span>
              </button>
            </div>
            {sharedIps.length === 0 ? (
              <div className="text-xs text-white/60 py-2">
                {loadingSharedIps ? "Checking running servers..." : "No shared servers running right now."}
              </div>
            ) : (
              <div className="space-y-1.5">
                {sharedIps.map((entry) => {
                  const displayAddr = entry.public_ip || entry.lan_ip || "";
                  return (
                    <div
                      key={entry.id}
                      className="p-2.5 rounded-[12px] bg-[#0A0E18]/75 border border-white/12 flex flex-wrap items-center justify-between gap-2"
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        <span
                          className={`w-2 h-2 rounded-full shrink-0 ${
                            entry.is_public ? "bg-emerald-400" : "bg-amber-400"
                          }`}
                        />
                        <div className="min-w-0">
                          <div className="flex items-center gap-2">
                            <span className="text-xs font-bold text-white truncate">{entry.server_name}</span>
                            {entry.game_version && (
                              <span className="text-[10px] font-mono text-white/55">
                                {entry.engine} {entry.game_version}
                              </span>
                            )}
                          </div>
                          <div className="text-[11px] text-white/70 flex flex-wrap items-center gap-2">
                            <span className={entry.is_public ? "text-emerald-300 font-semibold" : "text-amber-300 font-semibold"}>
                              {entry.is_public ? entry.method : "Running (Not public IP)"}
                            </span>
                            {displayAddr && (
                              <span className="font-mono text-white/90">{displayAddr}</span>
                            )}
                          </div>
                        </div>
                      </div>
                      {displayAddr && (
                        <div className="flex items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => copyText(entry.id, displayAddr)}
                            className="fugo-secondary-btn h-7 px-2.5 text-[11px] cursor-pointer"
                          >
                            {copiedKey === entry.id ? <Check className="w-3 h-3 text-emerald-400" /> : <Copy className="w-3 h-3" />}
                            <span>{copiedKey === entry.id ? "Copied" : "Copy"}</span>
                          </button>
                          <button
                            type="button"
                            onClick={() => joinDirectIp(displayAddr)}
                            className="fugo-btn-primary h-7 px-3 text-[11px] font-bold cursor-pointer"
                          >
                            Join
                          </button>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}

        {joinError && (
          <div className="p-2.5 rounded-[12px] bg-rose-500/15 border border-rose-400/30 text-xs text-rose-200 flex items-center gap-2">
            <AlertTriangle className="w-3.5 h-3.5 shrink-0" />
            <span>{joinError}</span>
          </div>
        )}

        {joinSession && (
          <div className="p-3.5 rounded-[14px] bg-emerald-500/12 border border-emerald-400/30 flex flex-wrap items-center justify-between gap-3">
            <div className="space-y-0.5 min-w-0">
              <div className="flex items-center gap-2">
                <span className="text-sm font-bold text-white">{joinSession.server_name}</span>
                {joinSession.game_version && (
                  <span className="text-[10px] font-bold uppercase px-2 py-0.5 rounded-full bg-white/12 text-white">
                    {joinSession.engine} {joinSession.game_version}
                  </span>
                )}
              </div>
              {joinSession.online_mode && activeAccount.is_offline && (
                <div className="text-[11px] text-amber-200">Microsoft account required</div>
              )}
              {joinLaunchNote && <div className="text-[11px] text-emerald-200">{joinLaunchNote}</div>}
            </div>

            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => copyText("join-addr", joinSession.connect_address)}
                className="fugo-secondary-btn font-mono text-[11px] cursor-pointer"
                title="Copy address"
              >
                {copiedKey === "join-addr" ? <Check className="w-3.5 h-3.5 text-emerald-400" /> : <Copy className="w-3.5 h-3.5" />}
                <span>{joinSession.connect_address}</span>
              </button>

              {instances.length > 0 && (
                <Dropdown
                  ariaLabel="Instance"
                  className="w-40"
                  value={selectedInstance?.id ?? ""}
                  onChange={onSelectInstance}
                  options={instances.map((i) => ({ value: i.id, label: i.name }))}
                />
              )}

              <button type="button" onClick={handleLaunchAndJoin} className="fugo-btn-primary h-9 px-4 text-xs font-bold flex items-center gap-1.5 cursor-pointer">
                <Play className="w-3.5 h-3.5 fill-current" />
                <span>Play</span>
              </button>
            </div>
          </div>
        )}
      </section>

      {/* Main Host Area */}
      {!serversLoaded ? null : servers.length === 0 ? (
        <div className="fugo-panel p-12 text-center space-y-3">
          <Server className="w-8 h-8 mx-auto text-[#FFA048]" />
          <div className="text-base font-bold text-white">No Servers Yet</div>
          <button type="button" onClick={openInstallerWizard} className="fugo-btn-primary h-9 px-5 text-xs font-bold inline-flex items-center gap-1.5 cursor-pointer">
            <Plus className="w-3.5 h-3.5" />
            <span>Create Server</span>
          </button>
        </div>
      ) : (
        <div className="grid grid-cols-1 lg:grid-cols-[260px_1fr] gap-5 items-start">
          {/* Left Rail */}
          <aside className="fugo-panel p-2.5 space-y-1.5">
            {servers.map((srv) => {
              const st = statuses[srv.id];
              const isSelected = selectedServer?.id === srv.id;
              return (
                <button
                  key={srv.id}
                  type="button"
                  onClick={() => setSelectedServerId(srv.id)}
                  className={`w-full text-left p-3 rounded-[12px] border transition-all cursor-pointer ${
                    isSelected
                      ? "bg-[#E86A17]/20 border-[#E86A17]/60"
                      : "bg-white/[0.02] border-transparent hover:bg-white/[0.07]"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-[13px] font-bold text-white truncate">{srv.name}</span>
                    <span className={`w-2 h-2 rounded-full shrink-0 ${st?.running ? "bg-emerald-400 shadow-[0_0_8px_#34d399]" : "bg-white/25"}`} />
                  </div>
                  <div className="flex items-center justify-between mt-1 text-[10px] text-white/65 font-mono">
                    <span className="uppercase">{srv.engine}</span>
                    <span>{srv.game_version} · :{srv.port}</span>
                  </div>
                </button>
              );
            })}
          </aside>

          {/* Right Panel */}
          {selectedServer && (
            <section className="space-y-4 min-w-0">
              {/* Server Control Header */}
              <div className="fugo-panel p-4 flex flex-wrap items-center justify-between gap-3">
                <div className="flex flex-wrap items-center gap-2 min-w-0">
                  <h2 className="text-lg font-bold text-white truncate">{selectedServer.name}</h2>
                  <span className="text-[10px] font-bold uppercase px-2 py-0.5 rounded-full bg-white/10 text-white/90">
                    {activeCaps.label} {selectedServer.game_version}
                  </span>
                  {selectedServer.backend === "pumpkin" && (
                    <span className="text-[10px] font-semibold px-2 py-0.5 rounded-full bg-amber-500/15 border border-amber-400/30 text-amber-200">
                      {pumpkinClientsLabel(selectedServer.game_version)}
                    </span>
                  )}
                </div>

                <div className="flex items-center gap-2 relative">
                  <button
                    type="button"
                    onClick={() => handleStartStop(selectedServer)}
                    className={`h-9 px-4 rounded-[12px] text-xs font-bold flex items-center gap-1.5 cursor-pointer ${
                      activeStatus?.running
                        ? "bg-rose-600 hover:bg-rose-500 text-white"
                        : "fugo-btn-primary"
                    }`}
                  >
                    {activeStatus?.running ? <Square className="w-3.5 h-3.5 fill-current" /> : <Play className="w-3.5 h-3.5 fill-current" />}
                    <span>{activeStatus?.running ? "Stop" : "Start"}</span>
                  </button>

                  <button
                    type="button"
                    onClick={() => handleRestart(selectedServer)}
                    className="fugo-secondary-btn cursor-pointer"
                    title="Restart"
                  >
                    <RotateCw className="w-3.5 h-3.5" />
                  </button>

                  <button
                    type="button"
                    onClick={() => handleQuickBackup(selectedServer.id)}
                    className="fugo-secondary-btn cursor-pointer"
                    title="Backup"
                  >
                    <Archive className="w-3.5 h-3.5 text-[#FFA048]" />
                  </button>

                  <button
                    type="button"
                    onClick={() => setShowMoreMenu((v) => !v)}
                    className="fugo-secondary-btn cursor-pointer"
                    title="More actions"
                  >
                    <MoreHorizontal className="w-4 h-4" />
                  </button>

                  {showMoreMenu && (
                    <div className="glass-popover absolute right-0 top-11 w-44 p-1 z-30 flex flex-col text-xs">
                      {activeStatus?.running && (
                        <button
                          type="button"
                          onClick={() => {
                            setShowMoreMenu(false);
                            handleForceStop(selectedServer);
                          }}
                          className="flex items-center gap-2 px-3 py-2 rounded-[10px] text-rose-300 hover:bg-rose-500/15 cursor-pointer"
                        >
                          <OctagonX className="w-3.5 h-3.5" />
                          <span>Force Stop</span>
                        </button>
                      )}
                      <button
                        type="button"
                        onClick={() => {
                          setShowMoreMenu(false);
                          handleDuplicateServer(selectedServer.id);
                        }}
                        className="flex items-center gap-2 px-3 py-2 rounded-[10px] text-white hover:bg-white/10 cursor-pointer"
                      >
                        <CopyPlus className="w-3.5 h-3.5 text-[#FFA048]" />
                        <span>Duplicate</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          setShowMoreMenu(false);
                          runStepByStepInstall(selectedServer);
                        }}
                        className="flex items-center gap-2 px-3 py-2 rounded-[10px] text-white hover:bg-white/10 cursor-pointer"
                      >
                        <CheckCircle2 className="w-3.5 h-3.5 text-emerald-400" />
                        <span>Verify Files</span>
                      </button>
                      <button
                        type="button"
                        onClick={() => {
                          setShowMoreMenu(false);
                          if (isTauri()) invoke("open_server_folder", { id: selectedServer.id });
                        }}
                        className="flex items-center gap-2 px-3 py-2 rounded-[10px] text-white hover:bg-white/10 cursor-pointer"
                      >
                        <FolderOpen className="w-3.5 h-3.5 text-blue-300" />
                        <span>Open Folder</span>
                      </button>
                    </div>
                  )}
                </div>
              </div>

              {/* Icon-first Sub-Tabs */}
              <div className="inline-flex flex-wrap items-center gap-1 p-1 rounded-2xl sm:rounded-full bg-[#0A0E18]/65 border border-white/[0.10] shadow-[inset_0_1px_0_rgba(255,255,255,0.08)]">
                {(
                  [
                    { id: "overview", label: "Overview", Icon: Activity },
                    { id: "console", label: "Console", Icon: Terminal },
                    { id: "players", label: "Players", Icon: Users },
                    { id: "worlds", label: "Worlds", Icon: Globe },
                    ...(activeCaps.supports_plugins || activeCaps.supports_mods
                      ? [{ id: "addons" as DetailTab, label: activeCaps.supports_plugins ? "Plugins" : "Mods", Icon: Puzzle }]
                      : []),
                    { id: "backups", label: "Backups", Icon: Archive },
                    { id: "settings", label: "Settings", Icon: Wrench },
                  ] as { id: DetailTab; label: string; Icon: typeof Activity }[]
                ).map(({ id, label, Icon }) => (
                  <button
                    key={id}
                    type="button"
                    onClick={() => setDetailTab(id)}
                    className={`h-8 px-3.5 !rounded-full text-xs font-bold flex items-center gap-1.5 transition-all cursor-pointer ${
                      detailTab === id ? "fugo-btn-primary" : "text-white/75 hover:text-white hover:bg-white/[0.08]"
                    }`}
                  >
                    <Icon className="w-3.5 h-3.5" />
                    <span>{label}</span>
                  </button>
                ))}
              </div>

              {/* OVERVIEW */}
              {detailTab === "overview" && (
                <div className="space-y-4">
                  {/* Live Metric Chips (only real measured numbers) */}
                  <div className="grid grid-cols-2 sm:grid-cols-4 gap-3">
                    <div className="fugo-panel p-3.5 flex items-center gap-3">
                      <Users className="w-4 h-4 text-emerald-400 shrink-0" />
                      <div>
                        <div className="text-[10px] uppercase text-white/55">Players</div>
                        <div className="text-sm font-bold text-white font-mono">
                          {activeStatus?.metrics?.player_count ?? 0}/{selectedServer.max_players}
                        </div>
                      </div>
                    </div>
                    <div className="fugo-panel p-3.5 flex items-center gap-3">
                      <HardDrive className="w-4 h-4 text-[#FFA048] shrink-0" />
                      <div>
                        <div className="text-[10px] uppercase text-white/55">Memory</div>
                        <div className="text-sm font-bold text-white font-mono">
                          {activeStatus?.running ? `${activeStatus.metrics?.memory_mb ?? 0} MB` : "Offline"}
                        </div>
                      </div>
                    </div>
                    <div className="fugo-panel p-3.5 flex items-center gap-3">
                      <Cpu className="w-4 h-4 text-blue-300 shrink-0" />
                      <div>
                        <div className="text-[10px] uppercase text-white/55">CPU</div>
                        <div className="text-sm font-bold text-white font-mono">
                          {activeStatus?.running ? `${activeStatus.metrics?.cpu_percent ?? 0}%` : "0%"}
                        </div>
                      </div>
                    </div>
                    <div className="fugo-panel p-3.5 flex items-center gap-3">
                      <Clock className="w-4 h-4 text-purple-300 shrink-0" />
                      <div>
                        <div className="text-[10px] uppercase text-white/55">
                          {activeStatus?.metrics?.tps != null ? "TPS" : "Uptime"}
                        </div>
                        <div className="text-sm font-bold text-white font-mono">
                          {activeStatus?.metrics?.tps != null
                            ? activeStatus.metrics.tps.toFixed(1)
                            : activeStatus?.running
                            ? formatUptime(activeStatus.metrics?.uptime_secs ?? 0)
                            : "—"}
                        </div>
                      </div>
                    </div>
                  </div>

                  {/* Share IP Card */}
                  <div className="fugo-panel p-5 flex flex-wrap items-center justify-between gap-4">
                    <div className="space-y-1.5">
                      <div className="text-[11px] font-bold uppercase tracking-wider text-white/55">Share IP</div>
                      {activeStatus?.running && currentServerIp ? (
                        <div className="space-y-1">
                          <div className="flex flex-wrap items-center gap-2.5">
                            <span className="font-mono text-xl sm:text-2xl font-bold text-white select-text">
                              {currentServerIp.addr}
                            </span>
                            <button
                              type="button"
                              onClick={() => copyText("host-ip", currentServerIp.addr)}
                              className="fugo-secondary-btn cursor-pointer"
                            >
                              {copiedKey === "host-ip" ? <Check className="w-3.5 h-3.5 text-emerald-400" /> : <Copy className="w-3.5 h-3.5" />}
                              <span>{copiedKey === "host-ip" ? "Copied" : "Copy IP"}</span>
                            </button>
                          </div>
                          <div className="text-[11px] flex items-center gap-2">
                            <span
                              className={`w-2 h-2 rounded-full ${
                                currentServerIp.label === "Public IP" ? "bg-emerald-400" : "bg-amber-400"
                              }`}
                            />
                            <span className={currentServerIp.label === "Public IP" ? "text-emerald-300 font-semibold" : "text-amber-300 font-semibold"}>
                              {currentServerIp.label === "Public IP"
                                ? `Public IP (${activeSharingMethod.label})`
                                : "Running (Not public IP)"}
                            </span>
                          </div>
                        </div>
                      ) : (
                        <div className="text-sm text-white/70">Start server to share</div>
                      )}
                    </div>

                    {activeStatus?.connectivity && (
                      <button
                        type="button"
                        onClick={() => setShowNetDetails((v) => !v)}
                        className="fugo-secondary-btn cursor-pointer"
                      >
                        <span
                          className={`w-2 h-2 rounded-full ${
                            activeSharingMethod.shareable ? "bg-emerald-400" : "bg-amber-400"
                          }`}
                        />
                        <Network className="w-3.5 h-3.5 text-[#FFA048]" />
                        <span>{activeSharingMethod.label}</span>
                      </button>
                    )}

                    {/* Share to Fugo Players */}
                    <div className="w-full pt-3 border-t border-white/10 space-y-2">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="text-[11px] font-bold uppercase tracking-wider text-white/55">
                          Share with Fugo Players
                        </span>
                        <button
                          type="button"
                          onClick={() =>
                            saveServerSharing(
                              selectedServer.id,
                              selectedServer.shared_players ?? [],
                              !selectedServer.share_all_fugo
                            )
                          }
                          className={`px-2.5 py-1 rounded-full text-[11px] font-semibold border transition-colors cursor-pointer ${
                            selectedServer.share_all_fugo
                              ? "bg-emerald-500/15 border-emerald-400/35 text-emerald-200"
                              : "bg-white/[0.04] border-white/12 text-white/70 hover:bg-white/[0.08]"
                          }`}
                        >
                          {selectedServer.share_all_fugo ? "Anyone on Fugo" : "Listed players only"}
                        </button>
                      </div>

                      <form
                        onSubmit={(e) => {
                          e.preventDefault();
                          const name = sharePlayerInput.trim();
                          if (!name) return;
                          const cur = selectedServer.shared_players ?? [];
                          if (!cur.some((p) => p.toLowerCase() === name.toLowerCase())) {
                            saveServerSharing(
                              selectedServer.id,
                              [...cur, name],
                              Boolean(selectedServer.share_all_fugo)
                            );
                          }
                          setSharePlayerInput("");
                        }}
                        className="flex items-center gap-2"
                      >
                        <input
                          type="text"
                          placeholder="Add Fugo player..."
                          value={sharePlayerInput}
                          onChange={(e) => setSharePlayerInput(e.target.value)}
                          className="fugo-input h-8 flex-1 px-3 text-xs select-text"
                        />
                        <button
                          type="submit"
                          disabled={!sharePlayerInput.trim()}
                          className="fugo-secondary-btn h-8 px-3 text-xs cursor-pointer"
                        >
                          <Plus className="w-3.5 h-3.5 text-[#FFA048]" />
                          <span>Add</span>
                        </button>
                      </form>

                      {(selectedServer.shared_players ?? []).length > 0 && (
                        <div className="flex flex-wrap items-center gap-1.5">
                          {(selectedServer.shared_players ?? []).map((player) => (
                            <span
                              key={player}
                              className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-white/[0.06] border border-white/12 text-xs text-white"
                            >
                              <span>{player}</span>
                              <button
                                type="button"
                                onClick={() =>
                                  saveServerSharing(
                                    selectedServer.id,
                                    (selectedServer.shared_players ?? []).filter((p) => p !== player),
                                    Boolean(selectedServer.share_all_fugo)
                                  )
                                }
                                aria-label={`Remove ${player}`}
                                className="text-white/50 hover:text-rose-300 cursor-pointer"
                              >
                                <X className="w-3 h-3" />
                              </button>
                            </span>
                          ))}
                        </div>
                      )}
                    </div>

                    {activeStatus?.pending_requests && activeStatus.pending_requests.length > 0 && (
                      <div className="w-full pt-3 border-t border-white/12 space-y-2">
                        <div className="text-xs font-bold text-[#FFA048] flex items-center gap-1.5">
                          <UserCheck className="w-3.5 h-3.5" />
                          <span>Join Requests</span>
                        </div>
                        {activeStatus.pending_requests.map((req) => (
                          <div key={req.request_id} className="flex items-center justify-between p-2.5 rounded-[12px] bg-white/[0.06] border border-white/12">
                            <span className="text-xs font-bold text-white">{req.username}</span>
                            <div className="flex items-center gap-2">
                              <button
                                type="button"
                                onClick={() => invoke("approve_server_join", { serverId: selectedServer.id, requestId: req.request_id, approved: false })}
                                className="px-2.5 py-1 rounded-[10px] text-[11px] font-semibold text-rose-200 bg-rose-500/20 cursor-pointer"
                              >
                                Decline
                              </button>
                              <button
                                type="button"
                                onClick={() => invoke("approve_server_join", { serverId: selectedServer.id, requestId: req.request_id, approved: true })}
                                className="px-2.5 py-1 rounded-[10px] text-[11px] font-bold text-white bg-emerald-600 cursor-pointer"
                              >
                                Allow
                              </button>
                            </div>
                          </div>
                        ))}
                      </div>
                    )}
                  </div>

                  {/* Progressive Disclosure: Select Tunneler or Original Methods */}
                  {(showNetDetails || (activeStatus?.connectivity && !activeStatus.connectivity.reachable_externally)) && (
                    <div className="fugo-panel p-4 space-y-3">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-xs font-bold text-white">Tunnelers</span>
                          {activeStatus?.tunneler && (
                            <span
                              className={`px-2 py-0.5 rounded-full text-[10px] font-semibold border ${
                                activeStatus.tunneler.public_addr
                                  ? "bg-emerald-500/15 border-emerald-400/35 text-emerald-200"
                                  : activeStatus.tunneler.running
                                  ? "bg-amber-500/15 border-amber-400/35 text-amber-200"
                                  : "bg-white/[0.06] border-white/15 text-white/70"
                              }`}
                            >
                              {activeStatus.tunneler.status}
                            </span>
                          )}
                        </div>
                        <div className="flex flex-wrap items-center gap-2">
                          {activeStatus?.tunneler?.public_addr && (
                            <button
                              type="button"
                              onClick={() => copyText("tun", activeStatus.tunneler!.public_addr!)}
                              className="fugo-secondary-btn font-mono text-[11px] cursor-pointer"
                            >
                              <Copy className="w-3.5 h-3.5" />
                              <span>{activeStatus.tunneler.public_addr}</span>
                            </button>
                          )}
                          {activeStatus?.tunneler?.running && (
                            <button
                              type="button"
                              onClick={() =>
                                invoke("stop_server_tunneler", { serverId: selectedServer.id }).catch((e) =>
                                  setActionError(String(e))
                                )
                              }
                              className="fugo-secondary-btn text-[11px] text-rose-200 cursor-pointer"
                            >
                              <Square className="w-3 h-3" />
                              <span>Stop</span>
                            </button>
                          )}
                          {activeStatus?.tunneler && !activeStatus.tunneler.running && (
                            <button
                              type="button"
                              onClick={() =>
                                invoke("start_server_tunneler", {
                                  serverId: selectedServer.id,
                                  tool: activeStatus.tunneler!.tool || "auto",
                                  customCmd: null,
                                }).catch((e) => setActionError(String(e)))
                              }
                              className="fugo-secondary-btn text-[11px] cursor-pointer"
                            >
                              <RotateCw className="w-3 h-3 text-[#FFA048]" />
                              <span>Retry</span>
                            </button>
                          )}
                        </div>
                      </div>

                      <div className="grid grid-cols-2 sm:grid-cols-3 gap-2">
                        {tunnelers
                          .filter((t) => t.id !== "tailscale")
                          .map((t) => {
                            const usable = t.available || Boolean(t.can_auto_install);
                            const isActive = activeStatus?.tunneler?.running && activeStatus.tunneler.tool === t.id;
                            const isDefault = netSettings.preferred_tunneler === t.id;
                            const shortName =
                              t.id === "pinggy"
                                ? "Pinggy"
                                : t.id === "bore"
                                ? "bore"
                                : t.id === "playit"
                                ? "playit.gg"
                                : t.id === "cloudflared"
                                ? "Cloudflare"
                                : t.label;
                            return (
                              <div key={t.id} className="flex items-center gap-1">
                                <button
                                  type="button"
                                  disabled={!activeStatus?.running || !usable}
                                  onClick={() =>
                                    invoke("start_server_tunneler", {
                                      serverId: selectedServer.id,
                                      tool: t.id,
                                      customCmd: null,
                                    })
                                      .then(() => invoke<TunnelerTool[]>("detect_tunnelers").then(setTunnelers))
                                      .catch((e) => setActionError(String(e)))
                                  }
                                  className={`flex-1 min-w-0 justify-between cursor-pointer ${
                                    isActive
                                      ? "fugo-btn-primary h-9 px-3 text-xs font-bold flex items-center"
                                      : "fugo-secondary-btn"
                                  }`}
                                >
                                  <span className="truncate">{shortName}</span>
                                  <span className="text-[10px] opacity-75 shrink-0">
                                    {isActive ? "Active" : t.available ? "Ready" : t.can_auto_install ? "Free" : "Missing"}
                                  </span>
                                </button>
                                <button
                                  type="button"
                                  onClick={() => toggleDefaultTunneler(t.id)}
                                  title={isDefault ? "Default tunneler (click to clear)" : `Set ${shortName} as default`}
                                  aria-label={`Set ${shortName} as default`}
                                  className={`h-9 w-9 shrink-0 rounded-[12px] border flex items-center justify-center transition-colors cursor-pointer ${
                                    isDefault
                                      ? "bg-[#E86A17]/20 border-[#FFA048]/50 text-[#FFA048]"
                                      : "bg-white/[0.04] hover:bg-white/[0.1] border-white/10 text-white/40 hover:text-white/80"
                                  }`}
                                >
                                  <Star className={`w-3.5 h-3.5 ${isDefault ? "fill-current" : ""}`} />
                                </button>
                              </div>
                            );
                          })}
                      </div>

                      {/* Original Direct / NAT Methods */}
                      {activeStatus?.connectivity?.checks && activeStatus.connectivity.checks.length > 0 && (
                        <div className="pt-2 border-t border-white/10 space-y-2">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <div className="flex flex-wrap items-center gap-2">
                              {activeStatus.connectivity.checks.map((chk) => (
                                <span
                                  key={chk.method}
                                  title={chk.detail}
                                  className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-white/[0.04] border border-white/10 text-[11px] text-white/85"
                                >
                                  <span
                                    className={`w-1.5 h-1.5 rounded-full ${
                                      chk.status === "ok"
                                        ? "bg-emerald-400"
                                        : chk.status === "failed"
                                        ? "bg-amber-400"
                                        : "bg-white/30"
                                    }`}
                                  />
                                  <span>{chk.method.replace(" Port Map", "").replace(" Traversal (STUN)", "")}</span>
                                </span>
                              ))}
                            </div>
                            <div className="flex items-center gap-2">
                              <button
                                type="button"
                                onClick={() => setShowNatGuide((v) => !v)}
                                className="fugo-secondary-btn text-[11px] h-7 px-2.5 cursor-pointer"
                              >
                                <ShieldCheck className="w-3 h-3 text-[#FFA048]" />
                                <span>{showNatGuide ? "Hide" : "NAT Setup"}</span>
                              </button>
                              <button
                                type="button"
                                disabled={!activeStatus?.running || recheckingNet}
                                onClick={() => {
                                  setRecheckingNet(true);
                                  invoke("recheck_server_connectivity", { serverId: selectedServer.id })
                                    .catch((e) => setActionError(String(e)))
                                    .finally(() => setRecheckingNet(false));
                                }}
                                className="fugo-secondary-btn text-[11px] h-7 px-2.5 cursor-pointer"
                              >
                                <RefreshCw className={`w-3 h-3 text-[#FFA048] ${recheckingNet ? "animate-spin" : ""}`} />
                                <span>Recheck</span>
                              </button>
                            </div>
                          </div>

                          {showNatGuide && (
                            <ol className="text-[11px] text-white/75 space-y-1 list-decimal list-inside px-1">
                              <li>Open router (`192.168.1.1`) and enable <span className="text-white font-semibold">UPnP</span> or <span className="text-white font-semibold">NAT-PMP</span>.</li>
                              <li>Allow TCP port <span className="font-mono text-white">{selectedServer.port}</span> in your firewall.</li>
                              <li>Click <span className="text-white font-semibold">Recheck</span>.</li>
                            </ol>
                          )}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              )}

              {/* CONSOLE */}
              {detailTab === "console" && (
                <div className="fugo-panel p-4 space-y-3">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-bold text-white">Live Console</span>
                    <button type="button" onClick={loadLogTail} className="fugo-secondary-btn !h-7 !px-2.5 text-[11px] cursor-pointer">
                      <RefreshCw className="w-3 h-3" />
                      <span>Load Log</span>
                    </button>
                  </div>
                  <div className="h-[340px] p-3.5 rounded-[14px] bg-black/65 border border-white/12 font-mono text-[11px] overflow-y-auto space-y-1 select-text">
                    {(logsByServer[selectedServer.id] ?? []).map((entry, idx) => (
                      <p
                        key={idx}
                        className={
                          entry.level === "error"
                            ? "text-rose-300"
                            : entry.level === "warn"
                            ? "text-amber-200"
                            : "text-emerald-300"
                        }
                      >
                        <span className="text-white/40">[{entry.timestamp}] </span>
                        {entry.text}
                      </p>
                    ))}
                    <div ref={logEndRef} />
                  </div>

                  <form onSubmit={handleSendConsole} className="flex items-center gap-2">
                    <input
                      type="text"
                      value={consoleInput}
                      onChange={(e) => setConsoleInput(e.target.value)}
                      onKeyDown={handleConsoleKeyDown}
                      disabled={!activeStatus?.running}
                      placeholder={activeStatus?.running ? "Command..." : "Offline"}
                      className="fugo-input flex-1 h-9 px-3 font-mono text-xs select-text"
                    />
                    <button
                      type="submit"
                      disabled={!activeStatus?.running || !consoleInput.trim()}
                      className="fugo-btn-primary h-9 px-4 text-xs font-bold flex items-center gap-1.5 cursor-pointer"
                    >
                      <Send className="w-3.5 h-3.5" />
                    </button>
                  </form>
                </div>
              )}

              {/* PLAYERS */}
              {detailTab === "players" && (
                <PlayersPanel
                  server={selectedServer}
                  isRunning={Boolean(activeStatus?.running)}
                  onNotify={notify}
                  onError={setActionError}
                />
              )}

              {/* WORLDS */}
              {detailTab === "worlds" && (
                <WorldsPanel
                  server={selectedServer}
                  isRunning={Boolean(activeStatus?.running)}
                  onStopServer={async () => {
                    await invoke("stop_server", { serverId: selectedServer.id });
                  }}
                  onNotify={notify}
                  onError={setActionError}
                />
              )}

              {/* PLUGINS / MODS */}
              {detailTab === "addons" && (
                <AddonsPanel
                  server={selectedServer}
                  caps={activeCaps}
                  onNotify={notify}
                  onError={setActionError}
                />
              )}

              {/* BACKUPS */}
              {detailTab === "backups" && (
                <BackupsPanel
                  server={selectedServer}
                  isRunning={Boolean(activeStatus?.running)}
                  onNotify={notify}
                  onError={setActionError}
                />
              )}

              {/* SETTINGS */}
              {detailTab === "settings" && editDraft && (
                <ServerSettingsPanel
                  draft={editDraft}
                  caps={activeCaps}
                  isRunning={Boolean(activeStatus?.running)}
                  onChange={setEditDraft}
                  onSave={handleSaveDraft}
                  onDelete={() => handleDeleteServer(editDraft.id)}
                  onUpdatedServer={(srv) => {
                    setServers((prev) => prev.map((s) => (s.id === srv.id ? srv : s)));
                    setEditDraft(srv);
                  }}
                  onNotify={notify}
                  onError={setActionError}
                />
              )}
            </section>
          )}
        </div>
      )}
    </div>
  );
}
