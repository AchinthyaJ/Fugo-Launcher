import { useEffect, useState } from "react";
import { invoke, isTauri } from "@tauri-apps/api/core";
import Dropdown from "./Dropdown";

interface GameVersion {
  id: string;
  kind: string; // "release", "snapshot", "old_beta", "old_alpha"
  release_time: string;
}

interface Props {
  version: string;
  onChange: (version: string) => void;
}

/** Minecraft version picker for a Java Edition instance, backed by Mojang's version list. */
export default function GameVersionPicker({ version, onChange }: Props) {
  const [versions, setVersions] = useState<GameVersion[]>([]);
  const [showSnapshots, setShowSnapshots] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);

  useEffect(() => {
    if (!isTauri()) return;
    let cancelled = false;
    invoke<GameVersion[]>("list_game_versions")
      .then((list) => !cancelled && setVersions(list))
      .catch((err) => !cancelled && setLoadError(String(err)));
    return () => {
      cancelled = true;
    };
  }, []);

  const visible = versions.filter((v) => showSnapshots || v.kind === "release");

  return (
    <div>
      <div className="flex items-center justify-between mb-1">
        <label className="text-xs font-semibold text-[#8E96A8]">Minecraft Version</label>
        <label className="flex items-center gap-1.5 text-[10px] text-[#8E96A8] cursor-pointer select-none">
          <input
            type="checkbox"
            checked={showSnapshots}
            onChange={(e) => setShowSnapshots(e.target.checked)}
            className="accent-[#E86A17]"
          />
          <span>Show snapshots</span>
        </label>
      </div>
      <Dropdown
        ariaLabel="Minecraft version"
        value={version}
        onChange={onChange}
        options={[
          ...(version && !visible.some((v) => v.id === version) ? [{ value: version, label: `${version} (current)` }] : []),
          ...visible.map((v) => ({ value: v.id, label: v.kind === "release" ? v.id : `${v.id} (${v.kind})` })),
        ]}
      />
      {loadError && <p className="text-[11px] text-rose-400 mt-1">Could not load Minecraft versions: {loadError}</p>}
    </div>
  );
}
