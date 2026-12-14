import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { useRepos } from "../store/repos";
import { useT } from "../i18n/useT";

async function check(): Promise<Update | null> {
  const metadata = await invoke<ConstructorParameters<typeof Update>[0] | null>("check_for_updates");
  return metadata ? new Update(metadata) : null;
}

/**
 * Auto-update prompt (SPEC §M7). On startup it checks the configured GitHub
 * Releases endpoint; if a newer signed release exists it offers to download,
 * install and relaunch. Silently no-ops when the endpoint isn't configured yet
 * (placeholder OWNER/REPO) or the network is unavailable.
 */
export function UpdateBanner() {
  const t = useT();
  const setInfo = useRepos((s) => s.setInfo);
  const [update, setUpdate] = useState<Update | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    check()
      .then((u) => {
        if (alive && u) setUpdate(u);
        else if (u) void u.close().catch(() => undefined);
      })
      .catch(() => {
        /* no endpoint configured / offline — stay silent */
      });
    return () => {
      alive = false;
    };
  }, []);

  // Manual "Check for Updates…" from the native menu. Unlike the silent startup
  // check, this surfaces "up to date" / failure as an info toast.
  useEffect(() => {
    let active = true;
    const onCheck = () => {
      check()
        .then((u) => {
          if (!active) {
            if (u) void u.close().catch(() => undefined);
            return;
          }
          if (u) setUpdate(u);
          else setInfo(t("update.upToDate"));
        })
        .catch(() => { if (active) setInfo(t("update.checkFailed")); });
    };
    window.addEventListener("gitmage:check-update", onCheck);
    return () => {
      active = false;
      window.removeEventListener("gitmage:check-update", onCheck);
    };
  }, [setInfo, t]);

  useEffect(() => () => {
    if (update) void update.close().catch(() => undefined);
  }, [update]);

  if (!update) return null;

  async function install(u: Update) {
    setBusy(true);
    try {
      await u.downloadAndInstall();
      await relaunch();
    } catch {
      setBusy(false);
    }
  }

  return (
    <div className="update-banner">
      <span className="update-banner__msg">{t("update.available", { v: update.version })}</span>
      <button
        className="tbtn tbtn--primary"
        disabled={busy}
        onClick={() => install(update)}
      >
        {busy ? t("update.installing") : t("update.install")}
      </button>
    </div>
  );
}
