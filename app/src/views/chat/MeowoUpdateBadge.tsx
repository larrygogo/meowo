import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { appAlert } from "../../confirm";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import type { UpdateStatus } from "../../useUpdate";

export function MeowoUpdateBadge() {
  const t = useT();
  const [update, setUpdate] = useState<{ status: UpdateStatus; version: string | null }>();
  useEffect(() => {
    const channel = new BroadcastChannel("meowo-update");
    channel.onmessage = ({ data }) => {
      if (data?.status) setUpdate(data);
    };
    channel.postMessage("request");
    return () => channel.close();
  }, []);

  if (!update) return null;
  const { status } = update;
  if (status !== "available" && status !== "downloading" && status !== "ready") return null;
  const tip = status === "ready" ? t.sticker.updateReady
    : status === "downloading" ? t.sticker.updateDownloading : t.sticker.updateAvailable;
  const openUpdater = () => invoke("open_update_window").catch((error) => {
    void appAlert(formatBackendError(error, t.locale), { title: t.about.checkUpdate });
  });
  return (
    <button type="button" className="ou-trigger ou-update" data-tip={tip} onClick={openUpdater}>
      <span aria-hidden="true">↑</span>
      Meowo {update.version ? `v${update.version}` : t.sticker.updateAvailable}
    </button>
  );
}
