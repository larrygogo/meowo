import type { Dispatch, MutableRefObject, SetStateAction } from "react";
import { managedTerminalScreen, type AgentDescriptor, type ChatHistory, type DynamicModeChoice, type LaunchChoice, type LaunchOption, type SessionTone } from "../../api";
import type { ModeControl } from "../../generated/contracts/ModeControl";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icArrowLeftRight } from "../../icons/glyphs.chat";
import { icCheck, icChevronDown } from "../../icons/glyphs";
import { modeFromScreen } from "../../terminalAttention";
import { controlAvailability, modeButtonMechanism, modeMenuAvailability } from "../../views/chat/availability";
import { SheetOnPhone } from "../../views/chat/BottomSheet";
import { launchChoiceName, launchChoiceSub, modeChoiceViews } from "../../views/chat/modeChoices";
import { modeIconGlyph, modeIconName, permissionTierGlyph } from "../../views/chat/modeIcon";
import { mustDefer, type useSessionSettings } from "../../views/chat/useSessionSettings";
import type { useMenuPopup } from "../../views/menu";
import { assignRef } from "./assignRef";

export type ModeSwitcherProps = {
  sessionId: number;
  history: ChatHistory | null;
  setHistory: Dispatch<SetStateAction<ChatHistory | null>>;
  provider: string | null | undefined;
  agentsForOptions: readonly AgentDescriptor[] | null;
  /** 插件声明的会话内模式栏（chatUi.mode_controls）。 */
  modeControls: readonly ModeControl[];
  /** 运行时才知道的档（OpenCode 自定义 agent）。 */
  dynamicModeChoices: DynamicModeChoice[];
  /** 权限类启动选项（permission / approval）。 */
  permissionOption: LaunchOption | null;
  /** 底栏「权限模式」按钮对应的维度（命令面板要点它）。 */
  permissionDimension: string | null;
  /** 恢复权限档的选项清单（与恢复门卡的下拉同一份）。 */
  permissionChoiceOptions: { value: string; label: string; sub?: string }[];
  /** 恢复时的权限改选："" = 沿用会话存的选择。 */
  resumePermission: string;
  setResumePermission: (value: string) => void;
  /** 会话存的权限档（对上了插件声明的 choices 才算）。 */
  storedPermission: LaunchChoice | null;
  /** 进计划模式之前的那档权限（计划关掉时切回它）。 */
  beforePlanRef: MutableRefObject<Record<string, string>>;
  tone: SessionTone;
  dirGone: boolean;
  /** 这个会话里转满一圈都没到的档（`维度:值`）。 */
  unreachableModes: ReadonlySet<string>;
  setUnreachableModes: Dispatch<SetStateAction<ReadonlySet<string>>>;
  /** 开着的模式菜单（维度），null = 都关着。 */
  modeMenu: string | null;
  setModeMenu: Dispatch<SetStateAction<string | null>>;
  modeMenuUi: ReturnType<typeof useMenuPopup>;
  permissionButtonRef: MutableRefObject<HTMLButtonElement | null>;
  /** 与模型菜单互斥：开模式菜单时关掉它。 */
  setModelPickerOpen: (open: boolean) => void;
  /** 输入框被锁（终端在等选择 / 外部占用 / 已结束 / 已被接替）。 */
  composerDisabled: boolean;
  sending: boolean;
  /** 手机紧凑态：菜单换成底部面板。 */
  compactChrome: boolean;
  sessionSettings: Pick<ReturnType<typeof useSessionSettings>, "request" | "syncLive">;
  openTerminalMenu: (command: string) => Promise<boolean>;
  changeMode: (dimension: string, inputs: { data: string; submit: boolean }[], value?: string, markers?: ModeControl["screen_markers"]) => Promise<void>;
  cycleToMode: (dimension: string, value: string, cycleInput: string, markers: NonNullable<ModeControl["screen_markers"]>, onUnreachable?: () => void) => Promise<void>;
};

/**
 * 输入框底栏的模式胶囊（权限模式、协作模式、计划开关、Agent 等）与各自的下拉菜单。纯组件：状态、
 * 切换动作都由装配层传入，原样搬自 ChatWindow 里那段 IIFE（DOM、className、文案、焦点、互斥不变）。
 */
export function ModeSwitcher(props: ModeSwitcherProps) {
  const t = useT();
  const {
    sessionId, history, setHistory, provider, agentsForOptions, modeControls, dynamicModeChoices,
    permissionOption, permissionDimension, permissionChoiceOptions, resumePermission, setResumePermission,
    storedPermission, beforePlanRef, tone, dirGone, unreachableModes, setUnreachableModes,
    modeMenu, setModeMenu, modeMenuUi, permissionButtonRef, setModelPickerOpen,
    composerDisabled, sending, compactChrome, sessionSettings, openTerminalMenu, changeMode, cycleToMode,
  } = props;
  const controls = new Map(modeControls.map((control) => [control.dimension, control]));
  // 插件声明在会话里能切、且带统一说法的栏（任务 20261114-tui-model-switch）：Codex 权限 / 协作模式经
  // 会话服务、Kimi 权限与 Antigravity 审批带参重启接回。菜单每档是统一说法 + 一句话说明 + CLI 原名小字。
  const switchable = (agentsForOptions?.find((agent) => agent.id === provider)?.launch_options ?? [])
    .filter((option) => option.switch !== "launch_only" && option.choices.some((choice) => choice.traits));
  const states = history?.agentModes ?? [];
  const dimensions = [...modeControls.map((control) => control.dimension)];
  for (const option of switchable) if (!dimensions.includes(option.id)) dimensions.push(option.id);
  for (const state of states) if (!dimensions.includes(state.dimension)) dimensions.push(state.dimension);
  return <>{dimensions.map((dimension) => {
    const control = controls.get(dimension);
    const state = states.find((mode) => mode.dimension === dimension);
    const launchOption = switchable.find((option) => option.id === dimension);
    const views = launchOption ? modeChoiceViews(t, launchOption, null, dynamicModeChoices) : null;
    const viewOf = (value: string) => views?.find((view) => view.value === value);
    // 会话服务 / 带参重启的栏交给 useSessionSettings；Control 型（Kimi /plan、OpenCode Tab）仍用直达输入。
    const viaSettings = !!launchOption && launchOption.switch !== "control";
    // Kimi 2.2.0 的 auto/yolo 语义与通用模式名不同，运行中也须沿用启动项的校准文案。
    // 只认本 provider 启动项**声明过**的档位：Claude 运行时也有 auto，但启动项没有它，
    // 按维度名盲查会把它错标成 Kimi 的「永不询问」。
    const declaredOf = (value: string) => permissionOption?.id === dimension
      ? permissionOption.choices.find((choice) => choice.id === value) : undefined;
    const declaredChoice = (value: string) => {
      const choice = declaredOf(value);
      return choice && permissionOption ? launchChoiceName(t, permissionOption, choice) : undefined;
    };
    // 按钮上只显示一行短文案（对齐 Kimi 的「必要时询问」），完整说明留给菜单。
    const shortChoice = (value: string) => permissionOption?.id === dimension
      && permissionOption.choices.some((choice) => choice.id === value)
      ? t.chat.modeShortNames[`${dimension}.${value}`] : undefined;
    const modeName = (value: string) => viewOf(value)?.short ?? shortChoice(value) ?? declaredChoice(value) ?? t.chat.modeNames[value] ?? value;
    // 菜单项下的一行后果说明（对照 Kimi 权限菜单）：声明过的档用启动项说明，
    // Claude 运行中才有的 auto/dontAsk 按值补；其他维度不配。
    const modeDesc = (value: string) => viewOf(value) ? viewOf(value)?.desc : permissionOption?.id !== dimension ? undefined
      : declaredOf(value)
        ? launchChoiceSub(t, permissionOption, declaredOf(value)!, false)
        : t.chat.modeDesc[value];
    // 休眠态（connected=false，进程不在）的权限维度换一套语义：此时切「活进程的
    // 模式」意味着先把会话拉起来再循环按键，而且循环够不着 bypassPermissions 这类
    // 只能在启动参数里给的档位。故这颗胶囊改卖「下一次恢复用什么权限」——选择写进
    // resumePermission，随下一次发送经 ensureWritableTerminal 作为启动参数下发并
    // 由后端持久化，与终端封面、接管横幅里的改选共用同一个状态。后台会话除外
    //（daemon 托管，我们恢复不了它）。
    // 选项清单与 resumePermissionPicker 共用同一份构造（permissionChoiceOptions）。
    const resumeChoices = permissionOption && dimension === permissionOption.id
      && history && !history.connected && !history.background && !dirGone
      ? permissionChoiceOptions.map((option) => ({ ...option, inputs: [] }))
      : null;
    const resumePick = resumeChoices !== null;
    // 只有 cycle 键的维度（claude 权限模式）用**屏幕回显标记**派生下拉：那些标记
    // 是 provider 文档承诺的稳定文本，每条对应一个可达模式值——用户要选的是模式，
    // 不是按几次快捷键。选中后由 cycleToMode 循环按到位（见它的注释）。
    const derived = (control?.screen_markers ?? []).map((marker) => ({
      value: marker.value,
      label: viewOf(marker.value)?.label ?? t.chat.modeNames[marker.value] ?? marker.value,
      inputs: [],
    }));
    // 三个来源（恢复档位/插件直达项/回显标记派生）统一带 label，渲染处不再各自查表。
    const allOptions = resumeChoices ?? (viaSettings && views
      ? views
        // 经会话服务切的栏不列没有服务端片段的档（Codex「按配置」会话里做不到，做空 M6）。
        .filter((view) => launchOption?.switch !== "server" || launchOption.choices.some((choice) => choice.id === view.value && choice.server))
        .map((view) => ({ value: view.value, label: view.label, inputs: [] as { data: string; submit: boolean }[] }))
      : control?.options?.length
        ? control.options.map((option) => ({ ...option, label: viewOf(option.value)?.label ?? modeName(option.value) }))
        : control?.cycle_input ? derived : []);
    const canCycle = Boolean(control?.cycle_input);
    // 只靠轮换键切、回显里有计划模式的权限栏（Claude 终端会话）：计划从权限菜单里拿出来，
    // 旁边单独一颗「计划：开/关」，和 Kimi、Codex 的计划开关同一个样子。计划和权限不互斥
    // （2026-12-01 用户原话见 claude 插件 work 栏），混在一张权限清单里像是二选一。
    const planSplit = !resumePick && !viaSettings && !control?.options?.length && canCycle
      && dimension === permissionDimension && derived.some((option) => option.value === "plan");
    const options = planSplit ? allOptions.filter((option) => option.value !== "plan") : allOptions;
    const planOn = planSplit && state?.value === "plan";
    // 计划开着时，权限胶囊和菜单照旧显示进计划之前那一档（不知道时显示维度名）。
    const shownValue = planOn ? beforePlanRef.current[dimension] : state?.value;
    const interactive = options.length > 0 || canCycle || !!control?.menu_command;
    // 每一档此刻是 可用 / 排队 / 置灰（chat/availability）。休眠态的恢复改选只落状态、不碰终端，不参与。
    const menuAvailability = modeMenuAvailability(t, {
      launchOption: resumePick ? null : launchOption, control, options, tone,
      currentValue: shownValue ?? null, skip: resumePick,
    });
    const buttonAvailability = options.length === 0 && interactive
      ? controlAvailability(t, { mechanism: modeButtonMechanism(control), tone }) : null;
    const buttonBlocked = buttonAvailability?.state === "disabled" ? buttonAvailability.reason : null;
    const label = t.chat.modeDimensions[dimension] ?? dimension;
    // 按钮只显示当前值（「跳过权限检查」），维度名（「权限模式」）不再做前缀
    // ——它在 aria-label 与 tooltip 里，占位不解释（实拍反馈「多此一举」）。
    // 状态未知时退回维度名：孤零零一个「—」没人知道这颗按钮是干嘛的。
    // 休眠态显示「下一次恢复将生效的档」：用户改选 > 会话存的启动档 > transcript
    // 回读的旧模式。存档比回读值更权威——恢复回放的就是它。
    const nextResume = resumePermission || storedPermission?.id || "";
    const value = resumePick && nextResume && permissionOption
      ? (permissionOption.choices.some((choice) => choice.id === nextResume)
        ? launchChoiceName(t, permissionOption, permissionOption.choices.find((choice) => choice.id === nextResume)!)
        : nextResume)
      : state && shownValue ? modeName(shownValue) : label;
    // 高风险档（跳过权限确认一类，插件在启动选项里声明 risk）：按钮与菜单项用危险色
    // （对照 Kimi 的 perm-pill：完全放行=红）。权限给到多大，扫一眼底栏就该知道——
    // 与普通档同色的话，忘了自己开过「跳过权限检查」是常态。
    const riskOf = (id: string | undefined) => !!id && permissionOption?.id === dimension
      && !!permissionOption.choices.find((choice) => choice.id === id)?.risk;
    const risky = riskOf(resumePick ? nextResume : shownValue);
    // 图标按当前档变化（第四轮 L4）：手机上胶囊只剩图标，不点开也看得出现在是哪一档。
    const iconName = modeIconName(launchOption ?? (permissionOption?.id === dimension ? permissionOption : undefined), dimension, resumePick ? nextResume : shownValue);
    const unreachable = (value: string) => unreachableModes.has(`${dimension}:${value}`);
    const markUnreachable = (value: string) => setUnreachableModes((current) => new Set(current).add(`${dimension}:${value}`));
    const pill = <div className="chat-model" key={dimension} ref={modeMenu === dimension ? modeMenuUi.ref : undefined} onKeyDown={modeMenu === dimension ? modeMenuUi.onKeyDown : undefined}>
      <button
        ref={(node) => {
          if (modeMenu === dimension) assignRef(modeMenuUi.btnRef, node);
          if (dimension === permissionDimension) permissionButtonRef.current = node;
        }}
        type="button"
        className={"chat-model-button chat-mode-button" + (risky ? " is-risk" : "")}
        // 输入框被锁（终端在等选择 / 外部占用 / 已结束 / 已被接替）时一并锁住：此时切模式
        // 会把按键打进 CLI 的选择器，或替一个发不出消息的会话改档（backlog 仍存在第 3 条）。
        // 休眠态的恢复改选例外：它只落状态不碰终端，门卡里「恢复会话」用的正是这个选择。
        disabled={!interactive || (composerDisabled && !resumePick)}
        // 发送在途用 aria-disabled 不用 disabled：刚从菜单选完、焦点正落回这颗钮时置 disabled，
        // 焦点会被踢到 body（走查 C-1，p3-mode-kbd-pick 选完 activeElement=BODY）。
        aria-disabled={sending || buttonBlocked !== null || undefined}
        // aria-label 保持简短的动作名（屏幕阅读器要的是「做什么」，不是解释）；
        // 轮换与下拉的差异放在下面的 tooltip 里说。
        // 带上当前档的短名（第四轮 L4）：手机上按钮只剩图标，读屏要能报出现在是哪一档。
        aria-label={interactive ? `${t.chat.switchMode}: ${label} · ${value}` : `${label} · ${value}`}
        aria-expanded={options.length > 0 ? modeMenu === dimension : undefined}
        // 两种交互要分开说：有 options 是「打开菜单挑一个」，只有 cycle_input 的
        // （codex 的协作模式）是「按一次跳下一个」，没有直达某个值的办法。
        // 休眠态的恢复改选另有一套说明（选了会记住，之后的恢复自动沿用）。
        // 提示里带上当前值：窄主列下按钮只留图标（data-narrow），当前是哪个模式只能从这里看。
        data-tip={buttonBlocked ?? (resumePick ? t.chat.resumePermissionTip : interactive ? `${options.length > 0 ? t.chat.switchMode : t.chat.cycleMode}: ${value}` : undefined)}
        onClick={() => {
          if (sending || buttonBlocked !== null) return;
          // 与模型菜单互斥：同时只开一个。
          if (options.length > 0) {
            setModelPickerOpen(false);
            setModeMenu((open) => open === dimension ? null : dimension);
            // 打开菜单时读一次当前值：Antigravity 的审批模式只在底栏原文里
            // （`auto · Gemini 4 Neon · high`），按插件声明的屏幕标记认。不轮询。
            const markers = control?.screen_markers ?? [];
            if (modeMenu !== dimension) void sessionSettings.syncLive();
            if (markers.length > 0 && modeMenu !== dimension) {
              void managedTerminalScreen(sessionId).then((lines) => {
                const value = lines ? modeFromScreen(lines.join("\n"), markers) : null;
                if (value) setHistory((current) => current ? { ...current, agentModes: [...current.agentModes.filter((mode) => mode.dimension !== dimension), { dimension, value }] } : current);
              }).catch(() => {});
            }
          }
          // 无 options 也无回显标记（纯盲切）时才退回「按一次跳下一个」。
          else if (control?.menu_command) void openTerminalMenu(control.menu_command);
          else if (control?.cycle_input) void changeMode(dimension, [{ data: control.cycle_input, submit: false }], undefined, control.screen_markers);
        }}
      >
        {/* 权限 pill 的图标与短文案（对齐 Kimi 的 perm-pill）。同模型按钮：标签套 span 防挤压竖排。 */}
        {/* 图标按维度分：计划开关是灯泡、Agent 是 Agent 图标，只有权限一类用盾牌——两颗同样的盾牌看不出谁是谁（实拍）。 */}
        <span className="chat-mode-icon" aria-hidden="true" data-icon={iconName}>
          <Icon glyph={modeIconGlyph(iconName)} size={14} />
        </span>
        <span className="chat-model-label">{value}</span>
        {options.length > 0
          ? <Icon glyph={icChevronDown} size={12} className="chat-model-chevron" />
          // 双向箭头而不是圆形箭头：后者在任何界面里都读作「刷新」，
          // 而这里的语义是「在几个值之间轮换」。
          : canCycle && <Icon glyph={icArrowLeftRight} size={12} />}
      </button>
      {/* 手机上换成底部面板（对照 Kimi 手机端的模式切换）：内容同一份，仍挂在 modeMenuUi.ref
          容器里，点面板内不算「点外面」，Esc/点外关闭照旧由菜单负责。 */}
      {modeMenu === dimension && options.length > 0 && <SheetOnPhone phone={compactChrome} title={label} onClose={() => setModeMenu(null)} ownsEscape={false}><div className={compactChrome ? "chat-sheet-list" : "dd-menu chat-model-menu"} role="menu">
        {/* 此刻点了会怎样由 chat/availability 统一定：会排到稍后自动执行的先在菜单顶上说明，
            做不成的档置灰并把原因写在档名下面。只按键轮换的（claude 的 Shift+Tab）回合中照常可切。 */}
        {menuAvailability.queuedNote && (
          <div className="chat-model-quick-status" role="status">{menuAvailability.queuedNote}</div>
        )}
        {options.map((option, optionIndex) => {
          // 休眠态未改选时高亮存的那档（「沿用」的具象化）；没存值高亮空占位项。
          const active = resumePick
            ? (resumePermission || storedPermission?.id || "") === option.value
            : shownValue === option.value;
          const availability = menuAvailability.items[optionIndex];
          const blockedReason = active ? null
            : unreachable(String(option.value)) ? t.chat.modeUnreachableHere
              : availability.state === "disabled" ? availability.reason : null;
          const busyBlocked = blockedReason !== null;
          // 置灰的档：说明行换成原因（什么时候能用、该去哪里做）。
          const optionDesc = blockedReason ?? modeDesc(String(option.value));
          // 权限档菜单：每档配统一图标，分区之间画分隔线（2026-12-01 用户要求）。
          const optionView = viewOf(String(option.value));
          const previousSection = optionIndex > 0 ? viewOf(String(options[optionIndex - 1].value))?.section : undefined;
          const sep = optionIndex > 0 && optionView?.section !== undefined && optionView.section !== previousSection
            ? <div className="chat-model-sep" role="separator" key={"sep:" + option.value} />
            : null;
          return [sep, <button
            type="button"
            key={option.value}
            role="menuitem"
            // aria-disabled 而不是 disabled：项仍可用方向键走到、读屏念得到，只是点了不动。
            aria-disabled={busyBlocked || undefined}
            // 说明行不进名字（同 Dropdown 的 dd-sub），读屏名字只报档名。
            aria-label={optionDesc ? option.label : undefined}
            aria-describedby={optionDesc ? `chat-mode-desc-${dimension}-${option.value}` : undefined}
            className={"chat-model-item" + (active ? " is-active" : "") + (riskOf(String(option.value)) ? " is-risk" : "")}
            onClick={() => {
              if (busyBlocked) return;
              // 选完把焦点还给触发钮：菜单项随菜单卸载，不接住焦点就掉到 body，
              // 键盘用户得从窗口顶上重新 Tab（走查 C-1）。同 Dropdown/PillSelect 的做法。
              // 手机是底部面板、触屏操作，程序化聚焦只会在 WebKit 上画出一圈焦点环，不做。
              const trigger = modeMenuUi.btnRef.current;
              if (!compactChrome) trigger?.focus();
              setModeMenu(null);
              // 恢复改选只落状态、不碰终端——生效点在下一次恢复的启动参数上。
              // 选回存的那档 = 沿用（置空，不写覆盖）。
              if (resumePick) {
                setResumePermission(
                  storedPermission && String(option.value) === storedPermission.id ? "" : String(option.value),
                );
                return;
              }
              if (active) return; // 已经是这个模式，别白按一圈
              // 经会话服务 / 带参重启的栏交给 useSessionSettings。
              if (viaSettings) {
                sessionSettings.request({ modes: { [dimension]: String(option.value) }, label: viewOf(String(option.value))?.short ?? option.label });
                return;
              }
              // 运行中 / 有待批审批：和会话服务、重启路线一样排到这一轮之后，同一套提示（SPEC 终态 2）。
              // 只排要打字的直达输入（Kimi `/plan on` 等）；Claude 的循环快捷键回合中照常可按。
              if (mustDefer(tone) && option.inputs.length > 0) {
                sessionSettings.request({
                  modes: { [dimension]: String(option.value) },
                  label: modeName(String(option.value)),
                  terminal: [{ kind: "mode", dimension, value: String(option.value), inputs: option.inputs, cycleInput: control?.cycle_input ?? null, markers: control?.screen_markers ?? [] }],
                });
                return;
              }
              // 有直达输入的走它；只有 cycle 键的（派生项 inputs 为空）循环按到位。
              if (option.inputs.length > 0) {
                void changeMode(dimension, option.inputs, option.value, control?.screen_markers ?? []);
              } else if (control?.cycle_input) {
                // 转满一圈没到：记下这档，重开面板让它在原处置灰、写原因，不在输入框下报错。
                void cycleToMode(dimension, String(option.value), control.cycle_input, control.screen_markers ?? [], () => {
                  markUnreachable(String(option.value));
                  setModeMenu(dimension);
                });
              }
            }}
          >
            {optionView?.tier && <span className="chat-model-icon" aria-hidden="true"><Icon glyph={permissionTierGlyph(optionView.tier)} size={14} /></span>}
            <span className="chat-model-item-text">
              <span className="chat-model-item-name">{option.label}</span>
              {optionDesc && <span className="chat-model-item-desc" id={`chat-mode-desc-${dimension}-${option.value}`}>{optionDesc}</span>}
            </span>
            {!resumePick && viewOf(String(option.value))?.detail && <span className="chat-model-item-detail">{viewOf(String(option.value))?.detail}</span>}
            {/* 对勾占固定槽位（未选中行也占），右侧 CLI 原名列各行右缘对齐（第三轮 C5）。 */}
            <span className="chat-model-check-slot" aria-hidden="true">{active && <Icon glyph={icCheck} size={16} className="chat-model-check" />}</span>
          </button>];
        })}
      </div></SheetOnPhone>}
    </div>;
    if (!planSplit || !control?.cycle_input) return pill;
    const cycleInput = control.cycle_input;
    const planBlocked = !planOn && unreachable("plan");
    return [pill, <div className="chat-model" key={dimension + ":plan"}>
      <button
        type="button"
        className="chat-model-button chat-mode-button"
        disabled={composerDisabled}
        aria-disabled={sending || planBlocked || undefined}
        aria-pressed={planOn}
        aria-label={t.modes.plan(planOn)}
        data-tip={planBlocked ? t.chat.modeUnreachableHere : t.chat.planChipTip(planOn)}
        onClick={() => {
          if (sending || planBlocked) return;
          setModeMenu(null);
          // 关：切回进计划之前那档；不知道是哪档时回到「请求批准」（Claude 的 default）。
          const target = planOn ? (beforePlanRef.current[dimension] ?? "default") : "plan";
          void cycleToMode(dimension, target, cycleInput, control.screen_markers ?? [], () => markUnreachable(target));
        }}
      >
        <span className="chat-mode-icon" aria-hidden="true" data-icon={planOn ? "lightbulb-on" : "lightbulb"}>
          <Icon glyph={modeIconGlyph(planOn ? "lightbulb-on" : "lightbulb")} size={14} />
        </span>
        <span className="chat-model-label">{t.modes.plan(planOn)}</span>
      </button>
    </div>];
  })}</>;
}
