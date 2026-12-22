import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { type AgentId, type ItemDto, type LiveSession, type QueuedPromptDto, agentName, getSessionAdminPage, itemCreate, itemDelete, itemUpdate, listSubdirectories, pinWorkspace, promptQueueOrphans, promptQueueRestoreOrphan, savePastedAttachment } from "../../api";
import { appConfirm } from "../../confirm";
import { draftAttachmentsToItem, splitDraftTitleAndNote } from "../../features/items/itemPrompt";
import { formatBackendError } from "../../i18n/errors";
import { type Attachment, attachmentOf, base64OfBuffer, loadStoredNewSessionDraft, saveStoredNewSessionDraft } from "./drafts";
import { prepareUploadQueued, UploadPrepareError } from "./prepareUpload";
import { remoteUi } from "../../remoteMode";
import { useRemotePhone } from "./useMediaQuery";
import { ImageRef } from "./Message";
import { AddMenu } from "./AddMenu";
import { addFilesEntry } from "../../features/composer/addMenuEntries";
import { pickFilesViaInput } from "./pickFiles";
import { fmtShortAgo } from "../sticker/helpers";
import { agentAssets, tintStyle } from "../../providers";
import { normalizePath, pathKey } from "../../paths";
import { PillSelect } from "./PillSelect";
import { AgentNameButton, DirBrowseSheet, ProjectChips, WorkspaceSheet } from "./NewSessionPhone";
import { focusAfterRemoval } from "./focusAfterRemoval";
import { modeIconGlyph, modeIconName, permissionTierGlyph } from "./modeIcon";
import { initialChoice, launchChoiceName, launchChoiceSub, modeChoiceViews, modelChoiceRows, planToggle } from "./modeChoices";
import { AgentAppIcon } from "./AgentAppIcon";

import { useT } from "../../i18n";
import { imeComposing } from "../../ime";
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

export function NewSessionPage({ prefill, dropped, onLaunched, onDraftSaved, onDraftDeleted, onOpenSession, onMoreSessions, onClose }: {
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
  onLaunched: (tempId: number, provider: AgentId, message: string, attachments: Attachment[]) => void;
  /** 点「存草稿」把未发送的输入/截图保存到工作区草稿（0 进程）。 */
  onDraftSaved?: (item: ItemDto) => void;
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
    activeProfiles, relayPins, relaySwitch, pickApiModel, loginOperations, swappedFrom, launchOptions, warn, needLogin, cliDefaults, modelCatalog, uncertainModels, modelCatalogReady, dynamicChoices,
    surface, setSurface, supportsChat } = form;
  // 模型钉死在 API 账号上、而中转还有别的模型：菜单列中转的模型，选了改账号的模型；只有一个就置灰。
  // 手机端不给改账号（远程命令桥不开放改账号的命令），照旧置灰。
  const apiSwitch = remote ? undefined : relaySwitch[provider];
  const pinnedTip = (pinned: string) => apiSwitch ? t.newSession.relayAccountModel : t.newSession.relayPinnedModel(pinned);
  const pinnedValue = (pinned: string) => apiSwitch ? pinned : "";
  const pinnedOptions = (pinned: string) => apiSwitch
    ? apiSwitch.models.map((model) => ({ value: model, label: model, short: model }))
    : [{ value: "", label: pinned, short: pinned }];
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
  useEffect(() => {
    if (!ownsTextRef.current && message === blankText.message && attachments === blankText.attachments) return;
    ownsTextRef.current = true;
    saveStoredNewSessionDraft({ prompt: message, attachments, promptCwd: cwd });
  }, [message, attachments, cwd, blankText]);
  const [orphans, setOrphans] = useState<QueuedPromptDto[]>([]);
  useEffect(() => {
    promptQueueOrphans().then((items) => setOrphans(Array.isArray(items) ? items : [])).catch(() => {});
  }, []);
  const restoreOrphan = async (item: QueuedPromptDto) => {
    const restored = await promptQueueRestoreOrphan(item.sessionId, item.id).catch(() => null);
    if (!restored) return;
    setMessage(restored.draft.prompt);
    setAttachments(restored.draft.attachments.map((file) => ({ ...file })));
    setOrphans((current) => current.filter((entry) => entry.id !== item.id));
    textRef.current?.focus();
  };
  // 还在落盘的粘贴数：大截图写盘要一会儿，「Ctrl+V 紧接回车」会在图回来之前就把会话发出去，
  // 图静默丢掉（做空复现）。落盘期间先不让发。
  const [savingDraft, setSavingDraft] = useState(false);
  const [draftSavedHint, setDraftSavedHint] = useState(false);
  const [draftId, setDraftId] = useState<number | null>(() => (prefill.draftItem && prefill.itemId != null ? prefill.itemId : null));
  const [pasting, setPasting] = useState(0);
  const isDraftMode = draftId != null;
  const isChildMode = prefill.itemId != null && prefill.itemRole === "child";
  const canSaveDraft = !isChildMode && (message.trim().length > 0 || attachments.length > 0);
  const textRef = useRef<HTMLTextAreaElement>(null);
  // 打开即可打字：九成场景目录已按最近一次预填好，第一步就是写第一句话。
  // 手机不抢焦点：一聚焦就弹软键盘盖住半屏，而手机上第一步多半是点项目或换 Agent。
  // eslint-disable-next-line react-hooks/exhaustive-deps -- 只在打开时聚焦一次，之后不随宽度变化重来
  useEffect(() => { if (!phone) textRef.current?.focus(); }, []);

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
    const picked = await open({ directory: true });
    if (typeof picked === "string") { setCwd(normalizePath(picked)); setError(null); }
  }

  async function saveAsDraft() {
    if (savingDraft || busy || pasting > 0) return;
    const dir = cwd.trim();
    if (!dir) { setError(t.newSession.workspaceRequired); return; }
    if (!message.trim() && attachments.length === 0) return;
    const { title, note } = splitDraftTitleAndNote(message, attachments, t.items.draftUntitled);
    const itemAttachments = draftAttachmentsToItem(attachments);
    setSavingDraft(true);
    setError(null);
    try {
      const saved = draftId != null
        ? await itemUpdate(draftId, { title, note, attachments: itemAttachments })
        : await itemCreate(dir, title, note || null, itemAttachments.length > 0 ? itemAttachments : null);
      setDraftId(saved.id);
      // 既然已正式存入工作区草稿，清掉临时新建页草稿，避免下次点「新建会话」还残着同一句。
      if (!isDraftMode) {
        saveStoredNewSessionDraft({ prompt: "", attachments: [], promptCwd: dir });
      }
      setDraftSavedHint(true);
      window.setTimeout(() => setDraftSavedHint(false), 1800);
      onDraftSaved?.(saved);
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setSavingDraft(false);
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
      await itemDelete(draftId);
      onDraftDeleted?.();
    } catch (err) {
      setError(formatBackendError(err, t.locale));
    } finally {
      setSavingDraft(false);
    }
  }

  async function submit() {
    if (pasting > 0 || savingDraft) return;
    if (!cwd.trim()) { setError(t.newSession.workspaceRequired); return; }
    // 如果当前在编辑草稿且用户改动了文字或截图，发出去前顺手回写到草稿本身，主线标题/附件与第一句话保持一致。
    if (draftId != null && (message.trim() || attachments.length > 0)) {
      const { title, note } = splitDraftTitleAndNote(message, attachments, t.items.draftUntitled);
      await itemUpdate(draftId, {
        title,
        note,
        attachments: draftAttachmentsToItem(attachments),
      }).catch(() => {});
    }
    const launched = await form.launch();
    // N-1（走查 2026-11-12）：失败后焦点回到输入框，改完目录或 Agent 直接再按回车。启动期间输入框改成
    // 只读而不是 disabled（被禁用的聚焦控件会把焦点踢到 body）；发送钮同理用 aria-disabled。
    if (!launched) { window.setTimeout(() => textRef.current?.focus(), 0); return; }
    // 启动成功会清草稿；这页没碰过的、写给别的工作区的正文和附件放回去，不跟着这条会话一起清掉。
    if (!ownsTextRef.current && initialDraft && (initialDraft.prompt || initialDraft.attachments.length > 0)) {
      saveStoredNewSessionDraft({ prompt: initialDraft.prompt, attachments: initialDraft.attachments, promptCwd: initialDraft.promptCwd });
    }
    // 旧后端桌面命令不回临时 id（null）：会话照样起来、reveal 照样切过去，只是第一句话
    // 没法记到它身上——放回输入框不现实（页面随即关掉），宁可不清空让用户看见。
    if (launched?.tempId != null) onLaunched(launched.tempId, provider, message.trim(), attachments);
  }

  // 上限与对话页一致（12）：多出来的在那边也发不出去。超出要说出来，不能无声丢掉（对话页同款教训）。
  const attachmentsRef = useRef(attachments);
  attachmentsRef.current = attachments;
  const addAttachments = (fresh: Attachment[]) => {
    const known = new Set(attachmentsRef.current.map((file) => file.path));
    const unique = fresh.filter((file) => !known.has(file.path));
    if (unique.length === 0) return;
    if (attachmentsRef.current.length + unique.length > 12) setError(t.chat.attachmentLimit(12));
    const next = [...attachmentsRef.current, ...unique].slice(0, 12);
    attachmentsRef.current = next;
    setAttachments(next);
  };
  /** 电脑上选的、拖进来的文件：本来就有路径，不用像粘贴那样先落盘。 */
  const addPaths = (paths: string[]) => addAttachments(paths.map(attachmentOf));

  /// 输入框左下角的「+」（与对话页同一个按钮）。新建页原先只能粘贴，而手机浏览器长按粘贴只给文字、
  /// 给不了图片，手机上就完全加不了附件（用户反馈 2026-12-06）。
  const chooseFiles = async () => {
    if (remote) {
      // 远程页没有系统文件对话框（plugin-dialog 拿不到源路径）：原生 <input type=file> 取 File，
      // 再走与粘贴相同的落盘通道（对话页 chooseAttachments 同款）。
      const files = await pickFilesViaInput();
      if (files.length > 0) await pasteFiles(files);
      return;
    }
    const selected = await open({ multiple: true, directory: false, title: t.chat.chooseAttachments });
    addPaths(selected == null ? [] : Array.isArray(selected) ? selected : [selected]);
    textRef.current?.focus();
  };

  const pasteFiles = async (files: File[]) => {
    setPasting((count) => count + 1);
    // 超过上限的那些不处理也不上传（之前先全部解码再截，多选的照片白白吃内存）。
    const results = await Promise.allSettled(files.slice(0, 12).map(async (picked) => {
      // 手机上与对话页同一套：大照片缩到 2048、HEIC 转 JPEG（prepareUpload.ts）。
      const file = remoteUi() ? await prepareUploadQueued(picked) : picked;
      const path = await savePastedAttachment(file.name || "pasted.png", base64OfBuffer(await file.arrayBuffer()));
      return { ...attachmentOf(path), size: file.size };
    }));
    setPasting((count) => count - 1);
    const fresh = results.flatMap((entry) => (entry.status === "fulfilled" ? [entry.value] : []));
    const failed = results.find((entry): entry is PromiseRejectedResult => entry.status === "rejected");
    if (failed) setError(failed.reason instanceof UploadPrepareError ? t.chat.photoHeicUnsupported : formatBackendError(failed.reason, t.locale));
    addAttachments(fresh);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    // IME 合成中的回车是选候选词，不是发送。
    if (event.key === "Enter" && !event.shiftKey && !imeComposing(event)) {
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
          <textarea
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
            onPaste={(event) => {
              const files = Array.from(event.clipboardData?.files ?? []);
              if (files.length === 0) return; // 纯文本粘贴照常走默认行为
              // 有文件就整次接管：默认行为会把文件名当正文粘进输入框。
              event.preventDefault();
              void pasteFiles(files);
            }}
          />
          {attachments.length > 0 && (
            <div className="chat-attachments nsp-attachments" data-testid="nsp-attachments">
              {attachments.map((file) => (
                <div className={"chat-attachment" + (file.image ? " is-image" : "")} key={file.path} data-tip={file.path}>
                  {file.image ? <ImageRef path={file.path} /> : <span className="chat-file-name">{file.name}</span>}
                  <button type="button" data-attachment-remove="" aria-label={`${t.chat.removeAttachment} ${file.name}`}
                    {...busyProps(busy, (event: MouseEvent<HTMLButtonElement>) => {
                      // 同对话页 composer（走查 C-10 的兄弟场景）：焦点交给下一个「×」，没有了回输入框。
                      focusAfterRemoval(event.currentTarget, { list: ".chat-attachments", item: "[data-attachment-remove]", fallback: () => textRef.current });
                      setAttachments((items) => items.filter((item) => item.path !== file.path));
                    })}>×</button>
                </div>
              ))}
            </div>
          )}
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
              {modelCatalog.length > 0 && (() => {
                const pinned = relayPins[provider];
                const rows = modelChoiceRows(t, modelCatalog, cliDefaults);
                return (
                  <PillSelect
                    testId="nsp-option-model"
                    variant="model"
                    label={t.newSession.launchOption.model}
                    tip={pinned !== undefined ? pinnedTip(pinned) : t.newSession.launchOption.model}
                    disabled={pinned !== undefined && !apiSwitch}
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
                // relay 启用时 model 档由中转固定：置灰，悬停说明固定成了什么。
                const pinned = option.id === "model" ? relayPins[provider] : undefined;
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
                    variant={modeIcon ? "mode" : "model"}
                    icon={modeIcon}
                    label={optionLabel}
                    tip={pinned !== undefined ? pinnedTip(pinned) : optionLabel}
                    disabled={pinned !== undefined && !apiSwitch}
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
            {!isChildMode && (
              <button
                type="button"
                className="nsp-draft-btn"
                data-testid="nsp-save-draft"
                data-tip={isDraftMode ? t.items.updateDraftTip : t.items.saveDraftTip}
                disabled={!canSaveDraft}
                {...busyProps(savingDraft || busy || pasting > 0, () => void saveAsDraft())}
              >
                {draftSavedHint ? t.items.savedHint : isDraftMode ? t.items.saveChanges : t.items.saveDraft}
              </button>
            )}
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
  const notes = (
        <div className="nsp-notes">
          {avail === null && <div className="nsp-note">{t.newSession.detectingAgents}</div>}
          {avail?.length === 0 && (
            <div className="nsp-note is-warn" data-testid="nsp-no-agents">
              <span>{t.newSession.noAgents}</span>
              {/* 安装要在电脑上跑安装脚本，远程浏览器做不了：说明原因（m10）。 */}
              {remote ? <span>{t.newSession.installOnHost}</span> : (
                <button type="button" className="nsp-note-btn" onClick={() => openSettingsAt("account")}>{t.newSession.goInstall}</button>
              )}
            </div>
          )}
          {swappedFrom && avail && avail.length > 0 && (
            <div className="nsp-note" data-testid="nsp-agent-swapped">{t.newSession.agentSwapped(agentName(agents ?? [], swappedFrom), agentName(agents ?? [], provider))}</div>
          )}
          {avail && avail.length > 0 && warn && (
            <div className="nsp-note is-warn" data-testid="nsp-hooks-warn">
              <span>{hooks[provider] === "unknown" ? t.newSession.hooksUnknown : t.newSession.hooksMissing}</span>
              <button type="button" className="nsp-note-btn" {...busyProps(repairing, () => void form.repairHooks())}>
                {repairing ? t.newSession.repairingHooks : t.newSession.repairHooks}
              </button>
            </div>
          )}
          {avail && avail.length > 0 && needLogin && (
            <div className="nsp-note is-warn" data-testid="nsp-login-warn">
              <span>{loginOperations.isPending(provider) ? t.newSession.loggingIn : t.newSession.notLoggedIn}</span>
              {/* 登录要在电脑上拉起终端、在电脑的浏览器里授权，远程浏览器做不了：说明原因。 */}
              {remote ? <span>{t.newSession.loginOnHost}</span> : (
                <button type="button" className="nsp-note-btn" data-testid="nsp-login" onClick={() => void (loginOperations.isPending(provider) ? form.cancelLoginWait() : form.doLogin())}>
                  {loginOperations.isPending(provider) ? t.newSession.cancelLogin : t.newSession.login}
                </button>
              )}
            </div>
          )}
          {activeProfiles[provider] && <div className="nsp-note" data-testid="nsp-active-profile">{t.newSession.activeProfile(activeProfiles[provider]!)}</div>}
          {/* N-2：分步状态，读屏经 role=status 念出来。 */}
          {busy && phase && (
            <div className="nsp-note" role="status" data-testid="nsp-phase">
              {t.newSession.phaseStarting(agentName(agents ?? [], provider))}
            </div>
          )}
          {error && <div className="nsp-note is-error" role="alert" data-testid="nsp-error">{error}</div>}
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
        <div className="nsp-where" data-testid="nsp-where">
          <WorkspacePicker
            cwd={cwd}
            dirs={dirs}
            pinned={pinnedWorkspaces}
            onTogglePin={(dir, pin) => void pinWorkspace(dir, pin).catch(() => {})}
            onPick={(dir) => { setCwd(dir); setError(null); }}
            onPickFolder={remote ? () => setBrowsing(true) : () => void pickFolder()}
            onCreateWorkspace={() => openWorkspaceEditor({ hub: null, onSaved: (ws) => { setCwd(ws.hub); setError(null); } })}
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
        {composer}

        {notes}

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
    </div>
  );
}
