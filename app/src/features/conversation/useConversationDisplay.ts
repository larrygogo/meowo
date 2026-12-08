import { useEffect, useState } from "react";
import { useSettingsEffect } from "../../hooks/useSettings";
import { REMOTE_PREFS_EVENT, remoteTurnFolding } from "../../remotePrefs";
import { remoteUi } from "../../remoteMode";

export function useStartingSlow(sessionId: number): boolean {
  const [startingSlow, setStartingSlow] = useState(false);
  useEffect(() => {
    setStartingSlow(false);
    if (sessionId >= 0) return;
    const timer = window.setTimeout(() => setStartingSlow(true), 8_000);
    return () => window.clearTimeout(timer);
  }, [sessionId]);
  return startingSlow;
}

export function useTurnFolding(): boolean {
  const [desktopFold, setDesktopFold] = useState(false);
  const [phoneFold, setPhoneFold] = useState(() => (remoteUi() ? remoteTurnFolding() : null));
  useSettingsEffect((settings) => setDesktopFold(settings.chat_fold_turns !== false));
  useEffect(() => {
    if (!remoteUi()) return;
    const sync = () => setPhoneFold(remoteTurnFolding());
    window.addEventListener(REMOTE_PREFS_EVENT, sync);
    return () => window.removeEventListener(REMOTE_PREFS_EVENT, sync);
  }, []);
  return phoneFold ?? desktopFold;
}
