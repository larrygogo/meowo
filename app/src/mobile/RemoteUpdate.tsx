import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import logoUrl from "../../src-tauri/icons/128x128@2x.png";
import { remoteHostAlive, remoteUpdateCheck, remoteUpdateStart, remoteUpdateStatus, type RemoteUpdateStatus } from "../api";
import { appConfirm } from "../confirm";
import { busyProps } from "../busyButton";
import { useT } from "../i18n";
import { formatBackendError } from "../i18n/errors";
import { updateKind } from "../updateChannel";
import { sessionsInterruptedByRestart } from "../updateRestart";

// 更新说明是 Markdown，和电脑上的更新窗口同一套 ChatMarkdown 渲染；懒加载，取回来前先按原文显示。
const NotesMarkdown = lazy(() => import("../views/ChatMarkdown").then((m) => ({ default: m.ChatMarkdown })));

/** 轮询间隔：下载进度一秒一跳够看，也不给电脑添负担。 */
const POLL_MS = 1000;
/** 安装器拉起后多久还连不上就不再干等：NSIS 静默安装加重启通常十几秒，慢盘也在一分钟内。 */
const RECONNECT_GIVE_UP_MS = 3 * 60 * 1000;
/** 确认新版本起来后停一下再刷新页面：让人看到「已更新到 vX」，不是页面突然闪一下。 */
const RELOAD_DELAY_MS = 1500;

type View =
  | { kind: "checking" }
  | { kind: "latest" }
  | { kind: "available"; version: string; notes: string | null }
  | { kind: "downloading"; version: string | null; pct: number | null }
  | { kind: "installing" }
  | { kind: "reconnecting" }
  | { kind: "done"; version: string }
  | { kind: "failed"; message: string; retry: "check" | "start" };

/** 后端失败原因 → 手机上的一句话。已知代码走专门文案，未知原因走映射或中性提示，不直拼原始错误串。 */
function failMessage(error: string | null | undefined, t: ReturnType<typeof useT>): string {
  if (!error) return t.remote.updateFailed;
  if (error.includes("update/rollback_in_progress")) return t.remote.updateRollbackBusy;
  if (error.includes("update/download_available")) return t.remote.updateCancelled;
  if (error.includes("update/download_superseded")) return t.remote.updateGone;
  if (error.includes("update/stalled")) return t.updater.downloadFailed;
  const formatted = formatBackendError(error, t.locale);
  if (formatted && formatted !== error && !/Error:/i.test(formatted)) return formatted;
  return t.remote.updateFailed;
}

/**
 * 手机设置 › 软件更新（2026-12-06 用户：「希望在手机上也能够点击更新，然后远程把这个更新好」）。
 *
 * 打开就检查（同 iOS 软件更新页）；有新版点「更新并重启」→ 有运行中的会话先确认 → 电脑那边下载、
 * 安装、重启，这里每秒拉一次进度。安装器起来后电脑上的服务会断一阵，断开期间显示「正在等…重新连上」，
 * 连上后版本号变了就刷新整页：手机页的静态资源是电脑上那个 Meowo 发的，不刷新还是旧版页面。
 */
const reloadPage = () => window.location.reload();

export function RemoteUpdatePanel({ reload = reloadPage }: { reload?: () => void } = {}) {
  const t = useT();
  const [current, setCurrent] = useState("");
  const [view, setView] = useState<View>({ kind: "checking" });
  const [starting, setStarting] = useState(false);
  const pollRef = useRef<number | undefined>(undefined);
  const alive = useRef(true);

  const learnCurrent = setCurrent;
  // reload 走 ref、不进 follow 的依赖：调用方传个内联函数（每次渲染都是新的）也不会让打开时的
  // 「查状态 → 检查」反复重跑。2026-12-06 用户实拍：默认值写成内联箭头函数，页面一打开就循环检查、一直闪。
  const reloadRef = useRef(reload);
  reloadRef.current = reload;

  const stopPolling = () => {
    if (pollRef.current !== undefined) window.clearInterval(pollRef.current);
    pollRef.current = undefined;
  };

  /** 跟着电脑上的进度走。`base` 是开始更新前电脑上的版本，重连后版本变了即成功。 */
  const follow = useCallback((base: string) => {
    if (!alive.current) return;
    stopPolling();
    let installingSince: number | null = null;
    let target: string | null = null;
    const finish = (version: string) => {
      stopPolling();
      learnCurrent(version);
      setView({ kind: "done", version });
      try {
        sessionStorage.setItem("meowo.remote.updated", JSON.stringify({ updatedTo: version, returnTo: "update" }));
      } catch { /* 隐私模式忽略 */ }
      window.setTimeout(() => reloadRef.current(), RELOAD_DELAY_MS);
    };
    const tick = async () => {
      let s: RemoteUpdateStatus;
      try {
        s = await remoteUpdateStatus();
      } catch {
        // 安装器拉起后电脑上的服务断开是预期的：等它回来。之前就断（网络抖动）也接着等，下一跳再看。
        if (!alive.current || installingSince === null) return;
        // 电脑已经回来了、只是装上的版本没有这条命令（2026-12-06 实测：从带本功能的本地包更新到 beta.3，
        // 手机停在「正在等…重新连上」直到超时）。用每个版本都有的 host_os 探一下，应答了就当重启完成，刷新整页。
        const back = await remoteHostAlive().then(() => true, () => false);
        if (!alive.current) return;
        if (back && target) {
          finish(target);
          return;
        }
        if (Date.now() - installingSince > RECONNECT_GIVE_UP_MS) {
          stopPolling();
          setView({ kind: "failed", message: t.remote.updateReconnectTimeout, retry: "check" });
        } else {
          setView({ kind: "reconnecting" });
        }
        return;
      }
      if (!alive.current) return;
      if (s.current !== base) {
        finish(s.current);
        return;
      }
      if (s.version) target = s.version;
      switch (s.phase) {
        case "checking":
          setView({ kind: "checking" });
          return;
        case "downloading":
          setView({
            kind: "downloading",
            version: s.version,
            pct: s.total ? Math.min(100, Math.round((s.downloaded / s.total) * 100)) : null,
          });
          return;
        case "installing":
          installingSince ??= Date.now();
          setView({ kind: "installing" });
          return;
        case "latest":
          stopPolling();
          setView({ kind: "latest" });
          return;
        case "failed":
          stopPolling();
          setView({ kind: "failed", message: failMessage(s.error, t), retry: "start" });
          return;
        case "idle":
          // 装过了却还是旧版本、电脑上的更新状态也清空了：安装器没装成（比如被杀软拦了）。
          if (installingSince !== null) {
            stopPolling();
            setView({ kind: "failed", message: t.updater.installFailed, retry: "start" });
          }
          return;
      }
    };
    void tick();
    pollRef.current = window.setInterval(() => void tick(), POLL_MS);
  }, [learnCurrent, t]);

  const check = useCallback(async () => {
    setView({ kind: "checking" });
    try {
      const r = await remoteUpdateCheck();
      if (!alive.current) return;
      learnCurrent(r.current);
      setView(r.available
        ? { kind: "available", version: r.available, notes: r.body?.trim() ? r.body.trim() : null }
        : { kind: "latest" });
    } catch (e) {
      // 检查失败几乎都是连不上 GitHub（后端已经重试过两次）：说「检查更新失败」，不把插件的英文原文
      // 「Could not fetch a valid release JSON…」摆给用户（2026-12-06 用户实拍）。回到正式版进行中这种
      // 有明确原因的照常说原因。
      const raw = String(e);
      if (alive.current) {
        setView({ kind: "failed", message: raw.includes("update/") ? failMessage(raw, t) : t.updater.error, retry: "check" });
      }
    }
  }, [learnCurrent, t]);

  // 打开时先看电脑上是不是已经在更新（另一台手机点过、或刚才离开了这页）：在更新就接着看进度，没有才去检查。
  useEffect(() => {
    alive.current = true;
    void remoteUpdateStatus()
      .then((s) => {
        if (!alive.current) return;
        learnCurrent(s.current);
        if (s.phase === "checking" || s.phase === "downloading" || s.phase === "installing") follow(s.current);
        else void check();
      })
      .catch(() => { if (alive.current) void check(); });
    return () => {
      alive.current = false;
      stopPolling();
    };
  }, [check, follow, learnCurrent]);

  const start = async () => {
    if (starting) return;
    setStarting(true);
    try {
      const running = await sessionsInterruptedByRestart();
      if (running > 0) {
        const ok = await appConfirm(t.updater.restartConfirm(running), {
          title: t.remote.updateNow,
          danger: true,
          confirmLabel: t.remote.updateNow,
        });
        if (!ok) return;
      }
      await remoteUpdateStart();
      follow(current);
    } catch (e) {
      setView({ kind: "failed", message: failMessage(String(e), t), retry: "start" });
    } finally {
      if (alive.current) setStarting(false);
    }
  };

  // 有新版时状态签按版本类型说（同电脑上的更新窗口，updateChannel.ts）。
  const chipFor = (version: string) => {
    const kind = updateKind(version, current, false);
    return kind === "beta" ? t.remote.updateChipBeta
      : kind === "promoted" ? t.remote.updateChipPromoted
        : t.remote.updateChipNew;
  };
  const target = view.kind === "available" || view.kind === "downloading" ? view.version
    : view.kind === "done" ? view.version : null;

  return (
    <div className="remote-update">
      <img className="remote-update-logo" src={logoUrl} width={88} height={88} alt="" />
      <div className="remote-update-name">{target ? `Meowo ${target}` : "Meowo"}</div>
      <div className="remote-update-ver" role="status">
        {view.kind === "downloading"
          ? (view.pct != null ? t.updater.downloadingPct(view.pct) : t.updater.downloading)
          : view.kind === "installing" ? t.remote.updateInstalling
            : view.kind === "reconnecting" ? t.remote.updateReconnecting
              : view.kind === "available" ? t.remote.updateFrom(current)
                : current}
      </div>

      {view.kind === "checking" && <div className="remote-update-chip">{t.updater.checking}</div>}
      {view.kind === "latest" && <div className="remote-update-chip is-ok">{t.updater.latest}</div>}
      {view.kind === "available" && <div className="remote-update-chip is-new">{chipFor(view.version)}</div>}
      {view.kind === "done" && <div className="remote-update-chip is-ok">{t.remote.updateDone(view.version)}</div>}
      {view.kind === "failed" && <div className="remote-update-err" role="alert">{view.message}</div>}

      {view.kind === "downloading" && (
        <div
          className={"up-prog remote-update-prog" + (view.pct == null ? " up-prog-indet" : "")}
          role="progressbar"
          aria-label={t.updater.downloading}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={view.pct ?? undefined}
        >
          <div className="up-prog-fill" style={{ width: `${view.pct ?? 100}%` }} />
        </div>
      )}

      {view.kind === "available" && view.notes && (
        <div className="remote-update-notes chat-md">
          <Suspense fallback={<pre className="chat-md-plain">{view.notes}</pre>}>
            <NotesMarkdown text={view.notes} />
          </Suspense>
        </div>
      )}

      <div className="remote-update-foot">
        {view.kind === "available" && (
          <>
            <button type="button" className="remote-update-btn" {...busyProps(starting, () => void start())}>
              {t.remote.updateNow}
            </button>
            <div className="remote-update-hint">{t.remote.updateNowHint}</div>
          </>
        )}
        {(view.kind === "downloading" || view.kind === "installing" || view.kind === "reconnecting") && (
          <div className="remote-update-hint">{t.remote.updateProgressHint}</div>
        )}
        {view.kind === "latest" && (
          <button type="button" className="remote-update-btn is-quiet" onClick={() => void check()}>
            {t.updater.recheck}
          </button>
        )}
        {view.kind === "failed" && (
          <button
            type="button"
            className="remote-update-btn is-quiet"
            {...busyProps(starting, () => void (view.retry === "start" ? start() : check()))}
          >
            {t.updater.retry}
          </button>
        )}
      </div>
    </div>
  );
}
