import React, { Suspense, lazy, useState, useEffect, useRef } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Puzzle,
  Minus,
  Square,
  X,
  Check,
  Plus,
  FolderOpen,
  Search,
  Download,
  Zap,
  Cpu,
  RefreshCw,
  HardDrive,
  Play,
  Settings as SettingsIcon,
  Terminal,
  MoreVertical,
  Pencil,
  Trash2,
  Image as ImageIcon,
  FolderDown,
  Layers
} from "lucide-react";
import ArtworkBackground from "./components/ArtworkBackground";
import { Prefs, applyCursorPack, backgroundSrc, loadPrefs, savePrefs, urlToDataUrl } from "./customize";
import FloatingDock from "./components/FloatingDock";
import HomeHero from "./components/HomeHero";
import LoaderPicker, { LoaderName } from "./components/LoaderPicker";
import GameVersionPicker from "./components/GameVersionPicker";
import Dropdown from "./components/Dropdown";
import type { Account, Instance } from "./model";
import AccountSwitcher from "./components/AccountSwitcher";
import Welcome from "./components/Welcome";
import MicrosoftSignIn from "./components/MicrosoftSignIn";
import ToggleSwitch from "./components/ToggleSwitch";

const CustomizeTab = lazy(() => import("./components/CustomizeTab"));
const InstanceDashboard = lazy(() => import("./components/InstanceDashboard"));
const ServersTab = lazy(() => import("./components/ServersTab"));


interface LauncherSettings {
  default_ram_mb: number;
  discrete_gpu: boolean;
  horizon_resources_path: string;
  horizon_binary_path: string;
  custom_java_path: string | null;
  jvm_args: string;
  window_width: number;
  window_height: number;
  performance_mode: boolean;
  after_launch: "close" | "minimize" | "background";
  horizon_auto_update: boolean;
  theme: string;
}

interface ModHit {
  project_id: string;
  title: string;
  description: string;
  categories: string[];
  client_side: string;
  server_side: string;
  downloads: number;
  icon_url: string | null;
  author: string;
  slug: string;
}

interface InstalledMod {
  filename: string;
  name: string;
  enabled: boolean;
  size_bytes: number;
}

const PRESET_COVERS = [
  { name: "Misty Mountains", file: "mountains_misty.png" },
  { name: "Sunset Peaks", file: "mountains_sunset.png" },
  { name: "Night Sky Aurora", file: "night_sky_aurora.png" },
  { name: "Dark Obsidian", file: "dark_obsidian_mesh.png" },
  { name: "Default Cover 1", file: "instance_default_cover_1.png" },
  { name: "Default Cover 2", file: "instance_default_cover_2.png" },
  { name: "Default Cover 3", file: "instance_default_cover_3.png" },
  { name: "Default Cover 4", file: "instance_default_cover_4.png" },
];

function getCoverSrc(banner: string | null | undefined): string {
  if (!banner) return "/assets/backgrounds/1.png";
  if (banner.startsWith("http://") || banner.startsWith("https://") || banner.startsWith("/")) return banner;
  return `/assets/${banner}`;
}

/// The instance with the latest `last_played` ("YYYY-MM-DD HH:MM", so text order is time order).
/// Instances never played have no time and are passed over.
function mostRecentlyPlayed(list: Instance[]): Instance | undefined {
  return list.reduce<Instance | undefined>((best, inst) => {
    if (!inst.last_played) return best;
    if (!best || inst.last_played > (best.last_played ?? "")) return inst;
    return best;
  }, undefined);
}

export default function App() {
  const [activeTab, setActiveTab] = useState<"home" | "instances" | "mods" | "customize" | "settings" | "servers">("home");
  const [serversVisited, setServersVisited] = useState(false);
  useEffect(() => {
    if (activeTab === "servers") setServersVisited(true);
  }, [activeTab]);
  const [prefs, setPrefs] = useState<Prefs>(loadPrefs);
  useEffect(() => {
    savePrefs(prefs);
    applyCursorPack(prefs.cursorPack);
  }, [prefs]);

  const [instances, setInstances] = useState<Instance[]>([
    {
      id: "fabulously-optimized",
      name: "Fabulously Optimized",
      edition: "rust",
      game_version: "26.3",
      loader: "horizon-rust",
      game_dir: "~/.local/share/fugo-launcher/instances/fabulously-optimized",
      banner: "backgrounds/1.png",
      icon: "minecraft_icon.png",
      memory_min_mb: 2048,
      memory_max_mb: 4096,
      java_args: "-XX:+UseG1GC",
      created_at: "2026-11-08",
      last_played: "Just now"
    },
    {
      id: "vanilla-minecraft",
      name: "Vanilla Minecraft",
      edition: "java",
      game_version: "1.21.1",
      loader: "vanilla",
      game_dir: "~/.local/share/fugo-launcher/instances/vanilla-minecraft",
      banner: "backgrounds/1.png",
      icon: "minecraft_icon.png",
      memory_min_mb: 2048,
      memory_max_mb: 4096,
      java_args: "-Xmx4G -XX:+UseG1GC",
      created_at: "2026-11-08",
      last_played: null
    }
  ]);

  const [selectedInstanceId, setSelectedInstanceId] = useState<string>("fabulously-optimized");
  const [instancesLoaded, setInstancesLoaded] = useState(!isTauri());
  const [runningInstances, setRunningInstances] = useState<string[]>([]);
  const [instanceLogs, setInstanceLogs] = useState<Record<string, { timestamp: string; level: string; text: string }[]>>({});
  const pendingAfterLaunchRef = useRef<string | null>(null);
  const afterLaunchSettingRef = useRef<string>("close");
  // No placeholder account: an empty list is what shows the welcome. `accountsLoaded` keeps that
  // screen from flashing before the saved accounts arrive (outside Tauri there is nothing to load).
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [accountsLoaded, setAccountsLoaded] = useState(!isTauri());

  const [settings, setSettings] = useState<LauncherSettings>({
    default_ram_mb: 4096,
    discrete_gpu: true,
    horizon_resources_path: ".local/horizon-client/26.3",
    horizon_binary_path: "target/fast/horizon-client",
    custom_java_path: null,
    jvm_args: "-XX:+UseG1GC -XX:+UnlockExperimentalVMOptions -Dsun.stdout.encoding=UTF-8",
    window_width: 854,
    window_height: 480,
    performance_mode: false,
    after_launch: "close",
    horizon_auto_update: true,
    theme: "obsidian"
  });
  // Performance mode, or a machine too weak for blur: the page drops blur and transitions.
  useEffect(() => {
    const weak = navigator.hardwareConcurrency <= 2 || ((navigator as any).deviceMemory ?? 8) < 2.5;
    document.documentElement.classList.toggle("perf-mode", settings.performance_mode || weak);
  }, [settings.performance_mode]);

  // Modrinth search state
  const [modQuery, setModQuery] = useState("");
  const [modType, setModType] = useState<"mod" | "modpack" | "resourcepack" | "shader">("mod");
  const [modSort, setModSort] = useState<"follows" | "relevance" | "downloads" | "newest" | "updated">("follows");
  const [modResults, setModResults] = useState<ModHit[]>([]);
  const [modLoading, setModLoading] = useState(false);
  const [installedMods, setInstalledMods] = useState<InstalledMod[]>([]);
  const [installingModId, setInstallingModId] = useState<string | null>(null);

  // Server copy state

  // New instance modal state
  const [showCreateModal, setShowCreateModal] = useState(false);
  const [newInstanceName, setNewInstanceName] = useState("");
  const [newInstanceEdition, setNewInstanceEdition] = useState<"rust" | "java">("rust");
  const [newInstanceLoader, setNewInstanceLoader] = useState<LoaderName>("vanilla");
  const [newInstanceLoaderVersion, setNewInstanceLoaderVersion] = useState<string | null>(null);
  const [newInstanceVersion, setNewInstanceVersion] = useState("26.3");
  const [newInstanceCover, setNewInstanceCover] = useState("mountains_misty.png");
  const [newInstanceRam, setNewInstanceRam] = useState(4096);

  // Import modals state
  const [showImportDirModal, setShowImportDirModal] = useState(false);
  const [importDirPath, setImportDirPath] = useState("");
  const [showImportZipModal, setShowImportZipModal] = useState(false);
  const [importZipPath, setImportZipPath] = useState("");
  const [isImporting, setIsImporting] = useState(false);
  const [importEdition, setImportEdition] = useState<"auto" | "rust" | "java">("auto");

  // Instance management & modal state
  const [dashboardInstance, setDashboardInstance] = useState<Instance | null>(null);
  const [editingInstance, setEditingInstance] = useState<Instance | null>(null);
  const [deletingInstanceId, setDeletingInstanceId] = useState<string | null>(null);
  const [contextMenuInstanceId, setContextMenuInstanceId] = useState<string | null>(null);
  const [showLogsInstance, setShowLogsInstance] = useState<Instance | null>(null);

  // Horizon compiler status
  const [buildStatus, setBuildStatus] = useState<string | null>(null);

  // Install/download progress for the selected launch, shown under Home.
  const [download, setDownload] = useState<{ stage: string; done: number; total: number } | null>(null);

  // The background Horizon Nightly check (`horizon-update` from the backend), shown in Settings.
  const [horizonUpdate, setHorizonUpdate] = useState<{ stage: string; version?: string; message?: string } | null>(null);
  // Settings are saved only once they have loaded and actually changed by the user,
  // so initial load never writes defaults or triggers a redundant disk write.
  const settingsLoaded = useRef(false);
  const skipNextSettingsSave = useRef(false);
  useEffect(() => {
    afterLaunchSettingRef.current = settings.after_launch;
    if (!settingsLoaded.current || !isTauri()) return;
    if (skipNextSettingsSave.current) {
      skipNextSettingsSave.current = false;
      return;
    }
    invoke("save_settings", { settings }).catch(console.error);
  }, [settings]);
  const [isBuildingHorizon, setIsBuildingHorizon] = useState(false);

  const selectedInstance = instances.find((i) => i.id === selectedInstanceId) || instances[0];
  const currentDashboardInstance = dashboardInstance
    ? instances.find((i) => i.id === dashboardInstance.id) || dashboardInstance
    : null;
  const activeAccount = accounts.find((a) => a.is_active) || accounts[0];
  const isSelectedRunning = runningInstances.includes(selectedInstance?.id || "");

  useEffect(() => {
    if (isTauri()) {
      invoke<Instance[]>("get_instances").then((res) => {
        if (res && res.length > 0) {
          setInstances(res);
          // Start on the instance played most recently; with none played yet, the first one.
          setSelectedInstanceId(mostRecentlyPlayed(res)?.id ?? res[0].id);
        }
      }).catch(console.error).finally(() => setInstancesLoaded(true));

      invoke<Account[]>("get_accounts").then(async (res) => {
        setAccountsLoaded(true);
        if (!res || res.length === 0) return;
        setAccounts(res);
        // Accounts saved before capes kept their image: fill in the active account's preset cape.
        const active = res.find((a) => a.is_active);
        if (active?.cape_preset && !active.cape_data) {
          try {
            const data = await urlToDataUrl(`/capes/${active.cape_preset}.png`);
            await invoke("set_active_cape", { cape: active.cape_preset, capeData: data });
            setAccounts((prev) => prev.map((a) => (a.is_active ? { ...a, cape_data: data } : a)));
          } catch (err) {
            console.error(err);
          }
        }
      }).catch((err) => {
        console.error(err);
        setAccountsLoaded(true);
      });

      invoke<LauncherSettings>("get_settings")
        .then((loaded) => {
          settingsLoaded.current = true;
          skipNextSettingsSave.current = true;
          setSettings(loaded);
        })
        .catch(console.error);
      invoke<string[]>("get_running_instances").then(setRunningInstances).catch(console.error);

      const unlistenStarted = listen<string>("instance-started", (event) => {
        const id = event.payload;
        setRunningInstances((prev) => (prev.includes(id) ? prev : [...prev, id]));
        if (pendingAfterLaunchRef.current === id) {
          pendingAfterLaunchRef.current = null;
          if (afterLaunchSettingRef.current === "close") invoke("window_close").catch(() => {});
          if (afterLaunchSettingRef.current === "minimize") invoke("window_minimize").catch(() => {});
        }
      });

      const unlistenExit = listen<string>("instance-stopped", (event) => {
        if (pendingAfterLaunchRef.current === event.payload) {
          pendingAfterLaunchRef.current = null;
        }
        setRunningInstances((prev) => prev.filter((id) => id !== event.payload));
        setDownload(null);
      });

      const unlistenLog = listen<{ instance_id: string; text: string; level: string; timestamp: string }>(
        "instance-log",
        (event) => {
          const entry = event.payload;
          setInstanceLogs((prev) => {
            const list = prev[entry.instance_id] ?? [];
            const next = list.length >= 300 ? list.slice(-299) : list;
            return {
              ...prev,
              [entry.instance_id]: [...next, { timestamp: entry.timestamp, level: entry.level, text: entry.text }],
            };
          });
        }
      );

      const unlistenDownload = listen<{ stage: string; done: number; total: number }>("install-progress", (event) => {
        setDownload(event.payload.stage === "Ready" ? null : event.payload);
      });

      const unlistenBuild = listen<string>("build-status", (event) => {
        setBuildStatus(event.payload);
        if (event.payload === "BUILD_COMPLETE" || event.payload === "BUILD_FAILED") {
          setIsBuildingHorizon(false);
        }
      });

      const unlistenHorizonUpdate = listen<{ stage: string; version?: string; message?: string }>("horizon-update", (event) => {
        setHorizonUpdate(event.payload);
      });

      return () => {
        unlistenStarted.then((f) => f());
        unlistenExit.then((f) => f());
        unlistenLog.then((f) => f());
        unlistenDownload.then((f) => f());
        unlistenBuild.then((f) => f());
        unlistenHorizonUpdate.then((f) => f());
      };
    }
  }, []);

  useEffect(() => {
    if (isTauri() && instancesLoaded && activeTab === "mods" && selectedInstance) {
      invoke<InstalledMod[]>("list_instance_mods", { instanceId: selectedInstance.id })
        .then(setInstalledMods)
        .catch(() => setInstalledMods([]));
    }
  }, [selectedInstanceId, instancesLoaded, activeTab]);

  const handleLaunch = async () => {
    if (!selectedInstance) return;
    if (isSelectedRunning) {
      if (isTauri()) {
        try {
          await invoke("kill_instance", { instanceId: selectedInstance.id });
          setRunningInstances((prev) => prev.filter((id) => id !== selectedInstance.id));
        } catch (e: any) {
          alert(e);
        }
      } else {
        setRunningInstances([]);
      }
    } else {
      if (isTauri()) {
        try {
          await invoke("launch_instance", { instanceId: selectedInstance.id });
          setRunningInstances((prev) => [...prev, selectedInstance.id]);
        } catch (e: any) {
          alert(`Launch failed: ${e}`);
        }
      } else {
        setRunningInstances([selectedInstance.id]);
      }
    }
  };


  const handleModSearch = async (e?: React.FormEvent) => {
    if (e) e.preventDefault();
    setModLoading(true);
    if (isTauri()) {
      try {
        const res: any = await invoke("search_modrinth", {
          query: modQuery,
          loader: selectedInstance?.loader || undefined,
          gameVersion: selectedInstance?.game_version || undefined,
          limit: 24,
          projectType: modType,
          sort: modSort
        });
        setModResults(res.hits || []);
      } catch (err: any) {
        alert(err);
      } finally {
        setModLoading(false);
      }
    } else {
      setTimeout(() => {
        setModResults([
          {
            project_id: "sodium",
            title: "Sodium",
            description: "Modern rendering engine and client-side optimization mod for Minecraft.",
            categories: ["optimization"],
            client_side: "required",
            server_side: "unsupported",
            downloads: 48920102,
            icon_url: "https://cdn.modrinth.com/data/AANobbMI/icon.png",
            author: "jellysquid3",
            slug: "sodium"
          },
          {
            project_id: "iris",
            title: "Iris Shaders",
            description: "A modern shaders mod for Minecraft compatible with existing shaders.",
            categories: ["optimization", "shaders"],
            client_side: "required",
            server_side: "unsupported",
            downloads: 35129032,
            icon_url: "https://cdn.modrinth.com/data/YL57xq9U/icon.png",
            author: "coderbot",
            slug: "iris"
          }
        ]);
        setModLoading(false);
      }, 500);
    }
  };

  // The recommended list loads only when the Mods tab is open (avoids wasted network calls at startup).
  useEffect(() => {
    if (!isTauri() || !instancesLoaded || activeTab !== "mods") return;
    handleModSearch();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeTab, instancesLoaded, modType, modSort, selectedInstance?.id]);

  const handleInstallMod = async (mod: ModHit) => {
    if (modType !== "modpack" && !selectedInstance) return;
    setInstallingModId(mod.project_id);
    if (isTauri()) {
      try {
        if (modType === "modpack") {
          const created: Instance = await invoke("install_modrinth_modpack", {
            projectId: mod.project_id,
            versionId: null
          });
          setInstances((prev) => [...prev, created]);
          setSelectedInstanceId(created.id);
        } else {
          await invoke<InstalledMod>("download_modrinth_mod", {
            instanceId: selectedInstance!.id,
            projectId: mod.project_id,
            versionId: null
          });
          if (modType === "mod") {
            const mods = await invoke<InstalledMod[]>("list_instance_mods", { instanceId: selectedInstance!.id });
            setInstalledMods(mods);
          }
        }
      } catch (err: any) {
        alert(`Failed to install ${mod.title}: ${err}`);
      } finally {
        setInstallingModId(null);
      }
    } else {
      setTimeout(() => {
        setInstalledMods((prev) => [
          ...prev,
          { filename: `${mod.slug}.jar`, name: mod.title, enabled: true, size_bytes: 1250000 }
        ]);
        setInstallingModId(null);
      }, 700);
    }
  };

  const handleImportDir = async () => {
    if (!isTauri()) {
      setShowImportDirModal(true);
      return;
    }
    try {
      setIsImporting(true);
      const picked: string | null = await invoke("pick_directory");
      if (picked) {
        const edition = importEdition === "auto" ? null : importEdition;
        const imported: Instance = await invoke("import_instance_directory", { sourcePath: picked, edition });
        setInstances((prev) => {
          const filtered = prev.filter((i) => i.id !== imported.id);
          return [...filtered, imported];
        });
        setSelectedInstanceId(imported.id);
        alert(`Successfully imported instance "${imported.name}" (${imported.edition === "rust" ? "Horizon Rust" : "Java"}) into ~/.minecraft/death-client/instances!`);
      } else {
        setShowImportDirModal(true);
      }
    } catch (err: any) {
      alert(`Import directory failed: ${err?.message || err}`);
      setShowImportDirModal(true);
    } finally {
      setIsImporting(false);
    }
  };

  const handleManualImportDir = async () => {
    if (!importDirPath.trim()) return;
    try {
      setIsImporting(true);
      if (isTauri()) {
        const edition = importEdition === "auto" ? null : importEdition;
        const imported: Instance = await invoke("import_instance_directory", { sourcePath: importDirPath.trim(), edition });
        setInstances((prev) => {
          const filtered = prev.filter((i) => i.id !== imported.id);
          return [...filtered, imported];
        });
        setSelectedInstanceId(imported.id);
        setShowImportDirModal(false);
        setImportDirPath("");
        alert(`Successfully imported instance "${imported.name}" (${imported.edition === "rust" ? "Horizon Rust" : "Java"}) into ~/.minecraft/death-client/instances!`);
      }
    } catch (err: any) {
      alert(`Import directory failed: ${err?.message || err}`);
    } finally {
      setIsImporting(false);
    }
  };

  const handleImportZip = async () => {
    if (!isTauri()) {
      setShowImportZipModal(true);
      return;
    }
    try {
      setIsImporting(true);
      const picked: string | null = await invoke("pick_zip_file");
      if (picked) {
        const edition = importEdition === "auto" ? null : importEdition;
        const imported: Instance = await invoke("import_instance_zip", { zipPath: picked, edition });
        setInstances((prev) => {
          const filtered = prev.filter((i) => i.id !== imported.id);
          return [...filtered, imported];
        });
        setSelectedInstanceId(imported.id);
        alert(`Successfully imported instance "${imported.name}" (${imported.edition === "rust" ? "Horizon Rust" : "Java"}) from zip!`);
      } else {
        setShowImportZipModal(true);
      }
    } catch (err: any) {
      alert(`Import zip failed: ${err?.message || err}`);
      setShowImportZipModal(true);
    } finally {
      setIsImporting(false);
    }
  };

  const handleManualImportZip = async () => {
    if (!importZipPath.trim()) return;
    try {
      setIsImporting(true);
      if (isTauri()) {
        const edition = importEdition === "auto" ? null : importEdition;
        const imported: Instance = await invoke("import_instance_zip", { zipPath: importZipPath.trim(), edition });
        setInstances((prev) => {
          const filtered = prev.filter((i) => i.id !== imported.id);
          return [...filtered, imported];
        });
        setSelectedInstanceId(imported.id);
        setShowImportZipModal(false);
        setImportZipPath("");
        alert(`Successfully imported instance "${imported.name}" (${imported.edition === "rust" ? "Horizon Rust" : "Java"})!`);
      }
    } catch (err: any) {
      alert(`Import zip failed: ${err?.message || err}`);
    } finally {
      setIsImporting(false);
    }
  };

  const handleCreateInstance = async () => {
    if (!newInstanceName.trim()) return;
    const req = {
      name: newInstanceName.trim(),
      edition: newInstanceEdition,
      game_version: newInstanceVersion,
      loader: newInstanceEdition === "rust" ? "horizon-rust" : newInstanceLoader,
      banner: newInstanceCover
    };

    if (isTauri()) {
      try {
        let created: Instance = await invoke("create_instance", { req });
        const needsLoaderVersion = Boolean(newInstanceLoaderVersion && created.loader !== "vanilla");
        const needsRam = newInstanceRam !== 4096;
        if (needsLoaderVersion || needsRam) {
          created = {
            ...created,
            loader_version: needsLoaderVersion ? newInstanceLoaderVersion : created.loader_version,
            memory_max_mb: needsRam ? newInstanceRam : created.memory_max_mb,
          };
          await invoke("update_instance", { instance: created }).catch(console.error);
        }
        setInstances((prev) => [...prev, created]);
        setSelectedInstanceId(created.id);
        setShowCreateModal(false);
        setNewInstanceName("");
      } catch (err: any) {
        alert(err);
      }
    } else {
      const mock: Instance = {
        id: `inst-${Date.now()}`,
        name: newInstanceName.trim(),
        edition: newInstanceEdition,
        game_version: newInstanceVersion,
        loader: newInstanceEdition === "rust" ? "horizon-rust" : newInstanceLoader,
        game_dir: `instances/${newInstanceName.trim().toLowerCase().replace(/\s+/g, "-")}`,
        banner: newInstanceCover,
        icon: "minecraft_icon.png",
        memory_min_mb: 2048,
        memory_max_mb: newInstanceRam,
        java_args: "-Xmx4G -XX:+UseG1GC",
        created_at: "2026-11-09",
        last_played: null
      };
      setInstances((prev) => [...prev, mock]);
      setSelectedInstanceId(mock.id);
      setShowCreateModal(false);
      setNewInstanceName("");
    }
  };

  const handleSaveEdit = async () => {
    if (!editingInstance) return;
    if (isTauri()) {
      try {
        await invoke("update_instance", { instance: editingInstance });
        setInstances((prev) => prev.map((i) => (i.id === editingInstance.id ? editingInstance : i)));
        setEditingInstance(null);
      } catch (err: any) {
        alert(`Failed to save: ${err}`);
      }
    } else {
      setInstances((prev) => prev.map((i) => (i.id === editingInstance.id ? editingInstance : i)));
      setEditingInstance(null);
    }
  };

  const handleDeleteInstance = async (id: string) => {
    if (isTauri()) {
      try {
        await invoke("delete_instance", { id });
        setInstances((prev) => prev.filter((i) => i.id !== id));
        if (selectedInstanceId === id) {
          const remaining = instances.filter((i) => i.id !== id);
          if (remaining.length > 0) setSelectedInstanceId(remaining[0].id);
        }
      } catch (e: any) {
        alert(`Delete failed: ${e}`);
      }
    } else {
      setInstances((prev) => prev.filter((i) => i.id !== id));
      if (selectedInstanceId === id) {
        const remaining = instances.filter((i) => i.id !== id);
        if (remaining.length > 0) setSelectedInstanceId(remaining[0].id);
      }
    }
    setDeletingInstanceId(null);
    setContextMenuInstanceId(null);
  };

  const handleLaunchInstance = async (inst: Instance) => {
    setSelectedInstanceId(inst.id);
    const isRunning = runningInstances.includes(inst.id);
    if (isRunning) {
      if (isTauri()) {
        try {
          await invoke("kill_instance", { instanceId: inst.id });
          setRunningInstances((prev) => prev.filter((id) => id !== inst.id));
        } catch (e: any) {
          alert(e);
        }
      } else {
        setRunningInstances((prev) => prev.filter((id) => id !== inst.id));
      }
    } else {
      if (isTauri()) {
        try {
          pendingAfterLaunchRef.current = inst.id;
          await invoke("launch_instance", { instanceId: inst.id });
          setRunningInstances((prev) => (prev.includes(inst.id) ? prev : [...prev, inst.id]));
        } catch (e: any) {
          pendingAfterLaunchRef.current = null;
          alert(`Launch failed: ${e}`);
        }
      } else {
        setRunningInstances((prev) => [...prev, inst.id]);
      }
    }
  };

  const handleBuildHorizon = async () => {
    setIsBuildingHorizon(true);
    setBuildStatus("Initializing cargo compiler worker...");
    if (isTauri()) {
      try {
        await invoke("build_horizon");
      } catch (e: any) {
        alert(e);
        setIsBuildingHorizon(false);
      }
    } else {
      setTimeout(() => {
        setBuildStatus("BUILD_COMPLETE");
        setIsBuildingHorizon(false);
      }, 2000);
    }
  };

  const switchAccount = async (id: string) => {
    setAccounts((prev) => prev.map((a) => ({ ...a, is_active: a.id === id })));
    setShowAccounts(false);
    if (isTauri()) {
      try {
        await invoke("set_active_account", { id });
      } catch (e: any) {
        alert(e);
      }
    }
  };

  const addAccount = async (username: string) => {
    if (isTauri()) {
      try {
        const created = await invoke<Account>("create_offline_account", { username, skin: null, cape: null });
        setAccounts((prev) => [...prev.map((a) => ({ ...a, is_active: false })), created]);
      } catch (e: any) {
        alert(e);
      }
    } else {
      setAccounts((prev) => [
        ...prev.map((a) => ({ ...a, is_active: false })),
        { id: `user-${Date.now()}`, username, uuid: `offline-${username}`, is_offline: true, skin_preset: null, cape_preset: null, is_active: true },
      ]);
    }
  };

  // Removes an account from the saved list. If it was the active one, the first remaining account
  // takes over (as the backend does). Removing the last one brings the welcome back.
  const removeAccount = async (id: string) => {
    if (isTauri()) {
      try {
        await invoke("delete_account", { id });
      } catch (e: any) {
        alert(e);
        return;
      }
    }
    setAccounts((prev) => {
      const rest = prev.filter((a) => a.id !== id);
      if (rest.length > 0 && !rest.some((a) => a.is_active)) rest[0] = { ...rest[0], is_active: true };
      return rest;
    });
    setShowAccounts(false);
  };

  // The welcome's first account: unlike the profile menu's, errors reach the screen (they throw).
  const createFirstAccount = async (username: string, skin: string, skinUrl?: string | null, slim?: boolean) => {
    if (isTauri()) {
      const created = await invoke<Account>("create_offline_account", { username, skin, cape: null });
      let finalAccount = created;
      if (skinUrl) {
        await invoke("set_active_skin", { skinUrl, preset: skin, slim: Boolean(slim) });
        finalAccount = { ...created, skin_url: skinUrl, skin_slim: Boolean(slim) };
      }
      setAccounts((prev) => [...prev.map((a) => ({ ...a, is_active: false })), finalAccount]);
      return;
    }
    setAccounts((prev) => [
      ...prev.map((a) => ({ ...a, is_active: false })),
      {
        id: `user-${Date.now()}`,
        username,
        uuid: `offline-${username}`,
        is_offline: true,
        skin_preset: skin,
        cape_preset: null,
        skin_url: skinUrl ?? null,
        skin_slim: Boolean(slim),
        is_active: true,
      },
    ]);
  };

  const handleMinimize = () => isTauri() && invoke("window_minimize");
  const handleMaximize = () => isTauri() && invoke("window_maximize");
  const handleClose = () => isTauri() && invoke("window_close");

  const capes = ["2011", "2012", "2013", "2015", "2016", "crafter", "migrator"];
  const skins = ["Steve", "Alex", "Efe", "Noor", "Sunny", "Ari", "Kai", "Makena", "Zuri"];

  const [showAccounts, setShowAccounts] = useState(false);

  const [microsoftOpen, setMicrosoftOpen] = useState(false);
  // The Microsoft sign-in dialog, shown over whichever screen opened it. A finished sign-in saves
  // the account on the backend; here it joins the list the same way (as the backend does it).
  const signedInMicrosoft = (account: Account) => {
    setAccounts((prev) => [
      ...prev.filter((a) => a.is_offline || a.uuid !== account.uuid).map((a) => ({ ...a, is_active: false })),
      { ...account, is_active: true },
    ]);
    setMicrosoftOpen(false);
    setShowAccounts(false);
  };
  const microsoftDialog = microsoftOpen ? (
    <MicrosoftSignIn onSignedIn={signedInMicrosoft} onClose={() => setMicrosoftOpen(false)} />
  ) : null;

  // First launch, or every account deleted: the welcome replaces the launcher until there is one.
  // Nothing below this line may call a hook, since this returns early.
  if (accountsLoaded && accounts.length === 0) {
    return (
      <>
        <Welcome
          onCreate={createFirstAccount}
          onMicrosoft={() => setMicrosoftOpen(true)}
          onMinimize={handleMinimize}
          onClose={handleClose}
        />
        {microsoftDialog}
      </>
    );
  }
  if (!accountsLoaded) {
    return <div className="fixed inset-0 bg-[#07080D]" />;
  }

  return (
    <div className="relative h-screen w-screen overflow-hidden bg-[#07080D] text-[#F3F4F6] select-none">
      {/* Fixed original atmospheric Fugo misty mountain background */}
      <ArtworkBackground src={backgroundSrc(prefs)} mode={activeTab === "home" ? "home" : "pages"} />
      {microsoftDialog}

      {/* Floating chrome: brand, section dock, profile and window controls */}
      <header
        data-tauri-drag-region
        className="absolute inset-x-0 top-0 z-30 grid grid-cols-[1fr_auto_1fr] items-center gap-4 px-5 pt-4"
      >
        <div data-tauri-drag-region className="flex items-center gap-2.5 justify-self-start">
          <img src="/assets/fugo-logo-transparent.png" alt="Fugo" className="w-7 h-7 object-contain" />
          <span className="text-[12px] font-extrabold tracking-[0.2em] text-white/90">FUGO</span>
        </div>

        <FloatingDock
          active={activeTab}
          onSelect={(tab) => {
            if (tab === "instances" && activeTab === "instances" && dashboardInstance) {
              setDashboardInstance(null);
            } else {
              setActiveTab(tab);
            }
          }}
        />

        <div className="flex items-center gap-2 justify-self-end">
          <div className="relative">
            <button
              type="button"
              onClick={() => setShowAccounts((v) => !v)}
              aria-haspopup="menu"
              aria-expanded={showAccounts}
              className="glass flex items-center gap-2 h-9 pl-1 pr-3.5 rounded-full"
            >
              <span className="w-7 h-7 rounded-full overflow-hidden bg-[#22293F]">
                <img src="/resources/Steve_classic.png" alt="" className="w-full h-full object-cover object-top scale-125" />
              </span>
              <span className="text-[12px] font-semibold text-white max-w-[110px] truncate">{activeAccount.username}</span>
            </button>
            {showAccounts && (
              <div className="absolute right-0 top-11">
                <AccountSwitcher
                  accounts={accounts}
                  onSwitch={switchAccount}
                  onAdd={addAccount}
                  onRemove={removeAccount}
                  onMicrosoft={() => {
                    setShowAccounts(false);
                    setMicrosoftOpen(true);
                  }}
                />
              </div>
            )}
          </div>

          <div
            className="glass flex items-center gap-0.5 h-9 px-1 rounded-full"
          >
            <button type="button" onClick={handleMinimize} className="win-btn" aria-label="Minimize">
              <Minus className="w-3.5 h-3.5" />
            </button>
            <button type="button" onClick={handleMaximize} className="win-btn" aria-label="Maximize">
              <Square className="w-3 h-3" />
            </button>
            <button type="button" onClick={handleClose} className="win-btn is-danger" aria-label="Close">
              <X className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>
      </header>

      {showAccounts && <div className="fixed inset-0 z-20" onClick={() => setShowAccounts(false)} />}

      <main className="absolute inset-0 z-10 flex flex-col overflow-hidden">
        {/* =========================================================================
            HOME: greeting, edition-aware play button, instance selector only
            ========================================================================= */}
        {activeTab === "home" && (
          <div className="relative flex-1 min-h-0 flex flex-col items-center justify-end px-8 pt-28 pb-[30vh]">
            <HomeHero
              username={activeAccount.username}
              instances={instances}
              selected={selectedInstance}
              running={isSelectedRunning}
              download={download}
              onSelect={setSelectedInstanceId}
              onLaunch={handleLaunch}
              onNewInstance={() => setShowCreateModal(true)}
              onOpenDashboard={(inst) => {
                setSelectedInstanceId(inst.id);
                setDashboardInstance(inst);
                setActiveTab("instances");
              }}
            />
          </div>
        )}

        {/* =========================================================================
            TAB 2: INSTANCES PAGE (Fugo Launcher Profiles Deck & Dashboard)
            ========================================================================= */}
        {activeTab === "instances" && (
          <div className="fugo-tab-enter px-8 pb-12 pt-26 max-w-6xl mx-auto space-y-6 overflow-y-auto h-full">
            {currentDashboardInstance ? (
              <Suspense fallback={null}>
              <InstanceDashboard
                instance={currentDashboardInstance}
                isRunning={runningInstances.includes(currentDashboardInstance.id)}
                onBack={() => setDashboardInstance(null)}
                onLaunch={(inst) => handleLaunchInstance(inst)}
                onKill={(id) => {
                  const target = instances.find((i) => i.id === id) || currentDashboardInstance;
                  handleLaunchInstance(target);
                }}
                onUpdate={(updated) => {
                  setInstances((prev) => prev.map((i) => (i.id === updated.id ? updated : i)));
                  setDashboardInstance(updated);
                  if (selectedInstanceId === updated.id) {
                    setSelectedInstanceId(updated.id);
                  }
                }}
                onDelete={(id) => {
                  handleDeleteInstance(id);
                  setDashboardInstance(null);
                }}
                onDuplicate={async (id) => {
                  if (isTauri()) {
                    try {
                      const newInst = await invoke<Instance>("duplicate_instance", { instanceId: id });
                      setInstances((prev) => [...prev, newInst]);
                      setDashboardInstance(newInst);
                    } catch (err: any) {
                      alert(`Duplicate failed: ${err}`);
                    }
                  }
                }}
                onOpenFolder={(id) => {
                  if (isTauri()) invoke("open_instance_folder", { id });
                }}
              />
              </Suspense>
            ) : (
              <>
                {/* Header: Instances Title & Compact Action Buttons */}
            <div className="flex items-center justify-between border-b border-white/[0.08] pb-4">
              <div>
                <h1 className="text-[20px] font-bold text-white tracking-tight flex items-center gap-3">
                  <span>Instances</span>
                  <span className="text-[11px] font-bold text-[#8E96A8] bg-white/[0.06] border border-white/[0.08] px-2.5 py-0.5 rounded-full">
                    {instances.length}
                  </span>
                </h1>
                <p className="text-[12px] text-[#8E96A8] mt-0.5">
                  Manage, customize, and launch isolated Minecraft installations
                </p>
              </div>

              <div className="flex items-center gap-2.5">
                <button
                  type="button"
                  onClick={handleImportDir}
                  disabled={isImporting}
                  className="fugo-secondary-btn cursor-pointer"
                  title="Import Minecraft Instance Directory"
                >
                  <FolderOpen className="w-3.5 h-3.5 text-[#E86A17]" />
                  <span>{isImporting ? "Importing..." : "Import Dir"}</span>
                </button>

                <button
                  type="button"
                  onClick={handleImportZip}
                  disabled={isImporting}
                  className="fugo-secondary-btn cursor-pointer"
                  title="Import Instance from Zip Backup or Modpack"
                >
                  <FolderDown className="w-3.5 h-3.5 text-[#E86A17]" />
                  <span>Import Zip</span>
                </button>

                <button
                  type="button"
                  onClick={() => setShowCreateModal(true)}
                  className="fugo-btn-primary h-[34px] px-3.5 text-[12px] font-bold flex items-center gap-1.5 cursor-pointer"
                >
                  <Plus className="w-3.5 h-3.5" />
                  <span>New Instance</span>
                </button>
              </div>
            </div>

            {/* Instances Cards Grid (290px x 160px with hover overlays) */}
            <div className="flex flex-wrap gap-4 items-start">
              {/* "+ Add New Instance" Placeholder Card */}
              <div
                onClick={() => setShowCreateModal(true)}
                className="fugo-add-card"
                title="Create New Instance"
              >
                <div className="w-9 h-9 rounded-full border border-[#E86A17]/70 flex items-center justify-center text-[#E86A17]">
                  <Plus className="w-5 h-5" />
                </div>
                <span className="text-[13px] font-semibold text-[#E86A17]">
                  Add New Instance
                </span>
              </div>

              {/* Normal Instance Cards */}
              {instances.map((inst) => {
                const isSelected = inst.id === selectedInstanceId;
                const isRunning = runningInstances.includes(inst.id);
                const isFugo = inst.edition === "rust" || inst.name.toLowerCase().includes("horizon") || inst.name.toLowerCase().includes("fugo");
                const loaderBadge = inst.edition === "rust"
                  ? "HORIZON RUST"
                  : inst.loader
                    ? [inst.loader.toUpperCase(), inst.loader_version].filter(Boolean).join(" ")
                    : "VANILLA";
                const coverUrl = getCoverSrc(inst.banner);

                return (
                  <div
                    key={inst.id}
                    onClick={() => setSelectedInstanceId(inst.id)}
                    onDoubleClick={() => {
                      setSelectedInstanceId(inst.id);
                      setDashboardInstance(inst);
                    }}
                    title={`${inst.name} (Double-click to open dashboard)`}
                    className={`fugo-inst-card group ${isSelected ? "is-selected" : ""}`}
                  >
                    {/* Background Cover Image with Vignette */}
                    <img
                      src={coverUrl}
                      alt={inst.name}
                      className="absolute inset-0 w-full h-full object-cover object-center filter brightness-[0.85] transition-transform duration-300 group-hover:scale-105"
                      onError={(e) => {
                        (e.target as HTMLImageElement).src = "/assets/instance_default_cover_1.png";
                      }}
                    />
                    <div className="absolute inset-0 bg-gradient-to-t from-[#090C14] via-[#090C14]/40 to-transparent" />

                    {/* Normal Content (Dims out smoothly when hovered) */}
                    <div className="relative z-10 w-full h-full p-3.5 flex flex-col justify-between transition-opacity duration-200 group-hover:opacity-15">
                      {/* Top Row: Icon Container, Loader Badge, Menu Button */}
                      <div className="flex items-center justify-between">
                        {/* Icon */}
                        <div className="w-9 h-9 rounded-[10px] bg-white/12 backdrop-blur-md border border-white/25 p-1.5 flex items-center justify-center shadow-[inset_0_1px_0_rgba(255,255,255,0.35)]">
                          <img
                            src={isFugo ? "/assets/fugo-logo-transparent.png" : "/assets/minecraft_icon.png"}
                            alt=""
                            className="w-full h-full object-contain"
                          />
                        </div>

                        {/* Loader Badge & Context Menu */}
                        <div className="flex items-center gap-1.5">
                          <span className={`text-[9px] font-bold tracking-wider px-2 py-0.5 rounded border uppercase ${
                            inst.edition === "rust"
                              ? "bg-emerald-500/20 text-emerald-400 border-emerald-500/40"
                              : "bg-white/10 text-[#C0CCDD] border-white/15"
                          }`}>
                            {loaderBadge}
                          </span>

                          <div className="relative">
                            <button
                              type="button"
                              onClick={(e) => {
                                e.stopPropagation();
                                setContextMenuInstanceId(contextMenuInstanceId === inst.id ? null : inst.id);
                              }}
                              className="w-6 h-6 rounded flex items-center justify-center text-white/70 hover:text-white hover:bg-white/15 transition-colors"
                              title="Options"
                            >
                              <MoreVertical className="w-3.5 h-3.5" />
                            </button>

                            {/* Dropdown Menu */}
                            {contextMenuInstanceId === inst.id && (
                              <div
                                onClick={(e) => e.stopPropagation()}
                                className="glass-popover absolute right-0 top-7 w-48 p-1 z-30 flex flex-col text-xs"
                              >
                                <button
                                  type="button"
                                  onClick={() => {
                                    setSelectedInstanceId(inst.id);
                                    setDashboardInstance(inst);
                                    setContextMenuInstanceId(null);
                                  }}
                                  className="flex items-center gap-2 px-3 py-2 rounded-[12px] text-[#FFA048] hover:bg-white/10 text-left transition-colors cursor-pointer font-semibold"
                                >
                                  <Layers className="w-3.5 h-3.5 text-[#E86A17]" />
                                  <span>View Dashboard</span>
                                </button>

                                <button
                                  type="button"
                                  onClick={() => {
                                    setEditingInstance({ ...inst });
                                    setContextMenuInstanceId(null);
                                  }}
                                  className="flex items-center gap-2 px-3 py-2 rounded-[12px] text-white/90 hover:bg-white/10 text-left transition-colors cursor-pointer"
                                >
                                  <Pencil className="w-3.5 h-3.5 text-[#E86A17]" />
                                  <span>Edit Instance</span>
                                </button>

                                <button
                                  type="button"
                                  onClick={() => {
                                    if (isTauri()) invoke("open_instance_folder", { id: inst.id });
                                    setContextMenuInstanceId(null);
                                  }}
                                  className="flex items-center gap-2 px-3 py-2 rounded-[12px] text-white/90 hover:bg-white/10 text-left transition-colors cursor-pointer"
                                >
                                  <FolderOpen className="w-3.5 h-3.5 text-blue-400" />
                                  <span>Open Folder</span>
                                </button>

                                <button
                                  type="button"
                                  onClick={() => {
                                    setEditingInstance({ ...inst });
                                    setContextMenuInstanceId(null);
                                  }}
                                  className="flex items-center gap-2 px-3 py-2 rounded-[12px] text-white/90 hover:bg-white/10 text-left transition-colors cursor-pointer"
                                >
                                  <ImageIcon className="w-3.5 h-3.5 text-purple-400" />
                                  <span>Change Cover</span>
                                </button>

                                <div className="h-[1px] bg-white/10 my-1" />

                                <button
                                  type="button"
                                  onClick={() => {
                                    setDeletingInstanceId(inst.id);
                                    setContextMenuInstanceId(null);
                                  }}
                                  className="flex items-center gap-2 px-3 py-2 rounded-[12px] text-rose-400 hover:bg-rose-500/12 text-left transition-colors cursor-pointer"
                                >
                                  <Trash2 className="w-3.5 h-3.5 text-rose-400" />
                                  <span>Delete Instance</span>
                                </button>
                              </div>
                            )}
                          </div>
                        </div>
                      </div>

                      {/* Bottom Text Stack */}
                      <div className="space-y-0.5">
                        <h3 className="text-[14px] font-bold text-white truncate drop-shadow-sm leading-tight">
                          {inst.name}
                        </h3>
                        <p className="text-[11px] text-[#8E96A8] truncate">
                          {inst.game_version} • {inst.loader || "vanilla"}
                        </p>
                        <p className="text-[9.5px] text-[#6C7A9C] truncate">
                          {isRunning ? (
                            <span className="text-emerald-400 font-bold">• Running</span>
                          ) : inst.last_played ? (
                            `Played: ${inst.last_played}`
                          ) : (
                            `${inst.memory_max_mb / 1024} GB RAM`
                          )}
                        </p>
                      </div>
                    </div>

                    {/* Interactive Hover Action Overlay */}
                    <div
                      onClick={(e) => e.stopPropagation()}
                      className="absolute inset-0 z-20 flex items-center justify-center gap-2.5 opacity-0 group-hover:opacity-100 transition-opacity duration-200 bg-black/65 pointer-events-none group-hover:pointer-events-auto"
                    >
                      {/* Console Logs button (>_) */}
                      <button
                        type="button"
                        onClick={() => setShowLogsInstance(inst)}
                        className="w-8 h-8 rounded-full bg-white/10 hover:bg-white/20 border border-white/15 flex items-center justify-center text-white text-xs font-mono transition-transform hover:scale-105 active:scale-95 shadow cursor-pointer"
                        title="Console Logs"
                      >
                        <Terminal className="w-3.5 h-3.5" />
                      </button>

                      {/* Play / Stop button */}
                      <button
                        type="button"
                        onClick={() => handleLaunchInstance(inst)}
                        className={`h-[34px] px-3.5 rounded-[10px] text-white font-bold text-[11px] flex items-center gap-1.5 shadow-lg transition-transform hover:scale-105 active:scale-95 cursor-pointer ${
                          isRunning
                            ? "bg-rose-600 hover:bg-rose-500 shadow-rose-900/40"
                            : "bg-[#E86A17] hover:bg-[#F97316] shadow-[#E86A17]/35"
                        }`}
                      >
                        {isRunning ? (
                          <>
                            <Square className="w-3 h-3 fill-current" />
                            <span>Stop</span>
                          </>
                        ) : (
                          <>
                            <Play className="w-3 h-3 fill-current" />
                            <span>Play Now</span>
                          </>
                        )}
                      </button>

                      {/* Settings / Edit button */}
                      <button
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          setSelectedInstanceId(inst.id);
                          setDashboardInstance(inst);
                        }}
                        className="w-8 h-8 rounded-full bg-white/10 hover:bg-white/20 border border-white/15 flex items-center justify-center text-white transition-transform hover:scale-105 active:scale-95 shadow cursor-pointer"
                        title="Open Instance Dashboard"
                      >
                        <SettingsIcon className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
            </>
            )}
          </div>
        )}

        {/* =========================================================================
            TAB 3: MODS PAGE (Modrinth Store)
            ========================================================================= */}
        {activeTab === "mods" && (
          <div className="fugo-tab-enter px-8 pb-10 pt-26 max-w-6xl mx-auto space-y-6 overflow-y-auto h-full">
            <div className="flex flex-wrap items-center justify-between gap-4 border-b border-white/[0.08] pb-4">
              <div>
                <h1 className="text-[20px] font-bold text-white tracking-tight">Mods (Modrinth)</h1>
                <p className="text-[12px] text-[#8E96A8] mt-0.5">
                  Browse and install mods directly into <span className="text-[#FFA048] font-semibold">{selectedInstance?.name}</span>
                </p>
              </div>

              <form onSubmit={handleModSearch} className="flex flex-wrap items-center gap-2">
                <Dropdown
                  ariaLabel="Content type"
                  className="w-40"
                  value={modType}
                  onChange={(v) => {
                    setModType(v);
                    setModResults([]);
                  }}
                  options={[
                    { value: "mod", label: "Mods" },
                    { value: "modpack", label: "Modpacks" },
                    { value: "resourcepack", label: "Resource Packs" },
                    { value: "shader", label: "Shader Packs" },
                  ]}
                />
                <Dropdown
                  ariaLabel="Sort by"
                  className="w-44"
                  value={modSort}
                  onChange={setModSort}
                  options={[
                    { value: "follows", label: "Recommended" },
                    { value: "relevance", label: "Relevance" },
                    { value: "downloads", label: "Most downloaded" },
                    { value: "newest", label: "Newest" },
                    { value: "updated", label: "Recently updated" },
                  ]}
                />
                <div className="relative">
                  <Search className="w-4 h-4 absolute left-3 top-1/2 -translate-y-1/2 text-[#8E96A8]" />
                  <input
                    type="text"
                    placeholder={`Search Modrinth ${modType === "mod" ? "mods" : modType === "modpack" ? "modpacks" : modType === "resourcepack" ? "resource packs" : "shader packs"}...`}
                    value={modQuery}
                    onChange={(e) => setModQuery(e.target.value)}
                    className="fugo-input h-9 w-64 pl-9 pr-3 text-[13px] placeholder-[#8E96A8]"
                  />
                </div>
                <button
                  type="submit"
                  className="fugo-btn-primary h-9 px-4 text-xs font-bold cursor-pointer"
                >
                  Search
                </button>
              </form>
            </div>

            {modLoading ? (
              <div className="flex items-center justify-center py-20 text-[#8E96A8] gap-3">
                <RefreshCw className="w-5 h-5 animate-spin text-[#E86A17]" />
                <span>Searching Modrinth...</span>
              </div>
            ) : modResults.length > 0 ? (
              <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
                {modResults.map((mod) => {
                  const isInstalled = modType === "mod" && installedMods.some((m) => m.name.toLowerCase() === mod.title.toLowerCase() || m.filename.includes(mod.slug));
                  const isInstalling = installingModId === mod.project_id;

                  return (
                    <div key={mod.project_id} className="fugo-panel p-5 flex flex-col justify-between hover:border-white/[0.18]">
                      <div className="space-y-3">
                        <div className="flex items-start gap-3">
                          {mod.icon_url ? (
                            <img src={mod.icon_url} alt={mod.title} loading="lazy" decoding="async" className="w-11 h-11 rounded-[12px] object-contain bg-black/30 border border-white/[0.08]" />
                          ) : (
                            <div className="w-11 h-11 rounded-[12px] bg-[#E86A17]/20 border border-[#E86A17]/30 flex items-center justify-center font-bold text-[#FFA048]">
                              {mod.title.charAt(0)}
                            </div>
                          )}
                          <div className="flex-1 min-w-0">
                            <h3 className="font-bold text-white text-[14px] truncate">{mod.title}</h3>
                            <p className="text-[11px] text-[#8E96A8]">by {mod.author}</p>
                          </div>
                        </div>

                        <p className="text-[12px] text-[#C5CCD8] line-clamp-2 leading-relaxed">
                          {mod.description}
                        </p>
                      </div>

                      <div className="mt-4 flex items-center justify-between pt-3 border-t border-white/[0.08]">
                        <span className="text-[11px] text-[#8E96A8]">{Number(mod.downloads).toLocaleString()} dl</span>
                        <button
                          onClick={() => handleInstallMod(mod)}
                          disabled={isInstalled || isInstalling}
                          className={`flex items-center gap-1.5 px-3 py-1.5 rounded-[12px] text-xs font-bold transition-all cursor-pointer ${
                            isInstalled
                              ? "bg-emerald-500/20 border border-emerald-500/30 text-emerald-400"
                              : isInstalling
                              ? "bg-[#E86A17]/20 border border-[#E86A17]/30 text-[#FFA048] animate-pulse"
                              : "bg-white/[0.06] border border-[#E86A17]/45 text-[#FFA048] hover:bg-[#E86A17] hover:text-white"
                          }`}
                        >
                          {isInstalled ? <Check className="w-3.5 h-3.5" /> : isInstalling ? <RefreshCw className="w-3.5 h-3.5 animate-spin" /> : <Download className="w-3.5 h-3.5" />}
                          {isInstalled ? "Installed" : isInstalling ? "Installing..." : "Install"}
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : (
              <div className="text-center py-20 fugo-panel">
                <Puzzle className="w-10 h-10 mx-auto text-[#8E96A8] mb-2" />
                <h3 className="text-base font-bold text-white">Search Modrinth</h3>
                <p className="text-xs text-[#8E96A8] mt-1">Search and install thousands of mods with one click</p>
              </div>
            )}
          </div>
        )}

        {/* =========================================================================
            TAB 4: CUSTOMIZE (Skins & Capes)
            ========================================================================= */}
        {activeTab === "customize" && (
          <Suspense fallback={null}>
          <CustomizeTab
            username={activeAccount.username}
            skin={activeAccount.skin_preset}
            skinUrl={activeAccount.skin_url ?? null}
            cape={activeAccount.cape_preset}
            skins={skins}
            capes={capes}
            onSkin={(s) => {
              setAccounts((prev) => prev.map((a) => (a.is_active ? { ...a, skin_preset: s, skin_url: null } : a)));
              if (isTauri()) invoke("set_active_skin", { skinUrl: null, preset: s }).catch((err) => alert(err));
            }}
            onUseSkin={(url, slim) => {
              setAccounts((prev) => prev.map((a) => (a.is_active ? { ...a, skin_url: url, skin_slim: slim } : a)));
              if (isTauri()) invoke("set_active_skin", { skinUrl: url, preset: null, slim }).catch((err) => alert(err));
            }}
            onCape={async (c, data) => {
              const capeData = data ?? (c ? await urlToDataUrl(`/capes/${c}.png`) : null);
              setAccounts((prev) =>
                prev.map((a) => (a.is_active ? { ...a, cape_preset: c, cape_data: capeData } : a))
              );
              if (isTauri()) invoke("set_active_cape", { cape: c, capeData }).catch((err) => alert(err));
            }}
            prefs={prefs}
            onPrefs={setPrefs}
          />
          </Suspense>
        )}

        {/* =========================================================================
            TAB 5: SETTINGS
            ========================================================================= */}
        {activeTab === "settings" && (
          <div className="fugo-tab-enter px-8 pb-10 pt-26 max-w-4xl mx-auto space-y-6 overflow-y-auto h-full">
            <div className="border-b border-white/[0.08] pb-4">
              <h1 className="text-[20px] font-bold text-white tracking-tight">Settings & Engine</h1>
              <p className="text-[12px] text-[#8E96A8] mt-0.5">Configure graphics offload, memory, and Horizon Rust engine</p>
            </div>

            <div className="space-y-4">
              {/* Horizon Rust Engine Compiler */}
              <div className="fugo-panel p-6 flex items-center justify-between gap-4">
                <div>
                  <h3 className="text-base font-bold text-white flex items-center gap-2">
                    <Zap className="w-5 h-5 text-[#E86A17]" />
                    Horizon Rust Engine
                  </h3>
                  <p className="text-xs text-[#8E96A8] mt-0.5">
                    Build `crates/horizon-client` with the fast optimized profile
                  </p>
                </div>

                <button
                  onClick={handleBuildHorizon}
                  disabled={isBuildingHorizon}
                  className="fugo-btn-primary px-4 py-2 text-xs font-bold cursor-pointer"
                >
                  {isBuildingHorizon ? "Compiling Engine..." : "Compile Engine"}
                </button>
              </div>

              {buildStatus && (
                <div className="p-3.5 rounded-[14px] bg-black/65 border border-white/15 font-mono text-xs text-emerald-300">
                  {buildStatus}
                </div>
              )}

              {/* Hardware Acceleration */}
              <div className="fugo-panel p-6 space-y-4">
                <h3 className="text-base font-bold text-white flex items-center gap-2">
                  <Cpu className="w-5 h-5 text-[#E86A17]" />
                  Performance Acceleration
                </h3>

                <div className="flex items-center justify-between border-b border-white/[0.08] pb-4">
                  <div>
                    <h4 className="text-sm font-semibold text-white">NVIDIA PRIME Discrete GPU Offload</h4>
                    <p className="text-xs text-[#8E96A8]">
                      Sets `__NV_PRIME_RENDER_OFFLOAD=1` and Vulkan wgpu backend
                    </p>
                  </div>
                  <ToggleSwitch
                    ariaLabel="NVIDIA PRIME Discrete GPU Offload"
                    checked={settings.discrete_gpu}
                    onChange={(checked) => setSettings({ ...settings, discrete_gpu: checked })}
                  />
                </div>

                <div className="flex items-center justify-between">
                  <div>
                    <h4 className="text-sm font-semibold text-white">After Launch</h4>
                    <p className="text-xs text-[#8E96A8]">What the launcher does once Minecraft starts</p>
                  </div>
                  <Dropdown
                    ariaLabel="After launch"
                    className="w-44"
                    value={settings.after_launch}
                    onChange={(v) => setSettings({ ...settings, after_launch: v })}
                    options={[
                      { value: "close", label: "Close Launcher" },
                      { value: "minimize", label: "Minimize Launcher" },
                      { value: "background", label: "Run in Background" },
                    ]}
                  />
                </div>
              </div>

              {/* Horizon Rust Edition */}
              <div className="fugo-panel p-6 space-y-4">
                <h3 className="text-base font-bold text-white">Horizon Rust Edition</h3>
                <div className="flex items-center justify-between gap-4">
                  <div>
                    <h4 className="text-sm font-semibold text-white">Update Horizon automatically</h4>
                    <p className="text-xs text-[#8E96A8]">
                      {horizonUpdate?.stage === "checking" && "Checking for a new Nightly…"}
                      {horizonUpdate?.stage === "ready" && `Up to date: ${horizonUpdate.version ?? "Nightly"}`}
                      {horizonUpdate?.stage === "failed" && `Update failed: ${horizonUpdate.message ?? "unknown error"}`}
                      {!horizonUpdate && "Checks GitHub every 30 minutes while the launcher is open. Only for the Rust Edition."}
                    </p>
                  </div>
                  <ToggleSwitch
                    ariaLabel="Update Horizon automatically"
                    checked={settings.horizon_auto_update}
                    onChange={(checked) => setSettings({ ...settings, horizon_auto_update: checked })}
                  />
                </div>
              </div>

              {/* Game */}
              <div className="fugo-panel p-6 space-y-4">
                <h3 className="text-base font-bold text-white">Game</h3>
                <div className="flex items-center justify-between gap-4 border-b border-white/[0.08] pb-4">
                  <div>
                    <h4 className="text-sm font-semibold text-white">Performance Mode</h4>
                    <p className="text-xs text-[#8E96A8]">Turns off blur and transitions. Turns on by itself on low-end machines</p>
                  </div>
                  <ToggleSwitch
                    ariaLabel="Performance Mode"
                    checked={settings.performance_mode}
                    onChange={(checked) => setSettings({ ...settings, performance_mode: checked })}
                  />
                </div>
                <div className="space-y-2 border-b border-white/[0.08] pb-4">
                  <h4 className="text-sm font-semibold text-white">JVM Arguments</h4>
                  <input
                    type="text"
                    value={settings.jvm_args}
                    onChange={(e) => setSettings({ ...settings, jvm_args: e.target.value })}
                    className="fugo-input w-full h-9 px-3 text-[13px] select-text"
                  />
                  <p className="text-xs text-[#8E96A8]">Added to every Java game. An instance's own arguments come after these.</p>
                </div>
                <div className="flex items-center justify-between">
                  <div>
                    <h4 className="text-sm font-semibold text-white">Window Size</h4>
                    <p className="text-xs text-[#8E96A8]">The game window's width and height, in pixels</p>
                  </div>
                  <div className="flex items-center gap-2">
                    <input
                      type="number"
                      min={320}
                      value={settings.window_width}
                      onChange={(e) => setSettings({ ...settings, window_width: Number(e.target.value) })}
                      className="fugo-input w-24 h-9 px-3 text-[13px] select-text"
                    />
                    <span className="text-[#8E96A8]">x</span>
                    <input
                      type="number"
                      min={240}
                      value={settings.window_height}
                      onChange={(e) => setSettings({ ...settings, window_height: Number(e.target.value) })}
                      className="fugo-input w-24 h-9 px-3 text-[13px] select-text"
                    />
                  </div>
                </div>
              </div>

              {/* Resource Paths */}
              <div className="fugo-panel p-6 space-y-3">
                <h3 className="text-base font-bold text-white flex items-center gap-2">
                  <HardDrive className="w-5 h-5 text-[#E86A17]" />
                  Storage Paths
                </h3>
                <div className="space-y-1.5">
                  <label className="text-xs text-[#8E96A8] font-semibold">Horizon Prepared Resources</label>
                  <input
                    type="text"
                    value={settings.horizon_resources_path}
                    onChange={(e) => setSettings({ ...settings, horizon_resources_path: e.target.value })}
                    className="fugo-input w-full px-3 py-2 text-xs font-mono select-text"
                  />
                </div>
              </div>
            </div>
          </div>
        )}

        {/* =========================================================================
            TAB 6: SERVERS PAGE (lazy-mounted on first visit, then kept mounted to retain state)
            ========================================================================= */}
        {serversVisited && (
          <div className={activeTab === "servers" ? "h-full" : "hidden"}>
            <Suspense fallback={null}>
              <ServersTab
                activeAccount={activeAccount}
                instances={instances}
                selectedInstanceId={selectedInstanceId}
                onSelectInstance={setSelectedInstanceId}
                onLaunchedInstance={(id) =>
                  setRunningInstances((prev) => (prev.includes(id) ? prev : [...prev, id]))
                }
              />
            </Suspense>
          </div>
        )}
      </main>

      {/* =========================================================================
          CREATE INSTANCE MODAL
          ========================================================================= */}
      {showCreateModal && (
        <div className="fixed inset-0 z-50 flex items-center justify-center fugo-modal-backdrop p-4">
          <div className="w-full max-w-lg p-6 fugo-modal-content space-y-4">
            <div className="flex items-center justify-between border-b border-white/[0.08] pb-3">
              <h3 className="text-base font-bold text-white flex items-center gap-2">
                <Plus className="w-4 h-4 text-[#E86A17]" />
                <span>Add New Instance</span>
              </h3>
              <button
                type="button"
                onClick={() => setShowCreateModal(false)}
                className="text-[#8E96A8] hover:text-white transition-colors cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <div className="space-y-4 max-h-[70vh] overflow-y-auto pr-1">
              {/* Instance Name */}
              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Instance Name</label>
                <input
                  type="text"
                  placeholder="e.g. Fabulously Optimized"
                  value={newInstanceName}
                  onChange={(e) => setNewInstanceName(e.target.value)}
                  className="fugo-input w-full px-3 py-2 text-sm text-white mt-1 select-text"
                />
              </div>

              {/* Edition */}
              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Edition</label>
                <div className="grid grid-cols-2 gap-2 mt-1">
                  <button
                    type="button"
                    onClick={() => {
                      setNewInstanceEdition("rust");
                      setNewInstanceVersion("26.3");
                    }}
                    className={`py-2 px-3 rounded-[12px] text-xs font-bold border transition-all flex items-center justify-center gap-2 cursor-pointer ${
                      newInstanceEdition === "rust"
                        ? "bg-emerald-500/20 text-emerald-300 border-emerald-500/60 shadow-sm"
                        : "bg-white/[0.04] text-[#9AA3B5] border-white/[0.1] hover:bg-white/[0.08]"
                    }`}
                  >
                    <Zap className="w-3.5 h-3.5 text-emerald-400" />
                    <span>Horizon Rust (26.3)</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setNewInstanceEdition("java");
                      setNewInstanceVersion("1.21.1");
                    }}
                    className={`py-2 px-3 rounded-[12px] text-xs font-bold border transition-all flex items-center justify-center gap-2 cursor-pointer ${
                      newInstanceEdition === "java"
                        ? "bg-[#E86A17]/20 text-[#FFA048] border-[#E86A17]/60 shadow-sm"
                        : "bg-white/[0.04] text-[#9AA3B5] border-white/[0.1] hover:bg-white/[0.08]"
                    }`}
                  >
                    <Puzzle className="w-3.5 h-3.5 text-[#E86A17]" />
                    <span>Java Edition</span>
                  </button>
                </div>
              </div>

              {/* Mod Loader and build (Java Edition only) */}
              {newInstanceEdition === "java" && (
                <LoaderPicker
                  loader={newInstanceLoader}
                  loaderVersion={newInstanceLoaderVersion}
                  gameVersion={newInstanceVersion}
                  onLoaderChange={setNewInstanceLoader}
                  onLoaderVersionChange={setNewInstanceLoaderVersion}
                />
              )}

              {/* Game Version */}
              {newInstanceEdition === "java" ? (
                <GameVersionPicker version={newInstanceVersion} onChange={setNewInstanceVersion} />
              ) : (
                <div>
                  <label className="text-xs font-semibold text-[#8E96A8]">Game Version</label>
                  <input
                    type="text"
                    value={newInstanceVersion}
                    readOnly
                    className="fugo-input w-full px-3 py-2 text-sm text-white mt-1 opacity-70"
                  />
                </div>
              )}

              {/* Memory Slider */}
              <div>
                <div className="flex items-center justify-between text-xs">
                  <span className="font-semibold text-[#8E96A8]">Allocated Memory</span>
                  <span className="text-[#FFA048] font-bold">{(newInstanceRam / 1024).toFixed(1)} GB ({newInstanceRam} MB)</span>
                </div>
                <input
                  type="range"
                  min={1024}
                  max={16384}
                  step={512}
                  value={newInstanceRam}
                  onChange={(e) => setNewInstanceRam(Number(e.target.value))}
                  className="w-full mt-2 accent-[#E86A17] cursor-pointer"
                />
              </div>

              {/* Cover Image Picker */}
              <div>
                <label className="text-xs font-semibold text-[#8E96A8] block mb-1.5">Cover Art</label>
                <div className="grid grid-cols-4 gap-2">
                  {PRESET_COVERS.map((cov) => {
                    const isSelected = newInstanceCover === cov.file;
                    return (
                      <div
                        key={cov.file}
                        onClick={() => setNewInstanceCover(cov.file)}
                        className={`relative h-14 rounded-[12px] overflow-hidden cursor-pointer border transition-all ${
                          isSelected ? "border-[#E86A17] ring-2 ring-[#E86A17]/40 scale-105" : "border-white/10 opacity-70 hover:opacity-100"
                        }`}
                        title={cov.name}
                      >
                        <img src={`/assets/${cov.file}`} alt={cov.name} className="w-full h-full object-cover" />
                        <span className="absolute bottom-0 inset-x-0 bg-black/70 text-[8px] text-center text-white truncate px-1 py-0.5">
                          {cov.name}
                        </span>
                      </div>
                    );
                  })}
                </div>
              </div>
            </div>

            <div className="flex items-center justify-end gap-2.5 pt-3 border-t border-white/[0.08]">
              <button
                type="button"
                onClick={() => setShowCreateModal(false)}
                className="px-4 py-2 rounded-[12px] text-xs font-semibold text-[#8E96A8] hover:text-white hover:bg-white/[0.06] transition-colors cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={handleCreateInstance}
                className="fugo-btn-primary px-5 py-2 text-xs font-bold cursor-pointer"
              >
                Create Instance
              </button>
            </div>
          </div>
        </div>
      )}

      {/* =========================================================================
          IMPORT DIRECTORY MODAL
          ========================================================================= */}
      {showImportDirModal && (
        <div className="fixed inset-0 z-50 flex items-center justify-center fugo-modal-backdrop p-4">
          <div className="w-full max-w-lg p-6 fugo-modal-content space-y-4">
            <div className="flex items-center justify-between border-b border-white/[0.08] pb-3">
              <h3 className="text-base font-bold text-white flex items-center gap-2">
                <FolderOpen className="w-4 h-4 text-[#E86A17]" />
                <span>Import Instance Directory</span>
              </h3>
              <button
                type="button"
                onClick={() => setShowImportDirModal(false)}
                className="text-[#8E96A8] hover:text-white transition-colors cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <p className="text-xs text-[#8E96A8]">
              Select an existing Minecraft instance directory or paste its path. It will be imported into <span className="text-[#E86A17] font-mono">~/.minecraft/death-client/instances/</span> with its mods, configs, and save data.
            </p>

            <div className="space-y-3">
              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Directory Path</label>
                <div className="flex gap-2 mt-1">
                  <input
                    type="text"
                    placeholder="/path/to/minecraft/instance"
                    value={importDirPath}
                    onChange={(e) => setImportDirPath(e.target.value)}
                    className="fugo-input flex-1 px-3 py-2 font-mono text-xs text-white select-text"
                  />
                  <button
                    type="button"
                    onClick={async () => {
                      if (isTauri()) {
                        const picked: string | null = await invoke("pick_directory");
                        if (picked) setImportDirPath(picked);
                      }
                    }}
                    className="fugo-secondary-btn cursor-pointer"
                  >
                    Browse...
                  </button>
                </div>
              </div>

              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Edition Detection</label>
                <div className="grid grid-cols-3 gap-2 mt-1">
                  <button
                    type="button"
                    onClick={() => setImportEdition("auto")}
                    className={`py-2 px-2 rounded-[12px] text-[11px] font-bold border transition-colors flex items-center justify-center gap-1.5 cursor-pointer ${
                      importEdition === "auto"
                        ? "bg-purple-500/20 text-purple-300 border-purple-500/60 shadow-sm"
                        : "bg-white/[0.05] text-white/70 border-white/15 hover:text-white hover:bg-white/[0.09]"
                    }`}
                  >
                    <span>⚡ Auto-Detect</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setImportEdition("rust")}
                    className={`py-2 px-2 rounded-[12px] text-[11px] font-bold border transition-colors flex items-center justify-center gap-1.5 cursor-pointer ${
                      importEdition === "rust"
                        ? "bg-emerald-500/20 text-emerald-300 border-emerald-500/60 shadow-sm"
                        : "bg-white/[0.05] text-white/70 border-white/15 hover:text-white hover:bg-white/[0.09]"
                    }`}
                  >
                    <span>🦀 Horizon (Rust)</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setImportEdition("java")}
                    className={`py-2 px-2 rounded-[12px] text-[11px] font-bold border transition-colors flex items-center justify-center gap-1.5 cursor-pointer ${
                      importEdition === "java"
                        ? "bg-[#E86A17]/20 text-[#FFA048] border-[#E86A17]/60 shadow-sm"
                        : "bg-white/[0.05] text-white/70 border-white/15 hover:text-white hover:bg-white/[0.09]"
                    }`}
                  >
                    <span>☕ Java Edition</span>
                  </button>
                </div>
              </div>
            </div>

            <div className="flex items-center justify-end gap-3 pt-3 border-t border-white/[0.08]">
              <button
                type="button"
                onClick={() => setShowImportDirModal(false)}
                className="px-4 py-2 rounded-xl text-xs font-semibold text-[#8E96A8] hover:text-white hover:bg-white/5 transition-all cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={!importDirPath.trim() || isImporting}
                onClick={handleManualImportDir}
                className="px-5 py-2 rounded-xl bg-[#E86A17] hover:bg-[#F97316] disabled:opacity-50 text-white text-xs font-bold transition-all shadow-md shadow-[#E86A17]/25 cursor-pointer"
              >
                {isImporting ? "Importing..." : "Import Instance"}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* =========================================================================
          IMPORT ZIP MODAL
          ========================================================================= */}
      {showImportZipModal && (
        <div className="fixed inset-0 z-50 flex items-center justify-center fugo-modal-backdrop p-4">
          <div className="w-full max-w-lg p-6 fugo-modal-content space-y-4">
            <div className="flex items-center justify-between border-b border-white/[0.08] pb-3">
              <h3 className="text-base font-bold text-white flex items-center gap-2">
                <FolderDown className="w-4 h-4 text-[#E86A17]" />
                <span>Import Instance Zip Backup</span>
              </h3>
              <button
                type="button"
                onClick={() => setShowImportZipModal(false)}
                className="text-[#8E96A8] hover:text-white transition-colors cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <p className="text-xs text-[#8E96A8]">
              Select a .zip profile backup or instance archive. It will be extracted and imported directly into <span className="text-[#E86A17] font-mono">~/.minecraft/death-client/instances/</span>.
            </p>

            <div className="space-y-3">
              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Zip File Path</label>
                <div className="flex gap-2 mt-1">
                  <input
                    type="text"
                    placeholder="/path/to/backup.zip"
                    value={importZipPath}
                    onChange={(e) => setImportZipPath(e.target.value)}
                    className="fugo-input flex-1 px-3 py-2 font-mono text-xs text-white select-text"
                  />
                  <button
                    type="button"
                    onClick={async () => {
                      if (isTauri()) {
                        const picked: string | null = await invoke("pick_zip_file");
                        if (picked) setImportZipPath(picked);
                      }
                    }}
                    className="fugo-secondary-btn cursor-pointer"
                  >
                    Browse...
                  </button>
                </div>
              </div>

              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Edition Detection</label>
                <div className="grid grid-cols-3 gap-2 mt-1">
                  <button
                    type="button"
                    onClick={() => setImportEdition("auto")}
                    className={`py-2 px-2 rounded-[12px] text-[11px] font-bold border transition-colors flex items-center justify-center gap-1.5 cursor-pointer ${
                      importEdition === "auto"
                        ? "bg-purple-500/20 text-purple-300 border-purple-500/60 shadow-sm"
                        : "bg-white/[0.05] text-white/70 border-white/15 hover:text-white hover:bg-white/[0.09]"
                    }`}
                  >
                    <span>⚡ Auto-Detect</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setImportEdition("rust")}
                    className={`py-2 px-2 rounded-[12px] text-[11px] font-bold border transition-colors flex items-center justify-center gap-1.5 cursor-pointer ${
                      importEdition === "rust"
                        ? "bg-emerald-500/20 text-emerald-300 border-emerald-500/60 shadow-sm"
                        : "bg-white/[0.05] text-white/70 border-white/15 hover:text-white hover:bg-white/[0.09]"
                    }`}
                  >
                    <span>🦀 Horizon (Rust)</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => setImportEdition("java")}
                    className={`py-2 px-2 rounded-[12px] text-[11px] font-bold border transition-colors flex items-center justify-center gap-1.5 cursor-pointer ${
                      importEdition === "java"
                        ? "bg-[#E86A17]/20 text-[#FFA048] border-[#E86A17]/60 shadow-sm"
                        : "bg-white/[0.05] text-white/70 border-white/15 hover:text-white hover:bg-white/[0.09]"
                    }`}
                  >
                    <span>☕ Java Edition</span>
                  </button>
                </div>
              </div>
            </div>

            <div className="flex items-center justify-end gap-3 pt-3 border-t border-white/[0.08]">
              <button
                type="button"
                onClick={() => setShowImportZipModal(false)}
                className="px-4 py-2 rounded-xl text-xs font-semibold text-[#8E96A8] hover:text-white hover:bg-white/5 transition-all cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={!importZipPath.trim() || isImporting}
                onClick={handleManualImportZip}
                className="px-5 py-2 rounded-xl bg-[#E86A17] hover:bg-[#F97316] disabled:opacity-50 text-white text-xs font-bold transition-all shadow-md shadow-[#E86A17]/25 cursor-pointer"
              >
                {isImporting ? "Extracting & Importing..." : "Import Zip"}
              </button>
            </div>
          </div>
        </div>
      )}

      {/* =========================================================================
          EDIT INSTANCE MODAL
          ========================================================================= */}
      {editingInstance && (
        <div className="fixed inset-0 z-50 flex items-center justify-center fugo-modal-backdrop p-4">
          <div className="w-full max-w-lg p-6 fugo-modal-content space-y-4">
            <div className="flex items-center justify-between border-b border-white/[0.08] pb-3">
              <h3 className="text-base font-bold text-white flex items-center gap-2">
                <Pencil className="w-4 h-4 text-[#E86A17]" />
                <span>Edit Instance — {editingInstance.name}</span>
              </h3>
              <button
                type="button"
                onClick={() => setEditingInstance(null)}
                className="text-[#8E96A8] hover:text-white transition-colors cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            <div className="space-y-4 max-h-[70vh] overflow-y-auto pr-1">
              {/* Name */}
              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Instance Name</label>
                <input
                  type="text"
                  value={editingInstance.name}
                  onChange={(e) => setEditingInstance({ ...editingInstance, name: e.target.value })}
                  className="fugo-input w-full px-3 py-2 text-sm text-white mt-1 select-text"
                />
              </div>

              {/* Edition */}
              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Edition</label>
                <div className="grid grid-cols-2 gap-2 mt-1">
                  <button
                    type="button"
                    onClick={() => {
                      setEditingInstance({
                        ...editingInstance,
                        edition: "rust",
                        loader: "horizon-rust",
                        game_version: "26.3"
                      });
                    }}
                    className={`py-2 px-3 rounded-[12px] text-xs font-bold border transition-colors flex items-center justify-center gap-2 cursor-pointer ${
                      editingInstance.edition === "rust"
                        ? "bg-emerald-500/20 text-emerald-300 border-emerald-500/60 shadow-sm"
                        : "bg-white/[0.05] text-white/70 border-white/15 hover:text-white hover:bg-white/[0.09]"
                    }`}
                  >
                    <span>🦀 Horizon (Rust)</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setEditingInstance({
                        ...editingInstance,
                        edition: "java",
                        loader: editingInstance.loader === "horizon-rust" ? "vanilla" : editingInstance.loader
                      });
                    }}
                    className={`py-2 px-3 rounded-[12px] text-xs font-bold border transition-colors flex items-center justify-center gap-2 cursor-pointer ${
                      editingInstance.edition === "java"
                        ? "bg-[#E86A17]/20 text-[#FFA048] border-[#E86A17]/60 shadow-sm"
                        : "bg-white/[0.05] text-white/70 border-white/15 hover:text-white hover:bg-white/[0.09]"
                    }`}
                  >
                    <span>☕ Java Edition</span>
                  </button>
                </div>
              </div>

              {editingInstance.edition === "java" && (
                <>
                  <GameVersionPicker
                    version={editingInstance.game_version}
                    onChange={(v) => setEditingInstance({ ...editingInstance, game_version: v })}
                  />
                  <LoaderPicker
                    loader={(editingInstance.loader as LoaderName) || "vanilla"}
                    loaderVersion={editingInstance.loader_version ?? null}
                    gameVersion={editingInstance.game_version}
                    onLoaderChange={(l) => setEditingInstance({ ...editingInstance, loader: l, loader_version: null })}
                    onLoaderVersionChange={(v) => setEditingInstance({ ...editingInstance, loader_version: v })}
                  />
                </>
              )}

              {/* Memory Slider */}
              <div>
                <div className="flex items-center justify-between text-xs">
                  <span className="font-semibold text-[#8E96A8]">Maximum Memory (RAM)</span>
                  <span className="text-[#FFA048] font-bold">
                    {(editingInstance.memory_max_mb / 1024).toFixed(1)} GB ({editingInstance.memory_max_mb} MB)
                  </span>
                </div>
                <input
                  type="range"
                  min={1024}
                  max={16384}
                  step={512}
                  value={editingInstance.memory_max_mb}
                  onChange={(e) =>
                    setEditingInstance({ ...editingInstance, memory_max_mb: Number(e.target.value) })
                  }
                  className="w-full mt-2 accent-[#E86A17] cursor-pointer"
                />
              </div>

              {/* Java Arguments */}
              <div>
                <label className="text-xs font-semibold text-[#8E96A8]">Java Arguments</label>
                <input
                  type="text"
                  value={editingInstance.java_args || ""}
                  onChange={(e) => setEditingInstance({ ...editingInstance, java_args: e.target.value })}
                  placeholder="-Xmx4G -XX:+UseG1GC"
                  className="fugo-input w-full px-3 py-2 font-mono text-xs text-white mt-1 select-text"
                />
              </div>

              {/* Cover Art Picker */}
              <div>
                <label className="text-xs font-semibold text-[#8E96A8] block mb-1.5">Change Cover Art</label>
                <div className="grid grid-cols-4 gap-2">
                  {PRESET_COVERS.map((cov) => {
                    const isSelected = editingInstance.banner === cov.file;
                    return (
                      <div
                        key={cov.file}
                        onClick={() => setEditingInstance({ ...editingInstance, banner: cov.file })}
                        className={`relative h-14 rounded-lg overflow-hidden cursor-pointer border transition-all ${
                          isSelected ? "border-[#E86A17] ring-2 ring-[#E86A17]/40 scale-105" : "border-white/10 opacity-70 hover:opacity-100"
                        }`}
                        title={cov.name}
                      >
                        <img src={`/assets/${cov.file}`} alt={cov.name} className="w-full h-full object-cover" />
                        <span className="absolute bottom-0 inset-x-0 bg-black/70 text-[8px] text-center text-white truncate px-1 py-0.5">
                          {cov.name}
                        </span>
                      </div>
                    );
                  })}
                </div>
              </div>
            </div>

            <div className="flex items-center justify-end gap-2.5 pt-3 border-t border-white/[0.08]">
              <button
                type="button"
                onClick={() => setEditingInstance(null)}
                className="px-4 py-2 text-xs font-semibold text-[#8E96A8] hover:text-white transition-colors cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={handleSaveEdit}
                className="px-5 py-2 rounded-xl bg-[#E86A17] text-white text-xs font-bold hover:bg-[#F97316] transition-colors shadow-md shadow-[#E86A17]/25 cursor-pointer active:scale-95"
              >
                Save Changes
              </button>
            </div>
          </div>
        </div>
      )}

      {/* =========================================================================
          DELETE INSTANCE CONFIRMATION MODAL
          ========================================================================= */}
      {deletingInstanceId && (
        <div className="fixed inset-0 z-50 flex items-center justify-center fugo-modal-backdrop p-4">
          <div className="w-full max-w-sm p-6 fugo-modal-content space-y-4">
            <div className="flex items-center gap-3 text-rose-400">
              <div className="w-9 h-9 rounded-full bg-rose-500/15 border border-rose-500/30 flex items-center justify-center shrink-0">
                <Trash2 className="w-4 h-4 text-rose-400" />
              </div>
              <div>
                <h3 className="text-base font-bold text-white">Delete Instance?</h3>
                <p className="text-[11px] text-[#8E96A8]">This action cannot be undone.</p>
              </div>
            </div>

            <p className="text-xs text-[#C0CCDD] leading-relaxed">
              Are you sure you want to delete{" "}
              <span className="font-bold text-white">
                {instances.find((i) => i.id === deletingInstanceId)?.name}
              </span>
              ? All worlds, installed mods, and configurations inside this instance will be permanently removed.
            </p>

            <div className="flex items-center justify-end gap-2.5 pt-2 border-t border-white/[0.08]">
              <button
                type="button"
                onClick={() => setDeletingInstanceId(null)}
                className="px-4 py-2 text-xs font-semibold text-[#8E96A8] hover:text-white transition-colors cursor-pointer"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={() => handleDeleteInstance(deletingInstanceId)}
                className="px-4 py-2 rounded-xl bg-rose-600 hover:bg-rose-500 text-white text-xs font-bold transition-colors shadow-md shadow-rose-900/40 cursor-pointer active:scale-95"
              >
                Delete Permanently
              </button>
            </div>
          </div>
        </div>
      )}

      {/* =========================================================================
          CONSOLE LOGS DRAWER / MODAL
          ========================================================================= */}
      {showLogsInstance && (
        <div className="fixed inset-0 z-50 flex items-center justify-center fugo-modal-backdrop p-6">
          <div className="w-full max-w-3xl h-[460px] p-6 fugo-modal-content flex flex-col justify-between">
            <div className="flex items-center justify-between border-b border-white/[0.08] pb-3">
              <div className="flex items-center gap-2">
                <Terminal className="w-4 h-4 text-[#E86A17]" />
                <h3 className="text-sm font-bold text-white font-mono">
                  Console Logs — {showLogsInstance.name}
                </h3>
              </div>
              <button
                type="button"
                onClick={() => setShowLogsInstance(null)}
                className="text-[#8E96A8] hover:text-white transition-colors cursor-pointer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>

            {/* Terminal Window Output */}
            <div className="flex-1 my-4 p-4 rounded-xl bg-[#06080F] border border-white/10 font-mono text-[11px] text-emerald-400 overflow-y-auto space-y-1 select-text">
              <p className="text-[#6C7A9C]">// Fugo Launcher Process Supervisor</p>
              <p className="text-[#6C7A9C]">// Instance Directory: {showLogsInstance.game_dir}</p>
              <p className="text-[#6C7A9C]">// Game Version: {showLogsInstance.game_version} ({showLogsInstance.edition})</p>
              {(instanceLogs[showLogsInstance.id] ?? []).length > 0 ? (
                (instanceLogs[showLogsInstance.id] ?? []).map((entry, idx) => (
                  <p
                    key={idx}
                    className={
                      entry.level === "error"
                        ? "text-rose-400"
                        : entry.level === "warn"
                        ? "text-amber-300"
                        : "text-[#C5CCD8]"
                    }
                  >
                    [{entry.timestamp}] {entry.text}
                  </p>
                ))
              ) : (
                <>
                  <p className="text-[#8E96A8]">[{new Date().toLocaleTimeString()}] [Client thread/INFO]: Setting user: {activeAccount.username}</p>
                  <p className="text-emerald-400">[{new Date().toLocaleTimeString()}] [Client thread/INFO]: Backend engine: {showLogsInstance.edition === "rust" ? "Horizon (wgpu)" : "Java HotSpot"}</p>
                  <p className="text-[#8E96A8]">[{new Date().toLocaleTimeString()}] [Client thread/INFO]: Memory heap limit: {showLogsInstance.memory_max_mb} MB</p>
                  {runningInstances.includes(showLogsInstance.id) ? (
                    <p className="text-emerald-300 font-bold animate-pulse">● Waiting for process log output...</p>
                  ) : (
                    <p className="text-[#8E96A8]">• Process currently idle. Click "Play" to launch this instance.</p>
                  )}
                </>
              )}
            </div>

            <div className="flex items-center justify-between pt-2 border-t border-white/[0.08]">
              <span className="text-[10px] text-[#6C7A9C] font-mono">Status: {runningInstances.includes(showLogsInstance.id) ? "ACTIVE" : "IDLE"}</span>
              <button
                type="button"
                onClick={() => setShowLogsInstance(null)}
                className="px-4 py-1.5 rounded-lg bg-white/10 hover:bg-white/20 text-white text-xs font-semibold transition-colors cursor-pointer"
              >
                Close Logs
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
