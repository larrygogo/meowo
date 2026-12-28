import { PromptInput } from "../../features/composer/PromptInput";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { open } from "@tauri-apps/plugin-dialog";
import { ATTACHMENT_LIMIT, mergeAttachments, pickAttachments, uploadFailureText, uploadFiles } from "../../features/composer/attachmentUpload";
import { useImageAnnotation } from "../../features/composer/useImageAnnotation";
import { ImageAnnotator } from "./ImageAnnotator";
import { itemDelete, type AgentId, type LiveSession, type QueuedPromptDto, agentName, getSessionAdminPage, listSubdirectories, pinWorkspace, promptQueueOrphans, promptQueueRestoreOrphan } from "../../api";
import { type Attachment, attachmentOf, loadStoredNewSessionDraft, saveStoredNewSessionDraft } from "./drafts";
import { appConfirm } from "../../confirm";
import { useItemDraftAutosave } from "../../features/items/useItemDraftAutosave";
import { formatBackendError } from "../../i18n/errors";
import { remoteUi } from "../../remoteMode";
import { useRemotePhone } from "./useMediaQuery";
import { AttachmentTiles } from "./AttachmentTiles";
import { AddMenu } from "./AddMenu";
import { addFilesEntry } from "../../features/composer/addMenuEntries";
import { fmtShortAgo } from "../sticker/helpers";
import { agentAssets, tintStyle } from "../../providers";
import { normalizePath, pathKey } from "../../paths";
import { PillSelect } from "./PillSelect";
import { AgentNameButton, DirBrowseSheet, ProjectChips, WorkspaceSheet } from "./NewSessionPhone";
import { focusAfterRemoval } from "./focusAfterRemoval";
import { modeIconGlyph, modeIconName, permissionTierGlyph } from "./modeIcon";
import { initialChoice, launchChoiceName, launchChoiceSub, modeChoiceViews, modelChoiceRows, planToggle } from "./modeChoices";
import { AgentAppIcon } from "./AgentAppIcon";
import { modelDisplayLabel } from "./modelLabels";

import { useT } from "../../i18n";
import { enterIntent } from "../../features/composer/promptKeys";
import { useNewSessionForm } from "../useNewSessionForm";
import { WorkspacePicker } from "./WorkspacePicker";
import { openWorkspaceEditor } from "../../workspaces";
import { useSettingsEffect } from "../../hooks/useSettings";
import { Icon } from "../../icons/Icon";
import { icArrowUp, icShield, icTerminalBox } from "../../icons/glyphs.chat";
import { icChat, icClose, icPlus } from "../../icons/glyphs";
import { openSettingsAt } from "../../settingsNav";
import { busyProps } from "../../busyButton";

/// 对话窗里的新建会话页（对照 Kimi Code：新建会话不弹窗，主区就地换成一个输入框，
/// 上方是工作区选择，下面一排 Agent / 启动选项的小下拉，写下第一句话发出去就开聊）。
/// 表单逻辑在 useNewSessionForm，这里只管长相与「第一句话」。

/** 「最近会话」列几条（对照 Kimi 新建页输入框下的最近会话，更多去会话管理页）。 */
const RECENT_LIMIT = 5;

import { type NewSessionPrefill } from "./useMainPages";

export function NewSessionPage({ prefill, dropped, onLaunched, onDraftDeleted, onOpenSession, onMoreSessions, onClose }: {
  prefill: NewSessionPrefill;
  /** 点「最近会话」里的一条：直接回到那条会话接着聊。 */
  onOpenSession?: (sessionId: number) => void;
  /** 「查看更多」：去会话管理页，预选当前工作区。 */
  onMoreSessions?: (cwd: string) => void;
  /** 拖进窗口的路径（nonce 区分同一组路径的两次拖入）。文件夹设为工作区，文件加为附件。 */
  dropped?: { paths: string[]; nonce: number } | null;
  /** 关掉新建页（手机顶栏的 ×）。桌面靠侧栏选会话让位，不传。 */
  onClose?: () => void;
  /** 启动成功：临时负 id、用的 agent、第一句话（可为空）及粘进来的附件。 */
  onLaunched: (tempId: number, provider: AgentId, message: string, attachments: Attachment[], itemId?: number) => void;
  /** 删除当前正在编辑的草稿后回调（关闭草稿编辑态并刷新列表）。 */
  onDraftDeleted?: () => void;
}) {
  const t = useT();
  const remote = remoteUi();
  // 手机紧凑视口走拇指区全屏排布；桌面浏览器开远程页保留桌面内联新建页，仅对宿主受限能力按 remote 门控。
  const phone = useRemotePhone();
  const [browsing, setBrowsing] = useState(false);
  const [allDirsOpen, setAllDirsOpen] = useState(false);
  const [initialDraft] = useState(loadStoredNewSessionDraft);
  const prefillCwd = normalizePath(prefill.cwd ?? "");
  const hasItemPrefill = prefill.initialPrompt != null || (prefill.initialAttachments?.length ?? 0) > 0;
  // 正文和附件是写给某个工作区的：带别的工作区预填打开（如工作区菜单里的「新建会话」）时不恢复，
  // 也不拿这页的空输入框覆盖它，回到原工作区或不带预填打开时还在（PR #287 审查）。
  const [restoreText] = useState(() => !hasItemPrefill && (!prefillCwd || (initialDraft !== null && pathKey(initialDraft.promptCwd) === pathKey(prefillCwd))));
  const form = useNewSessionForm(prefillCwd, (prefill.provider ?? null) as AgentId | null, initialDraft);
  const { cwd, setCwd, provider, setProvider, recent, hooks, busy, phase, repairing, error, setError, agents, avail, opts, setOpts,
    activeProfiles, relayPins, relaySwitch, pickApiModel, loginOperations, swappedFrom, launchOptions, warn, needLogin, cliDefaults, effort, modelCatalog, uncertainModels, modelCatalogReady, dynamicChoices,
    surface, setSurface, supportsChat, switcher, loginFocusTick, otherLoggedInProvider, hasOtherAccount } = form;
  // 账号只有一个模型时也能调思考等级。模型由账号固定，思考等级只作用于这次启动。
  const apiSwitch = relaySwitch[provider];
  const pinnedTip = (pinned: string) => apiSwitch ? (remote ? t.newSession.launchOption.model : t.newSession.relayAccountModel) : t.newSession.relayPinnedModel(pinned);
  const pinnedValue = (pinned: string) => apiSwitch || switcher ? pinned : "";
  const accountName = switcher?.chosen?.account ?? activeProfiles[provider];
  const pinnedOptions = (pinned: string) => (apiSwitch?.models ?? [pinned]).map((model) => {
    const label = modelDisplayLabel(model, modelCatalog.find((entry) => entry.relay && entry.id === model)?.label);
    return { value: pinnedValue(model), label, short: label };
  });
  const [message, setMessage] = useState(
    hasItemPrefill ? (prefill.initialPrompt ?? "") : restoreText ? initialDraft?.prompt ?? "" : "",
  );
  // 粘进来的截图/文件（用户反馈：新建页粘不了图，只能等会话起来再贴一次）。和对话页同一套
  // 落盘与附件形状，发出去后交给对话页的发送通道，原生贴图 / 附路径降级都在那边。
  const [attachments, setAttachments] = useState<Attachment[]>(
    hasItemPrefill
      ? (prefill.initialAttachments ?? [])
      : restoreText ? initialDraft?.attachments ?? [] : [],
  );
  const [blankText] = useState(() => ({ message, attachments }));
  // 没恢复草稿正文的这页，用户动过输入框之后才接管草稿里的正文。
  const ownsTextRef = useRef(restoreText);
  const draftId = prefill.draftItem ? prefill.itemId ?? null : null;
  const isDraftMode = draftId != null;
  const autosave = useItemDraftAutosave({
    itemId: draftId, context: prefill.itemContext ?? "", message, attachments,
    untitled: t.items.draftUntitled, onError: (err) => setError(formatBackendError(err, t.locale)),
  });
  useEffect(() => {
    // 编辑已有草稿时改动存回那条草稿，不能占用新建页自己的这一份，否则那边没写完的内容会被盖掉。
    if (isDraftMode) return;
    if (!ownsTextRef.current && message === blankText.message && attachments === blankText.attachments) return;
    ownsTextRef.current = true;
    saveStoredNewSessionDraft({ prompt: message, attachments, promptCwd: cwd });
  }, [message, attachments, cwd, blankText, isDraftMode]);
  const [orphans, setOrphans] = useState<QueuedPromptDto[]>([]);
  useEffect(() => {
    promptQueueOrphans().then((items) => setOrphans(Array.isArray(items) ? items : [])).catch(() => {});
  }, []);
  const restoreOrphan = async (item: QueuedPromptDto) => {
    const merged = mergeAttachments(attachmentsRef.current, item.draft.attachments.map(file => attachmentOf(file.path)));
    if (merged.overflow) return setError(t.chat.attachmentLimit(ATTACHMENT_LIMIT));
    const prompt = [message, item.draft.prompt].filter(Boolean).join("\n\n");
    if (!isDraftMode && !saveStoredNewSessionDraft({ prompt, promptCwd: cwd, attachments: merged.next })) return setError(t.chat.saveDraftFailed);
    setMessage(prompt);
    setAttachments(merged.next);
    setOrphans((current) => current.filter((entry) => entry.id !== item.id));
    await promptQueueRestoreOrphan(item.sessionId, item.id).catch(() => setError(t.chat.saveDraftFailed));
    textRef.current?.focus();
  };
  // 还在落盘的粘贴数：大截图写盘要一会儿，「Ctrl+V 紧接回车」会在图回来之前就把会话发出去，
  // 图静默丢掉（做空复现）。落盘期间先不让发。
  const [savingDraft, setSavingDraft] = useState(false);
  const [pasting, setPasting] = useState(0);
  const isChildMode = prefill.itemId != null && prefill.itemRole === "child";
  const textRef = useRef<HTMLTextAreaElement>(null);
  const wsWrapRef = useRef<HTMLDivElement>(null);
  const goInstallBtnRef = useRef<HTMLButtonElement>(null);
  const loginBtnRef = useRef<HTMLButtonElement>(null);
  const repairHooksBtnRef = useRef<HTMLButtonElement>(null);
  const openWorkspacePicker = () => wsWrapRef.current?.querySelector<HTMLButtonElement>(".nsp-ws-btn")?.click();
  const phoneRef = useRef(phone);
  phoneRef.current = phone;
  // 打开即可打字：若此时已有弹窗开着则不抢弹窗焦点；手机不抢焦点以免弹出软键盘遮住半屏。
  useEffect(() => {
    if (phoneRef.current || document.querySelector('[role="dialog"], [aria-modal="true"]')) return;
    textRef.current?.focus();
  }, []);
  // 登录成功后把焦点还给输入框。
  useEffect(() => {
    if (loginFocusTick > 0 && !phone) textRef.current?.focus();
  }, [loginFocusTick, phone]);

  useEffect(() => {
    if (!dropped || dropped.paths.length === 0) return;
    let cancelled = false;
    // 拖拽只给路径不说类型：能列子目录的才是文件夹。文件夹照旧设为工作区（对照 Kimi），
    // 文件加为附件——此前拖文件进来只会报「不是文件夹」，新建页又没有别的加附件入口（用户反馈 2026-12-06）。
    void Promise.all(dropped.paths.map((path) => listSubdirectories(path).then(() => true, () => false))).then((isDir) => {
      if (cancelled) return;
      const folder = dropped.paths.find((_, index) => isDir[index]);
      if (folder) { setCwd(normalizePath(folder)); setError(null); }
      addPaths(dropped.paths.filter((_, index) => !isDir[index]));
    });
    return () => { cancelled = true; };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- 只由一次新的拖入驱动
  }, [dropped?.nonce]);

  // 这个工作区最近的几条会话（对照 Kimi）：想做的事往往接着某条旧会话做更合适，
  // 新建前顺手给出来，免得同一件事开出好几条会话。换工作区跟着换。
  const [recentSessions, setRecentSessions] = useState<{ cwd: string; items: LiveSession[]; total: number } | null>(null);
  useEffect(() => {
    const dir = cwd.trim();
    if (!dir || !onOpenSession) { setRecentSessions(null); return; }
    let alive = true;
    // 输入时每个字都会改 cwd：稍等一下再查，选目录 / 点最近项是一次到位的。
    const timer = window.setTimeout(() => {
      getSessionAdminPage({ workspaces: [dir], status: "all", updatedBeforeDays: null, page: 0, pageSize: RECENT_LIMIT })
        .then((page) => { if (alive) setRecentSessions({ cwd: dir, items: page.items, total: page.total }); })
        .catch(() => { if (alive) setRecentSessions(null); });
    }, 200);
    return () => { alive = false; window.clearTimeout(timer); };
  }, [cwd, onOpenSession]);

  async function pickFolder() {
    try {
      const picked = await open({ directory: true });
      if (typeof picked === "string") { setCwd(normalizePath(picked)); setError(null); }
    } catch (e) {
      setError(formatBackendError(e, t.locale));
    }
  }

  async function deleteCurrentDraft() {
    if (draftId == null || savingDraft || busy) return;
    const ok = await appConfirm(t.items.deleteConfirmBody, {
      title: t.items.deleteConfirmTitle,
      danger: true,
      confirmLabel: t.items.deleteItem,
    });
    if (!ok) return;
    setSavingDraft(true);
    setError(null);
    try {
      await autosave.pause();
      await itemDelete(draftId);
      onDraftDeleted?.();
    } catch (err) {
      autosave.resume();
      setError(formatBackendError(err, t.locale));
    } finally {
      setSavingDraft(false);
    }
  }

  async function submit() {
    if (pasting > 0 || savingDraft) return;
    if (!cwd.trim()) {
      setError(t.newSession.workspaceRequired);
      if (!phone) openWorkspacePicker();
      return;
    }
    // 发出去前把还没存回的改动写进草稿，主线标题、附件与第一句话保持一致。
    if (draftId != null) {
      setSavingDraft(true);
      try {
        await autosave.flush();
      } catch (err) {
        setError(formatBackendError(err, t.locale));
        return;
      } finally {
        setSavingDraft(false);
      }
    }
    const launched = await form.launch();
    // 失败时按原因把焦点移到对应的操作按钮，没有明确动作按钮再回输入框。
    if (!launched) {
      window.setTimeout(() => {
        if (avail?.length === 0 && goInstallBtnRef.current) goInstallBtnRef.current.focus();
        else if (needLogin && loginBtnRef.current) loginBtnRef.current.focus();
        else if (warn && repairHooksBtnRef.current) repairHooksBtnRef.current.focus();
        else if (!cwd.trim()) openWorkspacePicker();
        else textRef.current?.focus();
      }, 0);
      return;
    }
    // 启动成功会清草稿；这页没碰过的、写给别的工作区的正文和附件放回去，不跟着这条会话一起清掉。
    if (!ownsTextRef.current && initialDraft && (initialDraft.prompt || initialDraft.attachments.length > 0)) {
      saveStoredNewSessionDraft({ prompt: initialDraft.prompt, attachments: initialDraft.attachments, promptCwd: initialDraft.promptCwd });
    }
    // 旧后端桌面命令不回临时 id（null）：会话照样起来、reveal 照样切过去，只是第一句话
    // 没法记到它身上——放回输入框不现实（页面随即关掉），宁可不清空让用户看见。
    if (launched?.tempId != null) {
      const itemId = prefill.itemId;
      if (itemId != null) onLaunched(launched.tempId, provider, message.trim(), attachments, itemId);
      else onLaunched(launched.tempId, provider, message.trim(), attachments);
    }
  }

  // 加附件与对话页同一条流水线（features/composer/attachmentUpload）：同一个上限、同样的手机照片压缩，
  // 超出或落盘失败都要说出来，不能无声丢掉。
  const attachmentsRef = useRef(attachments);
  attachmentsRef.current = attachments;
  const addAttachments = (added: Attachment[], overLimit = false) => {
    const { next, overflow } = mergeAttachments(attachmentsRef.current, added);
    if (overflow || overLimit) setError(t.chat.attachmentLimit(ATTACHMENT_LIMIT));
    if (next.length === attachmentsRef.current.length) return;
    attachmentsRef.current = next;
    setAttachments(next);
  };
  const mountedRef = useRef(true);
  useEffect(() => { mountedRef.current = true; return () => { mountedRef.current = false; }; }, []);
  const { annotating, annotate, closeAnnotation, finishAnnotation, dropNotes } = useImageAnnotation({
    t, setAttachments, attachmentsRef, setPrompt: setMessage, promptInputRef: textRef,
    isCurrentOperation: () => mountedRef.current, onError: setError,
  });
  // 挂到 body：弹层只把同级元素设成不可操作，留在页内会漏掉侧栏。
  const annotator = annotating && createPortal(
    <ImageAnnotator key={annotating.path} path={annotating.path} label={annotating.label} initialBoxes={annotating.initialBoxes}
      onDone={(result) => void finishAnnotation(result)} onClose={closeAnnotation} />,
    document.body,
  );
  /** 电脑上选的、拖进来的文件：本来就有路径，不用像粘贴那样先落盘。 */
  const addPaths = (paths: string[]) => addAttachments(paths.map(attachmentOf));

  /// 输入框左下角的「+」（与对话页同一个按钮）。新建页原先只能粘贴，而手机浏览器长按粘贴只给文字、
  /// 给不了图片，手机上就完全加不了附件（用户反馈 2026-12-06）。
  const chooseFiles = async () => {
    const picked = await pickAttachments(t);
    if ("files" in picked) {
      if (picked.files.length > 0) await pasteFiles(picked.files);
      return;
    }
    addPaths(picked.paths);
    textRef.current?.focus();
  };

  const pasteFiles = async (files: File[]) => {
    setPasting((count) => count + 1);
    const { fresh, failed, overLimit } = await uploadFiles(files);
    setPasting((count) => count - 1);
    if (failed !== undefined) setError(uploadFailureText(t, failed));
    addAttachments(fresh, overLimit && failed === undefined);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    // 回车规则与对话页同一份（输入法选词、手机触屏换行都不启动；Ctrl/⌘+Enter 启动）。
    if (enterIntent(event)) {
      event.preventDefault();
      void submit();
    }
  };

  // 预填的目录（卡片菜单「在此工作区新建」）可能不在最近列表里，补在最前面。
  // 固定的常用工作区：下拉里单列「已固定」一节；固定 / 取消后 settings-changed 广播回来即刷新。
  const [pinnedWorkspaces, setPinnedWorkspaces] = useState<readonly string[]>([]);
  useSettingsEffect((s) => setPinnedWorkspaces(s.pinned_workspaces ?? []));
  const dirs = cwd && !recent.some((dir) => pathKey(dir) === pathKey(cwd)) ? [cwd, ...recent] : recent;

  const orphansBlock = orphans.length > 0 && (
        <section className="nsp-orphans" aria-label={t.newSession.orphanedQueue}>
          <span>{t.newSession.orphanedQueue}</span>
          {orphans.map((item) => <div key={item.id} className="nsp-orphan">
            <span>{item.draft.prompt || t.chat.queuedAttachmentOnly}</span>
            <button type="button" className="nsp-note-btn" onClick={() => void restoreOrphan(item)}>{t.newSession.orphanedRestore}</button>
          </div>)}
        </section>
  );
  // 打开方式：对话或 CLI，默认按设置，这里临时改只管这一次（做法取自 Orca 新建选择器的
  // 「以对话打开 / 在终端打开」）。不支持对话的那家锁在 CLI，悬停写原因。它定的是会话本身、不是这条消息，
  // 所以不放输入框底栏（2026-12-04 用户实拍要求挪上来）：桌面在目录那一行，手机在中间和 worktree 开关并排。
  const surfacePill = avail && avail.length > 0 && (
    <PillSelect
      testId="nsp-surface"
      variant="mode"
      icon={<Icon glyph={surface === "chat" ? icChat : icTerminalBox} size={14} />}
      label={t.newSession.surface}
      tip={supportsChat ? t.newSession.surface : t.newSession.surfaceCliOnly(agentName(agents ?? [], provider))}
      disabled={!supportsChat}
      value={surface}
      options={[
        { value: "chat" as const, label: t.newSession.surfaceChat, desc: t.newSession.surfaceChatDesc, icon: <Icon glyph={icChat} size={14} /> },
        { value: "terminal" as const, label: t.newSession.surfaceCli, desc: t.newSession.surfaceCliDesc, icon: <Icon glyph={icTerminalBox} size={14} /> },
      ]}
      onChange={setSurface}
    />
  );
  const composer = (
        <div className={"nsp-composer" + (busy ? " is-busy" : "")}>
          <PromptInput
            onPasteFiles={pasteFiles}
            ref={textRef}
            className="nsp-input"
            data-testid="nsp-input"
            rows={3}
            value={message}
            placeholder={t.newSession.pagePlaceholder}
            readOnly={busy}
            aria-disabled={busy || undefined}
            onChange={(event) => setMessage(event.target.value)}
            onKeyDown={onKeyDown}
          />
          <AttachmentTiles
            className="nsp-attachments"
            testId="nsp-attachments"
            files={attachments}
            busy={busy}
            onAnnotate={annotate}
            onRemove={(event, file) => {
              focusAfterRemoval(event.currentTarget, { list: ".chat-attachments", item: "[data-attachment-remove]", fallback: () => textRef.current });
              dropNotes(file.path);
              setAttachments((items) => items.filter((item) => item.path !== file.path));
            }}
          />
          <div className="nsp-bar">
            {/* 放在胶囊条外面：手机上胶囊条横向滚动，「+」放进去会被滚走。 */}
            <AddMenu phone={phone} disabled={busy} entries={[addFilesEntry(t, () => void chooseFiles())]} />
            <div className="nsp-chips">
              {/* 底部这排与对话页 composer 的权限 / 模型胶囊同一套（PillSelect）：短名上胶囊、
                  完整名 + 灰色说明进菜单，高风险档才标红。 */}
              {!phone && avail && avail.length > 0 && (
                <PillSelect
                  testId="nsp-agent"
                  variant="model"
                  label={t.newSession.agent}
                  value={provider}
                  options={avail.map((id) => {
                    const { Icon } = agentAssets(id);
                    return { value: id, label: agentName(agents ?? [], id), icon: <span className="nsp-agent-mark" style={tintStyle(id)}><Icon /></span> };
                  })}
                  onChange={(value) => { setProvider(value); setError(null); }}
                  // 这里只列已装的；没装的去设置 › Agent 装。远程页没有设置窗口，不给。
                  footer={remoteUi() ? undefined : {
                    label: t.newSession.installMore,
                    icon: <Icon glyph={icPlus} size={14} />,
                    onSelect: () => openSettingsAt("account"),
                    testId: "nsp-agent-install-more",
                  }}
                />
              )}
              {/* 模型清单来自 CLI 自己（配置文件或离线子命令），默认档写成配置里的那个模型（leader 2026-11-14：
                  新建页的选项与默认值来自 CLI 当前配置）。不选 = 不传 -m，CLI 照自己的配置。 */}
              {(modelCatalog.length > 0 || ((apiSwitch || effort || switcher) && !launchOptions.some((option) => option.id === "model"))) && (() => {
                const pinned = relayPins[provider];
                const rows = modelChoiceRows(t, modelCatalog, cliDefaults);
                return (
                  <PillSelect
                    testId="nsp-option-model"
                    variant="catalog"
                    effort={effort}
                    switcher={switcher}
                    label={t.newSession.launchOption.model}
                    tip={pinned !== undefined && !switcher ? pinnedTip(pinned) : t.newSession.launchOption.model}
                    disabled={pinned !== undefined && !apiSwitch && !effort && !switcher}
                    // 存着的显式模型恰是默认那一行（值已折成空串）时，按默认行显示。钉死时只显示钉死的模型，
                    // 不然按钮上写着 CLI 配置里的默认模型，实际跑的却是账号的模型。
                    value={pinned !== undefined ? pinnedValue(pinned) : rows.some((row) => row.value === (opts.model ?? "")) ? (opts.model ?? "") : ""}
                    options={pinned !== undefined
                      ? pinnedOptions(pinned)
                      : rows.map((row) => ({ ...row, group: row.group ?? undefined, short: row.value === "" && !row.tag ? t.newSession.defaultOf(t.newSession.launchOption.model) : row.label }))}
                    onChange={(value) => pinned !== undefined ? void pickApiModel(value) : setOpts((current) => {
                      const next = { ...current };
                      if (value) next.model = value;
                      else delete next.model;
                      return next;
                    })}
                  />
                );
              })()}
              {launchOptions.map((option) => {
                // 只有当前账号的模型固定时，仍要保留切到其他账号的入口。
                const pinned = option.id === "model" ? relayPins[provider] : undefined;
                const modelSwitcher = option.id === "model" ? switcher : undefined;
                const optionLabel = t.newSession.launchOption[option.id] ?? option.id;
                // 权限一类（权限 / 审批）配盾牌图标、胶囊用对话页的短名；「默认」带上维度名，
                // 模型的默认档没有图标可认，写成「默认模型」。
                const guard = option.id === "permission" || option.id === "approval";
                // 图标与对话框的模式胶囊一致：计划开关是灯泡、OpenCode agent 是 agent 图标（第三轮 C8）。
                const plan = !!planToggle(option);
                const agentPill = option.id === "agent";
                // 图标随选中的档变（第四轮 L4，与对话框的模式胶囊同一套，见 modeIcon.ts）。
                const picked = initialChoice(option, opts[option.id], cliDefaults, modelCatalogReady);
                const modeIcon = guard || plan || agentPill ? <Icon glyph={modeIconGlyph(modeIconName(option, option.id, picked))} size={14} /> : undefined;
                return (
                  <PillSelect
                    key={option.id}
                    testId={"nsp-option-" + option.id}
                    variant={modelSwitcher ? "catalog" : modeIcon ? "mode" : "model"}
                    switcher={modelSwitcher}
                    effort={modelSwitcher ? effort : undefined}
                    icon={modeIcon}
                    label={optionLabel}
                    tip={pinned !== undefined && !modelSwitcher ? pinnedTip(pinned) : optionLabel}
                    disabled={pinned !== undefined && !apiSwitch && !modelSwitcher}
                    value={pinned !== undefined ? pinnedValue(pinned) : picked}
                    options={pinned !== undefined
                      ? pinnedOptions(pinned)
                      : option.choices.some((choice) => choice.traits)
                      // 带统一说法的栏（四家模式）：名字是统一说法，下一行一句话说明，行尾小字 CLI 原名。
                      // 权限档配统一图标、按分区画分隔线（同对话页）。
                      ? modeChoiceViews(t, option, cliDefaults, dynamicChoices).map((view) => ({
                        ...view,
                        icon: view.tier ? <Icon glyph={permissionTierGlyph(view.tier)} size={14} /> : undefined,
                      }))
                      : option.choices.map((choice) => {
                        const name = launchChoiceName(t, option, choice);
                        return {
                          value: choice.id,
                          label: name,
                          short: t.chat.modeShortNames[`${option.id}.${choice.id}`]
                            ?? (choice.id === "default" && !guard ? t.newSession.defaultOf(optionLabel) : name),
                          risk: choice.risk,
                          desc: launchChoiceSub(t, option, choice)
                            ?? (option.id === "model" && uncertainModels.includes(choice.id) ? t.modes.uncertain : undefined),
                        };
                      })}
                    onChange={(value) => pinned !== undefined ? void pickApiModel(value) : setOpts((current) => ({ ...current, [option.id]: value }))}
                  />
                );
              })}
            </div>
            <button
              type="button"
              className="nsp-send"
              data-testid="nsp-send"
              aria-label={busy ? t.newSession.launching : t.newSession.start}
              data-tip={busy ? t.newSession.launching : t.newSession.start}
              // 启动中用 aria-disabled 而不是 disabled：点完发送钮焦点就在它身上，disabled 会把焦点踢到 body（N-1）。
              // 没装 agent 时仍真 disabled（那时焦点不会在它身上）。
              disabled={(avail?.length ?? 0) === 0}
              aria-disabled={busy || pasting > 0 || savingDraft || undefined}
              onClick={() => { if (!busy && pasting === 0 && !savingDraft) void submit(); }}
            >
              {busy ? <span className="nsp-spin" aria-hidden="true" /> : (
                <Icon glyph={icArrowUp} size={16} />
              )}
            </button>
          </div>
        </div>
  );
  const switchAccountLabel = t.newSession.switchAccount;
  const criticalNotesContent = (
    <>
      {avail?.length === 0 && (
        <div className="nsp-note is-warn" data-testid="nsp-no-agents">
          <span>{t.newSession.noAgents}</span>
          {/* 安装要在电脑上跑安装脚本，远程浏览器做不了：说明原因（m10）。 */}
          {remote ? <span>{t.newSession.installOnHost}</span> : (
            <button ref={goInstallBtnRef} type="button" className="nsp-note-btn" onClick={() => openSettingsAt("account")}>{t.newSession.goInstall}</button>
          )}
        </div>
      )}
      {avail && avail.length > 0 && needLogin && (
        <div className="nsp-note is-warn" data-testid="nsp-login-warn">
          <span>{loginOperations.isPending(provider) ? t.newSession.loggingIn : t.newSession.notLoggedIn}</span>
          {/* 登录要在电脑上拉起终端、在电脑的浏览器里授权，远程浏览器做不了；若有别的已登录/API 账号则给切换出口。 */}
          {remote ? (
            <>
              <span>{t.newSession.loginOnHost}</span>
              {hasOtherAccount && (
                <button
                  type="button"
                  className="nsp-note-btn"
                  data-testid="nsp-switch-account"
                  onClick={() => {
                    if (otherLoggedInProvider) { setProvider(otherLoggedInProvider); setError(null); }
                    else document.querySelector<HTMLButtonElement>('[data-testid="nsp-option-model"]')?.click();
                  }}
                >
                  {switchAccountLabel}
                </button>
              )}
            </>
          ) : (
            <button ref={loginBtnRef} type="button" className="nsp-note-btn" data-testid="nsp-login" onClick={() => void (loginOperations.isPending(provider) ? form.cancelLoginWait() : form.doLogin())}>
              {loginOperations.isPending(provider) ? t.newSession.cancelLogin : t.newSession.login}
            </button>
          )}
        </div>
      )}
      {error && (
        <div className="nsp-note is-error" role="alert" data-testid="nsp-error">
          <span className="nsp-error-text">{error}</span>
          <button
            type="button"
            className="nsp-error-close"
            aria-label={t.settings.close}
            data-tip={t.settings.close}
            onClick={() => setError(null)}
          >
            <Icon glyph={icClose} size={12} />
          </button>
        </div>
      )}
    </>
  );
  const infoNotesContent = (
    <>
      {avail === null && <div className="nsp-note">{t.newSession.detectingAgents}</div>}
      {swappedFrom && avail && avail.length > 0 && (
        <div className="nsp-note" data-testid="nsp-agent-swapped">{t.newSession.agentSwapped(agentName(agents ?? [], swappedFrom), agentName(agents ?? [], provider))}</div>
      )}
      {avail && avail.length > 0 && warn && (
        <div className="nsp-note is-warn" data-testid="nsp-hooks-warn">
          <span>{hooks[provider] === "unknown" ? t.newSession.hooksUnknown : t.newSession.hooksMissing}</span>
          <button ref={repairHooksBtnRef} type="button" className="nsp-note-btn" {...busyProps(repairing, () => void form.repairHooks())}>
            {repairing ? t.newSession.repairingHooks : t.newSession.repairHooks}
          </button>
        </div>
      )}
      {accountName && <div className="nsp-note" data-testid="nsp-active-profile">{t.newSession.activeProfile(accountName)}</div>}
      {/* N-2：分步状态，读屏经 role=status 念出来。 */}
      {busy && phase && (
        <div className="nsp-note" role="status" data-testid="nsp-phase">
          {t.newSession.phaseStarting(agentName(agents ?? [], provider))}
        </div>
      )}
    </>
  );
  const hasCriticalNotes = avail?.length === 0 || !!(avail && avail.length > 0 && needLogin) || !!error;
  const criticalNotes = hasCriticalNotes ? <div className="nsp-notes nsp-notes-critical">{criticalNotesContent}</div> : null;
  const notes = (
    <div className="nsp-notes">
      {criticalNotesContent}
      {infoNotesContent}
    </div>
  );
  const infoNotes = (
    <div className="nsp-notes">
      {infoNotesContent}
    </div>
  );

  if (phone) {
    const pickDir = (dir: string) => { setCwd(dir); setError(null); };
    // 手机（打样 A）：顶栏 × + 标题；中间 Agent 大图标、名字（点开底部面板换）与打开方式；
    // 最近项目芯片和输入框压在拇指区。最近会话不列：会话列表就在这页底下，返回即是。
    return (
      <div className="nsp nsp-phone" data-testid="new-session-page">
        <header className="nsp-m-top">
          <button type="button" className="nsp-m-close" aria-label={t.newSession.cancel} onClick={onClose}>
            <Icon glyph={icClose} size={20} />
          </button>
          <h1 className="nsp-m-title">{isDraftMode ? t.items.draftPageTitle : t.newSession.title}</h1>
        </header>
        <div className="nsp-m-hero">
          <AgentAppIcon provider={provider} className="nsp-hero-mark" tiled />
          {avail && avail.length > 0 && (
            <AgentNameButton provider={provider} agents={agents} avail={avail} onPick={(id) => { setProvider(id); setError(null); }} />
          )}
          <div className="nsp-where nsp-m-where" data-testid="nsp-where">
            {surfacePill}
          </div>
          {(isDraftMode || isChildMode) && (
            <div className="nsp-item-banner" data-testid="nsp-item-banner">
              <span>
                {isChildMode && prefill.itemTitle
                  ? t.items.newSessionChildOf(prefill.itemTitle)
                  : prefill.itemSourceLabel
                    ? `${t.items.draftBadge} · ${t.items.sourceLabel(prefill.itemSourceLabel)}`
                    : t.items.draftSendHint}
              </span>
              {isDraftMode && (
                <button
                  type="button"
                  className="nsp-item-banner-del"
                  data-testid="nsp-delete-draft"
                  {...busyProps(savingDraft || busy, () => void deleteCurrentDraft())}
                >
                  {t.items.deleteItem}
                </button>
              )}
            </div>
          )}
          {orphansBlock}
          {notes}
        </div>
        <div className="nsp-m-dock">
          <ProjectChips cwd={cwd} dirs={dirs} pinned={pinnedWorkspaces} disabled={busy} onPick={pickDir} onOpenAll={() => setAllDirsOpen(true)} />
          {composer}
        </div>
        {allDirsOpen && <WorkspaceSheet cwd={cwd} dirs={dirs} pinned={pinnedWorkspaces} onPick={pickDir} onBrowse={() => setBrowsing(true)} onCreate={() => openWorkspaceEditor({ hub: null, onSaved: (ws) => { pickDir(ws.hub); } })} onClose={() => setAllDirsOpen(false)} />}
        {browsing && <DirBrowseSheet start={cwd} onPick={pickDir} onClose={() => setBrowsing(false)} />}
        {annotator}
      </div>
    );
  }

  return (
    <div className="nsp" data-testid="new-session-page">
      <div className="nsp-drag" data-tauri-drag-region />
      <div className="nsp-center">
        {/* 头部标识是「要起哪家 agent」：Meowo 托管多家 CLI，图标跟着下面的 Agent 下拉变（与空会话
            欢迎面板同一套标识）。名字不再写一遍，下拉里已经有了。Kimi 在这放品牌字标，它只有一家。 */}
        <div className="nsp-hero">
          {/* 与设置页 agent 卡片同一套应用图标外框（provider-card-icon）：自带方块的（codex /
              opencode / kimi）铺满，裸 logomark（claude / antigravity）留一圈边。此前一律套一块着色
              方底，codex 的黑方块被套成方中方、几家大小都不一样（用户实拍）。 */}
          <AgentAppIcon provider={provider} className="nsp-hero-mark" tiled />
          <h1 className="nsp-hero-title">{isDraftMode ? t.items.draftPageTitle : t.newSession.title}</h1>
        </div>
        {/* 输入框上方一行放「会话怎么开」：在哪个目录、以对话还是 CLI 打开。 */}
        <div className="nsp-where" data-testid="nsp-where" ref={wsWrapRef}>
          <WorkspacePicker
            cwd={cwd}
            dirs={dirs}
            pinned={pinnedWorkspaces}
            onTogglePin={(dir, pin) => void pinWorkspace(dir, pin).catch(() => {})}
            onPick={(dir) => { setCwd(dir); setError(null); }}
            onPickFolder={remote ? () => setBrowsing(true) : () => void pickFolder()}
            onCreateWorkspace={() => openWorkspaceEditor({
              hub: null,
              onSaved: (ws) => {
                setCwd(ws.hub);
                setError(null);
                window.requestAnimationFrame(() => textRef.current?.focus());
              },
            })}
          />
          {surfacePill}
        </div>
        {(isDraftMode || isChildMode) && (
          <div className="nsp-item-banner" data-testid="nsp-item-banner">
            <span>
              {isChildMode && prefill.itemTitle
                ? t.items.newSessionChildOf(prefill.itemTitle)
                : prefill.itemSourceLabel
                  ? `${t.items.draftBadge} · ${t.items.sourceLabel(prefill.itemSourceLabel)}`
                  : t.items.draftSendHint}
            </span>
            {isDraftMode && (
              <button
                type="button"
                className="nsp-item-banner-del"
                data-testid="nsp-delete-draft"
                {...busyProps(savingDraft || busy, () => void deleteCurrentDraft())}
              >
                {t.items.deleteItem}
              </button>
            )}
          </div>
        )}
        {orphansBlock}
        {criticalNotes}
        {composer}

        {infoNotes}

        {recentSessions && recentSessions.items.length > 0 && onOpenSession && (
          <section className="nsp-recent" aria-label={t.newSession.recentSessions} data-testid="nsp-recent">
            <div className="nsp-recent-head">
              <span>{t.newSession.recentSessions}</span>
              {onMoreSessions && recentSessions.total > recentSessions.items.length && (
                <button type="button" className="nsp-recent-more" data-tip={t.newSession.moreSessionsTip} onClick={() => onMoreSessions(recentSessions.cwd)}>
                  {t.newSession.moreSessions}
                </button>
              )}
            </div>
            {recentSessions.items.map((session) => {
              const { Icon } = agentAssets(session.provider);
              return (
                <button type="button" key={session.session.id} className="nsp-recent-row" onClick={() => onOpenSession(session.session.id)}>
                  <span className="nsp-recent-agent" style={tintStyle(session.provider)} aria-hidden="true"><Icon /></span>
                  <span className="nsp-recent-title">{session.task_title || t.sticker.waitingFirstInput}</span>
                  <span className="nsp-recent-time">{fmtShortAgo(session.session.last_event_at, t)}</span>
                </button>
              );
            })}
          </section>
        )}
      </div>
      {remote && browsing && <DirBrowseSheet start={cwd} onPick={(dir) => { setCwd(dir); setError(null); }} onClose={() => setBrowsing(false)} />}
      {annotator}
    </div>
  );
}
