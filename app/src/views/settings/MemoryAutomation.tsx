import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useT } from "../../i18n";
import { formatBackendError } from "../../i18n/errors";
import { Switch } from "./widgets";

type Automation = {
  enabled: boolean;
  used: number;
  limit: number;
  failed: boolean;
  spaces: { hub: string; name: string; enabled: boolean }[];
};

export function MemoryAutomation() {
  const t = useT();
  const labels = t.settings.sharedMemory;
  const [state, setState] = useState<Automation>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    let active = true;
    invoke<Automation>("memory_automation").then(
      value => { if (active) setState(value); },
      reason => { if (active) setError(formatBackendError(reason, t.locale)); },
    );
    return () => { active = false; };
  }, [t.locale]);

  async function change(enabled: boolean, hub?: string) {
    setBusy(true);
    setError("");
    try {
      setState(await invoke<Automation>("memory_automation", { enabled, hub }));
    } catch (reason) {
      setError(formatBackendError(reason, t.locale));
    } finally {
      setBusy(false);
    }
  }

  return <>
    {state && <>
      <div className="row">
        <div className="row-text">
          <span className="row-label">{labels.auto}</span>
          <span className="row-desc">{labels.autoHint}</span>
          <span className="row-desc">{labels.today} {state.used}/{state.limit}</span>
        </div>
        <Switch label={labels.auto} checked={state.enabled} disabled={busy} onChange={() => void change(!state.enabled)} />
      </div>
      {state.spaces.map(space => <div className="row" key={space.hub}>
        <span className="row-text"><span className="row-label">{space.name}</span></span>
        <Switch label={space.name} disabled={busy || !state.enabled} checked={space.enabled}
          onChange={() => void change(!space.enabled, space.hub)} />
      </div>)}
    </>}
    {(error || state?.failed) && <div role="alert" className="row">{error || labels.failedAuto}</div>}
  </>;
}
