import { useEffect, useState, type ReactElement } from "react";
import { ipc, normalizeApiError } from "../lib/ipc";
import type { ApiError, BootstrapData } from "../lib/types";
import { playerStore, usePlayerStore } from "../stores/playerStore";

type Phase =
  | { kind: "loading" }
  | { kind: "ready"; data: BootstrapData }
  | { kind: "error"; error: ApiError };

/**
 * M1 shell: proves the Tauri host, SQLite startup path and minimum IPC work.
 * M2-D Phase 1 adds the player store subscription; full routes and player UI
 * are later phases.
 */
export function App(): ReactElement {
  const [phase, setPhase] = useState<Phase>({ kind: "loading" });
  const player = usePlayerStore();

  useEffect(() => {
    let cancelled = false;
    ipc
      .appBootstrap()
      .then((data) => {
        if (!cancelled) setPhase({ kind: "ready", data });
      })
      .catch((error: unknown) => {
        if (!cancelled) setPhase({ kind: "error", error: normalizeApiError(error) });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    const stop = playerStore.start();
    return stop;
  }, []);

  return (
    <main className="m1-shell">
      <h1>Lyrion</h1>
      <p className="m1-subtitle">M1 本地曲库基础设施 — 离线优先</p>
      {phase.kind === "loading" && (
        <p data-testid="bootstrap-status">正在连接后端…</p>
      )}
      {phase.kind === "error" && (
        <section role="alert" data-testid="bootstrap-status">
          <strong>后端初始化失败（{phase.error.code}）</strong>
          <p>{phase.error.message}</p>
        </section>
      )}
      {phase.kind === "ready" && (
        <section data-testid="bootstrap-status">
          <p>
            后端已就绪 · Lyrion {phase.data.app.version} · 契约版本{" "}
            {phase.data.apiVersion}
          </p>
          <ul>
            <li data-testid="root-count">曲库根：{phase.data.librarySummary.rootCount}</li>
            <li data-testid="track-count">可播放曲目：{phase.data.librarySummary.trackCount}</li>
            <li data-testid="provider-count">Provider：{phase.data.providers.length}</li>
            <li data-testid="playback-status">
              播放状态：{player.status === "ready" ? player.playback.status : phase.data.player.status}
            </li>
          </ul>
          <p className="m1-note">
            播放器、音频引擎、歌词、Navidrome 与插件系统尚未实现；扫描与曲库功能将在后续 M1 任务中接入。
          </p>
        </section>
      )}
    </main>
  );
}
