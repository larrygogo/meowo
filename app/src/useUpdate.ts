import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { cancelUpdateDownload, checkUpdate, downloadUpdate, getSettings, installDownloadedUpdate, type Settings } from "./api";

// "unknown"：本会话从未检查过（自动更新被关掉）。不能用 "latest" 顶替——那会让
// 「关于」页在从未联网确认的情况下显示「已是最新版本」，恰恰误导了最需要手动确认的用户。
export type UpdateStatus = "checking" | "unknown" | "latest" | "available" | "downloading" | "ready" | "error";
// error 的来源：检查/下载/安装三态文案与重试动作各不相同（下载失败可重新下载、安装失败
// 重试安装，都不必重新检查），此前三态混用一句「检查更新失败」。
export type UpdateErrorKind = "check" | "download" | "install";

/// 检查更新；对外暴露状态/版本/更新说明/进度，以及下载、安装和手动重检操作。
/// 非 Tauri 环境（测试/浏览器）或网络失败一律降级为 error，不抛错。
/// automatic=true 时服从设置里的自动更新开关，延迟检查并后台下载；安装始终由更新窗口确认。
export function useUpdate(options: { automatic?: boolean; delayMs?: number } = {}) {
  const { automatic = false, delayMs = 10_000 } = options;
  // automatic 模式的首个真实检查最早也在 delayMs（默认 10s）之后——初值若是 "checking"，
  // 「关于」页会顶着「检查中…」空转十秒（其实什么都没在查）。unknown = 尚未检查，只显示版本号。
  const [status, setStatus] = useState<UpdateStatus>(automatic ? "unknown" : "checking");
  const [version, setVersion] = useState<string | null>(null);
  // 新版本的更新说明（release notes，来自 updater manifest 的 notes 字段），无则 null。
  const [notes, setNotes] = useState<string | null>(null);
  // null = 总大小未知（响应无 Content-Length），UI 显示不带百分比的「下载中…」。
  const [progress, setProgress] = useState<number | null>(0);
  // status==="error" 时的来源（见 UpdateErrorKind）；离开 error 态即清。
  const [errorKind, setErrorKind] = useState<UpdateErrorKind | null>(null);
  // 本次检查结果是「回到正式版」的目标（后端回退模式，见 lib.rs update_rollback）。
  const [rollback, setRollback] = useState(false);
  const checkedRef = useRef(false);

  // 返回本次检查的结果状态（调用方拿结果不能依赖异步 state）。
  const recheck = useCallback(async (): Promise<UpdateStatus> => {
    setStatus("checking");
    setErrorKind(null);
    checkedRef.current = false;
    try {
      const up = await checkUpdate();
      if (up) {
        checkedRef.current = true;
        setVersion(up.version);
        setNotes(up.body?.trim() ? up.body : null);
        setRollback(up.rollback === true);
        setStatus(up.downloadState);
        return up.downloadState;
      }
      checkedRef.current = false;
      setRollback(false);
      setStatus("latest");
      return "latest";
    } catch {
      checkedRef.current = false;
      setErrorKind("check");
      setStatus("error");
      return "error";
    }
  }, []);

  const download = useCallback(async () => {
    if (!checkedRef.current) return;
    setStatus("downloading");
    setErrorKind(null);
    setProgress(0);
    try {
      const next = await downloadUpdate();
      // Meowo 自己取消的（关掉「接收试用版」后通道里没有可装版本）：检查结果已经给了状态，不覆盖。
      // 更新窗口不听 settings-changed，没有那次检查，自己重查一次（redteam-4 问题 F、G）。
      if (next === "superseded") {
        if (!automatic) void recheck();
        return;
      }
      setStatus(next);
    } catch (err) {
      console.error("[update] 下载失败：", err);
      setErrorKind("download");
      setStatus("error");
    }
  }, [automatic, recheck]);

  // 取消进行中的下载（S-13）：后端丢弃下载 future 并广播 update-download-cancelled，
  // 状态由该事件的监听统一落回 available（多窗口一致）。
  const cancelDownload = useCallback(async () => {
    try {
      await cancelUpdateDownload();
    } catch (err) {
      console.error("[update] 取消下载失败：", err);
    }
  }, []);

  const install = useCallback(async () => {
    try {
      await installDownloadedUpdate();
      const { relaunch } = await import("@tauri-apps/plugin-process");
      await relaunch();
    } catch (err) {
      console.error("[update] 安装失败：", err);
      setErrorKind("install");
      setStatus("error");
    }
  }, []);

  // 更新下载是后端进程级共享任务；每个窗口都订阅同一组事件，晚打开的更新窗口也能接续状态。
  useEffect(() => {
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    const register = (pending: Promise<() => void>) => {
      void pending.then((unlisten) => {
        if (disposed) {
          unlisten();
        } else {
          unlisteners.push(unlisten);
        }
      }).catch(() => {});
    };
    // 回退包（「回到正式版」）的下载事件也会广播到每个窗口：自动检查的窗口（主窗、设置页）不理会，
    // 它们从来不经手回退，跟着变成「更新已下载」只会留下点进去却「已是最新」的假状态（redteam-3 问题 B）。
    const ignore = (payload: unknown) =>
      automatic && typeof payload === "object" && payload !== null && (payload as { rollback?: boolean }).rollback === true;
    register(listen<{ downloaded: number; contentLength: number | null }>(
      "update-download-progress",
      ({ payload }) => {
        if (disposed || ignore(payload)) return;
        setStatus("downloading");
        const total = payload.contentLength ?? 0;
        setProgress(total === 0 ? null : Math.min(100, Math.round((payload.downloaded / total) * 100)));
      },
    ));
    register(listen("update-download-finished", ({ payload }) => {
      if (disposed || ignore(payload)) return;
      setProgress(100);
      setStatus("ready");
    }));
    register(listen("update-download-failed", ({ payload }) => {
      if (disposed || ignore(payload)) return;
      setErrorKind("download");
      setStatus("error");
    }));
    // 设置页点了「回到正式版」而更新窗口早已开着：后端换了检查模式，这边按新模式重查。
    // 只有更新窗口（非 automatic）听：回退模式只对更新窗口生效，主窗、设置窗跟着重查只会多发请求。
    if (!automatic) {
      register(listen("update-mode-changed", () => {
        if (disposed) return;
        void recheck();
      }));
    }
    register(listen<{ rollback?: boolean; superseded?: boolean } | null>("update-download-cancelled", ({ payload }) => {
      if (disposed || ignore(payload)) return;
      // superseded：Meowo 自己取消的（通道里没有可装版本了）。自动检查的窗口已由那次检查给出状态，不改回
      // 「发现新版本」；更新窗口（可能正在旁观别的窗口发起的下载）没做那次检查，重查一次，免得卡在「下载中」。
      if (payload?.superseded) {
        if (!automatic) void recheck();
        return;
      }
      // 取消 = 回到「发现新版本」：checkedRef 仍在，可立即重新下载。
      setProgress(0);
      setStatus("available");
    }));
    return () => {
      disposed = true;
      unlisteners.forEach((fn) => fn());
    };
  }, [automatic, recheck]);

  // 更新窗口/设置页沿用即时手动检查；主窗则服从“自动更新”设置并延迟启动网络请求。
  useEffect(() => {
    if (automatic) return;
    void recheck();
  }, [automatic, recheck]);

  useEffect(() => {
    if (!automatic) return;
    let disposed = false;
    let timer: number | undefined;
    let interval: number | undefined;
    let enabled: boolean | undefined;
    let channel: string | null | undefined;
    let unlisten: (() => void) | undefined;
    const run = () => {
      void recheck().then((next) => {
        if (!disposed && next === "available") void download();
      });
    };
    const applySettings = (settings: Settings) => {
      const nextChannel = settings.update_channel ?? null;
      // 只换了通道：立即按新通道重查一次，不等下一轮 12 小时。首次读设置（channel 仍是 undefined）不算。
      if (enabled === settings.auto_update_enabled) {
        if (channel !== undefined && channel !== nextChannel) {
          channel = nextChannel;
          if (enabled) run();
        }
        return;
      }
      channel = nextChannel;
      enabled = settings.auto_update_enabled;
      if (timer != null) window.clearTimeout(timer);
      if (interval != null) window.clearInterval(interval);
      if (!enabled) {
        // 关掉自动更新 = 没检查，不是「已是最新」。UI 对 unknown 只显示版本号。
        setStatus("unknown");
        return;
      }
      timer = window.setTimeout(() => {
        run();
        interval = window.setInterval(run, 12 * 60 * 60 * 1000);
      }, delayMs);
    };
    void getSettings()
      .then((settings) => {
        if (!disposed) applySettings(settings);
      })
      .catch(() => {
        if (!disposed) setStatus("error");
      });
    void listen<Settings>("settings-changed", ({ payload }) => {
      if (!disposed) applySettings(payload);
    })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {});
    return () => {
      disposed = true;
      if (timer != null) window.clearTimeout(timer);
      if (interval != null) window.clearInterval(interval);
      unlisten?.();
    };
  }, [automatic, delayMs, download, recheck]);

  return { status, version, notes, rollback, progress, errorKind, download, cancelDownload, install, recheck };
}
