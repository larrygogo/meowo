import { useEffect, useRef, useState } from "react";
import { busyProps } from "../../busyButton";
import type { Delegation } from "../../generated/contracts/Delegation";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icChevronDown } from "../../icons/glyphs";
import { icArrowUp, icCollapse, icExpand, icSparkles } from "../../icons/glyphs.chat";
import { imeComposing } from "../../ime";
import { remoteUi } from "../../remoteMode";
import { attachmentOf } from "../../views/chat/drafts";
import { focusAfterRemoval } from "../../views/chat/focusAfterRemoval";
import { ModelLabel, ModelMenu } from "../../views/chat/ModelMenu";
import { modeIconGlyph, modeIconName, permissionTierGlyph } from "../../views/chat/modeIcon";
import { useMenuPopup } from "../../views/menu";
import { addFilesEntry } from "../composer/addMenuEntries";
import {
  ATTACHMENT_LIMIT,
  mergeAttachments,
  pickAttachments,
  uploadFailureText,
  uploadFiles,
} from "../composer/attachmentUpload";
import { ComposeActions } from "../composer/ComposeActions";
import { addMenuComposeItem } from "../composer/composeBarItems";
import { ComposerAttachmentStrip } from "../composer/ComposerAttachmentStrip";
import { PromptInput } from "../composer/PromptInput";
import { enterIntent } from "../composer/promptKeys";
import { useComposerHeight } from "../composer/useComposerDraft";
import { ChoiceMenu, ChoiceRow } from "../modelMode/ChoiceMenu";
import { effortLabel } from "../modelMode/EffortChoices";
import type { ToolbarItem } from "../toolbarSlot/types";
import { canStop } from "./taskList";
import { StopTaskButton } from "./TaskParts";
import type { TaskActions } from "./useTaskActions";
import type { TaskSettings } from "./useTaskSettings";

// 与宿主及 TaskField 同一字符数上限：原生 maxLength 会静默截断粘贴并把增补字符算两次。
function tooLong(text: string) {
  if (text.length <= 16384) return false;
  const trimmed = text.trim();
  return trimmed.length > 32768 || Array.from(trimmed).length > 16384;
}

/**
 * 右侧执行者详情底部的输入框：复用主对话 `.chat-compose`、附件条、权限菜单、模型与思考档菜单，
 * 不含计划模式与斜杠/提及补全。保留原生 textarea 角色（`textbox`）与既有无障碍标签。
 */
export function TaskComposer({
  task,
  kind,
  actions,
  settings,
}: {
  task: Delegation;
  kind: "answer" | "add";
  actions: TaskActions;
  settings: TaskSettings;
}) {
  const t = useT();
  const dt = t.delegation;
  const phone = remoteUi();
  const { body, setBody, attachments, setAttachments, busy, act } = actions;
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const aliveRef = useRef(true);
  const attachmentsRef = useRef(attachments);
  attachmentsRef.current = attachments;
  useEffect(() => {
    aliveRef.current = true;
    return () => { aliveRef.current = false; };
  }, []);

  const [notice, setNotice] = useState("");
  const [modelOpen, setModelOpen] = useState(false);
  const [modeOpen, setModeOpen] = useState(false);
  const modelUi = useMenuPopup({
    cssPositioned: true,
    open: modelOpen,
    setOpen: (open) => { setModelOpen(open); if (open) setModeOpen(false); },
  });
  const modeUi = useMenuPopup({
    cssPositioned: true,
    open: modeOpen,
    setOpen: (open) => { setModeOpen(open); if (open) setModelOpen(false); },
  });

  const { composerExpanded: expanded, setComposerExpanded: setExpanded, promptLong } = useComposerHeight({
    prompt: body,
    view: "chat",
    promptInputRef: inputRef,
  });

  const label = kind === "answer" ? dt.answer : dt.add;
  const action = kind === "answer" ? dt.send : dt.supplement;
  const hasDraft = body.trim().length > 0 || attachments.length > 0;
  const invalid = tooLong(body);
  const stoppable = canStop(task);
  const stopMode = stoppable && !hasDraft;

  const send = () => {
    if (!busy && !invalid && hasDraft) void act("answer");
  };

  const pasteFiles = async (files: File[]) => {
    const { fresh, failed, overLimit } = await uploadFiles(files);
    if (!aliveRef.current) return;
    setNotice(failed !== undefined
      ? uploadFailureText(t, failed)
      : mergeAttachments(attachmentsRef.current, fresh).overflow || overLimit
        ? t.chat.attachmentLimit(ATTACHMENT_LIMIT)
        : "");
    setAttachments((current) => mergeAttachments(current, fresh).next);
  };

  const chooseFiles = async () => {
    const picked = await pickAttachments(t);
    if (!aliveRef.current) return;
    if ("files" in picked) {
      if (picked.files.length) await pasteFiles(picked.files);
      return;
    }
    const added = picked.paths.map(attachmentOf);
    setNotice(mergeAttachments(attachmentsRef.current, added).overflow ? t.chat.attachmentLimit(ATTACHMENT_LIMIT) : "");
    setAttachments((current) => mergeAttachments(current, added).next);
  };

  const removeAttachment = (button: HTMLElement, path: string) => {
    focusAfterRemoval(button, {
      list: ".chat-attachments",
      item: "[data-attachment-remove]",
      fallback: () => inputRef.current,
    });
    setAttachments((items) => items.filter((item) => item.path !== path));
  };

  const permissionIcon = settings.currentPermission === "dontAsk"
    ? "shield-lock"
    : modeIconName(settings.permissionOption ?? undefined, settings.permissionOption?.id ?? "permission", settings.currentPermission);
  const permissionLabel = settings.currentPermissionView?.short ?? settings.currentPermission;
  const permissionRisk = !!settings.currentPermissionView?.risk;
  const modelTip = settings.shownEffort
    ? `${settings.modelLabel} · ${effortLabel(settings.shownEffort)}`
    : settings.modelLabel;
  const hasModelMenu = settings.models.length > 0 || settings.effortLevels.length > 0;

  const barItems: ToolbarItem[] = [
    ...(settings.permissionChoices.length > 0 ? [{
      id: "mode",
      group: "2_mode",
      order: 10,
      when: true,
      collapse: null,
      render: () => (
        <div className="chat-model" ref={modeOpen ? modeUi.ref : undefined} onKeyDown={modeOpen ? modeUi.onKeyDown : undefined}>
          <button
            ref={modeUi.btnRef}
            type="button"
            className={"chat-model-button chat-mode-button" + (permissionRisk ? " is-risk" : "")}
            aria-label={`${t.chat.switchMode}: ${permissionLabel}`}
            aria-expanded={modeOpen}
            data-tip={`${t.chat.switchMode}: ${permissionLabel}`}
            {...busyProps(busy || settings.applying, () => { setModelOpen(false); setModeOpen((open) => !open); })}
          >
            <span className="chat-mode-icon" aria-hidden="true" data-icon={permissionIcon}>
              <Icon glyph={modeIconGlyph(permissionIcon)} size={14} />
            </span>
            <span className="chat-model-label">{permissionLabel}</span>
            <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />
          </button>
          {modeOpen && (
            <ChoiceMenu phone={phone} title={t.chat.modeDimensions.permission ?? t.chat.switchMode} onClose={() => setModeOpen(false)}>
              {settings.permissionChoices.map((view, index) => {
                const active = view.value === settings.currentPermission;
                const prevSection = index > 0 ? settings.permissionChoices[index - 1].section : undefined;
                return (
                  <ChoiceRow
                    key={view.value}
                    label={view.label}
                    active={active}
                    desc={view.desc}
                    detail={view.detail}
                    risk={view.risk}
                    icon={view.tier && <Icon glyph={permissionTierGlyph(view.tier)} size={14} />}
                    separator={index > 0 && view.section !== undefined && view.section !== prevSection}
                    onPick={() => {
                      if (!phone) modeUi.btnRef.current?.focus();
                      setModeOpen(false);
                      if (!active) settings.pickPermission(view.value);
                    }}
                  />
                );
              })}
            </ChoiceMenu>
          )}
        </div>
      ),
    }] : []),
    {
      id: "model",
      group: "5_model",
      order: 10,
      when: true,
      collapse: null,
      render: () => (
        <div className="chat-model chat-model-select" ref={modelUi.ref} onKeyDown={modelUi.onKeyDown}>
          <button
            ref={modelUi.btnRef}
            type="button"
            className="chat-model-button"
            disabled={!hasModelMenu}
            aria-label={t.chat.switchModel}
            aria-expanded={modelOpen}
            data-tip={`${t.chat.switchModel}: ${modelTip}`}
            {...busyProps(busy, () => { setModeOpen(false); setModelOpen((open) => !open); })}
          >
            <span className="chat-model-narrow-icon" aria-hidden="true"><Icon glyph={icSparkles} size={14} /></span>
            <ModelLabel name={settings.modelLabel} effort={settings.shownEffort || null} />
            {settings.applying
              ? <span className="chat-model-spinner" aria-hidden="true" />
              : hasModelMenu && <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />}
          </button>
          {modelOpen && (
            <ModelMenu
              title={settings.agentTitle}
              items={settings.models}
              currentId={settings.currentModelId}
              effort={settings.effortLevels.length > 0 ? {
                levels: settings.effortLevels,
                current: settings.shownEffort,
                busy: settings.applying,
                onPick: settings.pickEffort,
              } : undefined}
              probing={false}
              unavailable={null}
              cacheHint={false}
              onSelect={(id) => {
                if (!phone) modelUi.btnRef.current?.focus();
                setModelOpen(false);
                settings.pickModel(id);
              }}
              phone={phone}
              onClose={() => { if (!phone) modelUi.btnRef.current?.focus(); setModelOpen(false); }}
            />
          )}
        </div>
      ),
    },
  ];

  const sendItem: ToolbarItem = {
    id: "send",
    group: "9_send",
    order: 10,
    when: true,
    collapse: null,
    render: () => (
      <>
        {stoppable && hasDraft && (
          <StopTaskButton variant="composerSecondary" task={task} busy={busy} onStop={() => void act("stop")} />
        )}
        {stopMode ? (
          <StopTaskButton variant="composer" task={task} busy={busy} onStop={() => void act("stop")} />
        ) : (
          <button
            type="button"
            className="chat-send-button"
            aria-label={action}
            data-tip={action}
            disabled={!hasDraft || invalid}
            {...busyProps(busy, send)}
          >
            {busy ? <span className="chat-model-spinner" aria-hidden="true" /> : <Icon glyph={icArrowUp} size={16} />}
          </button>
        )}
      </>
    ),
  };

  return (
    <>
      <div className={"chat-compose" + (expanded ? " is-expanded" : "")}>
        {(promptLong || expanded) && !phone && (
          <button
            type="button"
            className="chat-compose-expand"
            aria-label={expanded ? t.chat.composerCollapse : t.chat.composerExpand}
            data-tip={expanded ? t.chat.composerCollapse : t.chat.composerExpand}
            aria-pressed={expanded}
            onClick={() => { setExpanded((value) => !value); inputRef.current?.focus(); }}
          >
            <Icon glyph={expanded ? icCollapse : icExpand} size={14} />
          </button>
        )}
        <ComposerAttachmentStrip
          attachments={attachments}
          notice={notice}
          onRemove={removeAttachment}
        />
        <PromptInput
          ref={inputRef}
          value={body}
          rows={1}
          onPasteFiles={(files) => { void pasteFiles(files); }}
          aria-label={label}
          placeholder={label}
          aria-invalid={invalid || undefined}
          onChange={(event) => setBody(event.target.value)}
          onKeyDown={(event) => {
            if (imeComposing(event)) { event.stopPropagation(); return; }
            if (!enterIntent(event)) return;
            event.preventDefault();
            send();
          }}
        />
        <ComposeActions
          items={[
            addMenuComposeItem({
              phone,
              disabled: busy,
              entries: [addFilesEntry(t, () => { void chooseFiles(); })],
            }),
            ...barItems,
            sendItem,
          ]}
        />
      </div>
      {invalid && <div role="alert" className="task-problem">{dt.tooLong}</div>}
    </>
  );
}
