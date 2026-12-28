import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { openUrl } from "../api";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { LogicalSize } from "@tauri-apps/api/dpi";
import { getVersion } from "@tauri-apps/api/app";
import { useUpdate } from "../useUpdate";
import { useShowWhenReady } from "../useShowWhenReady";
import { useT } from "../i18n";
import { sessionsInterruptedByRestart } from "../updateRestart";
import { appConfirm } from "../confirm";
import logoUrl from "../../src-tauri/icons/128x128.png";
import { useEscClose } from "../hooks/useEscClose";
import { Icon } from "../icons/Icon";
import { icClose } from "../icons/glyphs";
import { busyProps } from "../busyButton";
import { updateKind } from "../updateChannel";

// 更新说明是 Markdown（release notes），按对话页同一套 ChatMarkdown 渲染，不另写解析。
// 懒加载：react-markdown 那一坨（对话窗本来就要用的公共 chunk）只在真有更新说明要显示时才取，
// 「检查中 / 已最新」这种一秒就关的窗口不为它多等；取回来之前先按原文显示。
const NotesMarkdown = lazy(() => import("./ChatMarkdown").then((m) => ({ default: m.ChatMarkdown })));

// 紧凑高度（检查中/已最新/失败：只有状态行+按钮）与增高高度（发现新版：带更新说明滚动区）。
// 与 Rust 侧 open_update_window_impl 的初始 inner_size 保持一致。
const COMPACT_H = 252;
const TALL_H = 500;
const WIN_W = 400;

// 软件更新窗口（label "updater"）：检查/下载/安装的唯一所有者。
// 主窗红点与设置页按钮只负责经 open_update_window 命令打开本窗口,
// 不再有跨窗口 trigger-update/update-failed 事件协议(旧协议曾致按钮死锁)。
export function Updater() {
  const t = useT();
  // 窗口以 visible:false 创建（window.rs），首帧渲染后再显示，消除打开瞬间的白框闪烁。
  useShowWhenReady();
  const { status, version, notes: rawNotes, rollback, progress, errorKind, download, cancelDownload, install, recheck } = useUpdate();
  const [current, setCurrent] = useState("");
  // 回到正式版时不展示目标版本的「更新内容」：那是正式版相对它上一版的新功能，对试用用户来说
  // 这次是拿掉试用功能，照常列出来会误导（redteam-2 问题 7）。
  const notes = rollback ? null : rawNotes;
  useEffect(() => {
    getVersion().then(setCurrent).catch(() => {});
  }, []);
  const close = () => getCurrentWindow().close().catch(() => {});
  // Esc = 「稍后」：关窗不打断下载（下载是后端进程级任务）。安装已经发起后 Esc 让位
  // （7S-2）：那几秒里关窗只会让用户以为自己取消掉了，实际安装器照常起来。
  useEscClose(() => { if (!installingRef.current) close(); });

  // 重启安装前先看有没有会话在跑：应用退出会收掉全部托管终端和对话进程（lib.rs on_before_exit），
  // 正在跑的 agent 会被当场杀掉——必须过一次危险确认，不能静默。查询失败不阻断更新（按无会话处理）。
  const [installing, setInstalling] = useState(false);
  // useEscClose 拿到的是挂载时的闭包，要读最新值只能过 ref。
  const installingRef = useRef(false);
  installingRef.current = installing;
  const confirmRestart = async (): Promise<number | null> => {
    const running = await sessionsInterruptedByRestart();
    if (running === 0) return 0;
    // 保留 danger：重启会当场杀掉这些运行中的会话。主按钮说后果（S-14）。
    const ok = await appConfirm(t.updater.restartConfirm(running), {
      title: t.updater.restart,
      danger: true,
      confirmLabel: t.updater.restart,
    });
    return ok ? running : null;
  };
  const runInstall = async () => {
    setInstalling(true);
    try {
      await install();
    } finally {
      setInstalling(false);
    }
  };
  const restartAndInstall = async () => {
    if (installing) return;
    setInstalling(true);
    try {
      if ((await confirmRestart()) !== null) await install();
    } finally {
      setInstalling(false);
    }
  };

  // 一键更新（2026-12-06 用户：「点击更新之后能够自动地安装好」）：原来要先「下载更新」、下完再点
  // 「重启并更新」。现在点一次就先确认、再下载，下完直接安装重启。确认放在下载前：人还在窗口前，
  // 下载那几分钟里走开也不会被一个确认框卡住。下载中途取消、失败都撤掉这个意图。
  const [autoInstall, setAutoInstall] = useState(false);
  const [confirming, setConfirming] = useState(false);
  // 记录下载前用户已经确认过的运行中会话数；下载完成后若会话增多，再确认一次以免静默中断新任务。
  const confirmedRunningRef = useRef(0);
  const cancellingRef = useRef(false);
  useEffect(() => {
    if (status !== "downloading") cancellingRef.current = false;
  }, [status]);
  const handleCancelDownload = () => {
    if (cancellingRef.current) return;
    cancellingRef.current = true;
    void cancelDownload().finally(() => {
      cancellingRef.current = false;
    });
  };
  const updateNow = async () => {
    if (confirming) return;
    setConfirming(true);
    try {
      const confirmed = await confirmRestart();
      if (confirmed === null) return;
      confirmedRunningRef.current = confirmed;
    } finally {
      setConfirming(false);
    }
    setAutoInstall(true);
    void download();
  };
  useEffect(() => {
    if (!autoInstall) return;
    if (status === "ready") {
      setAutoInstall(false);
      let alive = true;
      void (async () => {
        const running = await sessionsInterruptedByRestart();
        if (!alive) return;
        if (running > confirmedRunningRef.current) {
          const ok = await appConfirm(t.updater.restartConfirm(running), {
            title: t.updater.restart,
            danger: true,
            confirmLabel: t.updater.restart,
          });
          if (!alive || !ok) return;
        }
        await runInstall();
      })();
      return () => { alive = false; };
    } else if (status !== "downloading") {
      setAutoInstall(false);
    }
    // runInstall 每次渲染都是新函数，只按状态推进。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [status, autoInstall]);

  // 有更新说明可读时（发现新版/下载中）窗口增高，其余状态收回紧凑高度并保持居中。
  // Windows 上 resizable(false) 会把窗口 min/max 锁死成当前尺寸，程序化 setSize 也被钳住——
  // 必须先临时放开 resizable、改完尺寸立刻锁回，再重新居中。
  const tall = (status === "available" || status === "downloading" || status === "ready") && !!notes;
  useEffect(() => {
    const resize = async () => {
      const w = getCurrentWindow();
      await w.setResizable(true);
      await w.setSize(new LogicalSize(WIN_W, tall ? TALL_H : COMPACT_H));
      await w.setResizable(false);
      await w.center();
    };
    try {
      void resize().catch(() => {});
    } catch {
      /* 非 Tauri 环境（测试/浏览器） */
    }
  }, [tall]);

  // dev 专用:一键切换「有可用更新」mock(见 useUpdate 的 devMockUpdate),生产构建剔除。
  const MOCK_KEY = "meowo-mock-update";
  const toggleDevMock = () => {
    if (localStorage.getItem(MOCK_KEY)) localStorage.removeItem(MOCK_KEY);
    else localStorage.setItem(MOCK_KEY, "9.9.9");
    void recheck();
  };

  // 标题按版本类型说（updateChannel.ts）：试用版用户收到正式版要能看出是「转正」，不是又一个试用版。
  const kind = updateKind(version ?? "", current, rollback);
  const foundTitle =
    kind === "rollback" ? t.updater.foundRollback(version ?? "")
      : kind === "beta" ? t.updater.foundBeta(version ?? "")
      : kind === "promoted" ? t.updater.foundPromoted(version ?? "")
      : t.updater.found(version ?? "");

  return (
    <div className="updater">
      <div className="up-bar" data-tauri-drag-region>
        {import.meta.env.DEV && (
          <button className="up-devmock" onClick={toggleDevMock}>
            dev: 切换有更新预览
          </button>
        )}
        <button
          className="winclose"
          data-tip={t.settings.close}
          aria-label={t.settings.close}
          {...busyProps(installing, () => { if (!installingRef.current) close(); })}
        >
          <Icon glyph={icClose} size={14} />
        </button>
      </div>
      <div className={"up-body" + (tall ? "" : " up-compact")}>
        <div className="up-head">
          <img className="up-logo" src={logoUrl} width={48} height={48} alt="" />
          <div className="up-head-text">
            <div className="up-name">Meowo</div>
            <div className="up-cur">{t.updater.current(current || "—")}</div>
          </div>
        </div>

        {status === "checking" && <div className="up-status" role="status">{t.updater.checking}</div>}

        {status === "latest" && (
          <>
            <div className="up-status" role="status">{t.updater.latest}</div>
            <button className="sbtn" onClick={() => void recheck()}>{t.updater.recheck}</button>
          </>
        )}

        {status === "error" && (
          <>
            {/* role="status"：状态切换对读屏用户不可见，需 live region 播报。 */}
            <div className="up-status up-err" role="status">
              {errorKind === "download"
                ? t.updater.downloadFailed
                : errorKind === "install"
                  ? t.updater.installFailed
                  : t.updater.error}
            </div>
            {/* 重试动作按来源分：下载失败直接重下（checkedRef 仍在，不必重新检查），
                安装失败重走安装确认，只有检查失败才 recheck。 */}
            {errorKind === "download" ? (
              <button className="sbtn" {...busyProps(confirming, () => void updateNow())}>{t.updater.redownload}</button>
            ) : errorKind === "install" ? (
              <button className="sbtn" {...busyProps(installing, () => void restartAndInstall())}>{t.updater.retryInstall}</button>
            ) : (
              <button className="sbtn" onClick={() => void recheck()}>{t.updater.retry}</button>
            )}
            <button className="up-changelog" onClick={() => void openUrl("https://github.com/larrygogo/meowo/releases").catch(() => {})}>
              {t.updater.fullChangelog}
            </button>
          </>
        )}

        {(status === "available" || status === "downloading" || status === "ready") && (
          <>
            <div className="up-status up-new" role="status">{foundTitle}</div>
            {rollback && <div className="up-hint">{t.updater.rollbackHint}</div>}
            {notes && (
              <div className="up-notes">
                <div className="up-notes-title">{t.updater.notes}</div>
                {/* release notes 是 Markdown：此前按纯文本显示，「## 新功能」「- xxx」原样露出来，标题没有层次。
                    .chat-md 是 ChatMarkdown 的排版作用域（它自己不带外层容器）。 */}
                <div className="up-notes-body chat-md" data-testid="up-notes-body">
                  <Suspense fallback={<pre className="chat-md-plain">{notes}</pre>}>
                    <NotesMarkdown text={notes} />
                  </Suspense>
                </div>
              </div>
            )}
            {status === "available" ? (
              <button className="sbtn btn-primary" {...busyProps(confirming, () => void updateNow())}>{rollback ? t.updater.downloadStable : t.updater.download}</button>
            ) : status === "downloading" ? (
              <div className="up-dl">
                {/* progress 为 null 时总大小未知：indeterminate 进度条按 ARIA 规范不给 aria-valuenow。 */}
                <div
                  className={"up-prog" + (progress == null ? " up-prog-indet" : "")}
                  role="progressbar"
                  aria-label={t.updater.downloading}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={progress == null ? undefined : Math.round(progress)}
                >
                  <div className="up-prog-fill" style={{ width: `${progress ?? 100}%` }} />
                </div>
                <div className="up-status-dl">
                  {progress != null ? t.updater.downloadingPct(progress) : t.updater.downloading}
                </div>
                <div className="up-hint">{autoInstall ? t.updater.autoInstallHint : t.updater.restartHint}</div>
                {/* 下载可取消（S-13）：取消后回到「发现新版本」，可重新下载。
                    按钮排在最后，和「下载更新」同一个位置（三态按钮不跳）。正因为同位，双击「下载更新」的
                    第二下会落在它上面：连击的后几下（detail > 1）不算取消，免得刚开始下就被自己取消掉。 */}
                <button className="sbtn" onClick={(event) => { if (event.detail > 1) return; handleCancelDownload(); }}>{t.updater.cancelDownload}</button>
              </div>
            ) : (
              <>
                {/* 7S-2：按下「重启并更新」后到安装器真正起来有好几秒，此前这段时间界面
                    一动不动（按钮只是 disabled），像点空了。状态行与主按钮一起换成
                    进行态，「稍后」同时让位——那几秒里退出更新已经来不及了。 */}
                <div className="up-status" role="status">{installing ? t.updater.installing : t.updater.ready}</div>
                <div className="up-hint">{installing ? t.updater.installingHint : rollback ? t.updater.rollbackReadyHint : t.updater.readyHint}</div>
                {/* 「稍后」语义化关窗：此前关窗是唯一的推迟方式，但右上角 ✕ 读不出
                    「更新还在、随时可装」——并排给出两条路，主次分明。 */}
                <div className="up-actions">
                  {/* 回退时关窗就是放弃（回退包丢弃，见 lib.rs end_update_rollback），按钮叫「取消」而不是「稍后」。 */}
                  {!installing && <button className="sbtn" onClick={close}>{rollback ? t.updater.cancelRollback : t.updater.later}</button>}
                  <button className="sbtn btn-primary" {...busyProps(installing, () => void restartAndInstall())}>
                    {installing ? t.updater.installing : t.updater.restart}
                  </button>
                </div>
              </>
            )}
            {/* manifest 的 notes 缺失/过简时，完整改动去 Releases 看——想先读改动再决定的
                用户此前要绕道设置页才能找到这个链接。 */}
            <button className="up-changelog" onClick={() => void openUrl("https://github.com/larrygogo/meowo/releases").catch(() => {})}>
              {t.updater.fullChangelog}
            </button>
          </>
        )}
      </div>
    </div>
  );
}
