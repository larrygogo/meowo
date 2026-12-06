import { CheckIcon, ChevronDownIcon } from "../sticker/icons";
import { folderName, pathKey, tildePath } from "../../paths";
import { useWorkspaces, workspaceOf } from "../../workspaces";
import { useMenuPopup } from "../menu";
import { useT } from "../../i18n";
import { Icon } from "../../icons/Icon";
import { icFolder, icFolders, icPin } from "../../icons/glyphs";
import { icFolderPlus } from "../../icons/glyphs.chat";

/// 新建会话页的工作区选择（对照 Kimi Code：输入框上方单独一个「📁 名字 ⌃」，菜单分
/// 「最近的文件夹」一节——名字白、路径灰，选中项整行底色加灰勾——再隔一条线放「选择文件夹…」）。
/// 不用通用 Dropdown：它的副标题是风险说明的红字、选中项是蓝字，放在这里路径一排全红（用户实拍）。
/// 开合、点外关、Esc、方向键都走同一个 useMenuPopup。


const NL = String.fromCharCode(10);

/// 工作区用叠起的两个文件夹，文件夹用单个：两者常同名（新建工作区默认取第一个文件夹的名字），只看名字分不出。
function FolderIcon({ plus = false, workspace = false }: { plus?: boolean; workspace?: boolean }) {
  return (
    <Icon glyph={plus ? icFolderPlus : workspace ? icFolders : icFolder} size={14} />
  );
}

export function WorkspacePicker({ cwd, dirs, pinned = [], onTogglePin, onPick, onPickFolder, onCreateWorkspace }: {
  /** 当前工作区（空 = 还没选）。 */
  cwd: string;
  /** 最近的文件夹（已含预填目录）。 */
  dirs: readonly string[];
  /** 固定的常用工作区（设置里的 pinned_workspaces）：单列「已固定」一节排在最前。 */
  pinned?: readonly string[];
  /** 行尾图钉：固定 / 取消固定。不给就不出图钉。 */
  onTogglePin?: (dir: string, pinned: boolean) => void;
  onPick: (dir: string) => void;
  /** 「选择文件夹…」：走系统目录对话框。 */
  onPickFolder: () => void;
  /** 「新建工作区…」：起名字、挂多个文件夹（虚拟工作区）。不给就不出这一项（手机本期不做）。 */
  onCreateWorkspace?: () => void;
}) {
  const t = useT();
  // 虚拟工作区显示名字和「N 个文件夹」；名册变了要重渲染。
  const workspaces = useWorkspaces();
  const { open, setOpen, pos, ref, btnRef, menuRef, toggle, onKeyDown } = useMenuPopup({ align: "left" });
  const current = cwd ? pathKey(cwd) : null;
  const currentWs = workspaceOf(cwd || null);
  const choose = (action: () => void) => {
    setOpen(false);
    btnRef.current?.focus();
    action();
  };
  // 只有 Meowo 里建的才叫工作区（2026-12-06 用户），所以菜单分「工作区」「文件夹」两节，不再按
  // 固定与否另起一节；固定的在各自节里排最前（行尾图钉亮着）。预填目录不在清单里时 dirs 已把它补在最前。
  const pinnedKeys = new Set(pinned.map(pathKey));
  const pinRank = new Map(pinned.map((dir, index) => [pathKey(dir), index]));
  const pinnedFirst = (list: readonly string[]) => [
    ...list.filter((dir) => pinnedKeys.has(pathKey(dir))).sort((a, b) => pinRank.get(pathKey(a))! - pinRank.get(pathKey(b))!),
    ...list.filter((dir) => !pinnedKeys.has(pathKey(dir))),
  ];
  // 工作区直接读名册、始终列全，不跟最近用过的文件夹抢那几个名额（最近目录只取前 8 个）；新建后立刻出现。
  // 「从列表中移除」过的不列（又用过就重新显示，后端算好 hidden）。
  const virtualDirs = pinnedFirst(workspaces.filter((ws) => !ws.hidden).map((ws) => ws.hub));
  const virtualKeys = new Set(workspaces.map((ws) => pathKey(ws.hub)));
  const folderDirs = pinnedFirst(dirs.filter((dir) => !virtualKeys.has(pathKey(dir))));
  const row = (dir: string) => {
    const isPinned = pinnedKeys.has(pathKey(dir));
    const selected = pathKey(dir) === current;
    const virtual = workspaceOf(dir);
    // 图钉是行内第二个按钮，不能嵌进选项按钮里：外面包一层，图钉绝对定位在行尾。
    return (
      <div key={dir} className={"nsp-ws-row" + (isPinned ? " is-pinned" : "")}>
        <button
          type="button"
          role="option"
          aria-selected={selected}
          className={"nsp-ws-item" + (selected ? " is-selected" : "") + (onTogglePin ? " has-pin" : "")}
          onClick={() => choose(() => onPick(dir))}
        >
          <FolderIcon workspace={!!virtual} />
          <span className="nsp-ws-text">
            <span className="nsp-ws-item-name">{folderName(dir)}</span>
            {virtual
              ? <span className="nsp-ws-item-path" data-tip={virtual.dirs.map((d) => d.path).join(NL)}>{t.chat.wsFolderCount(virtual.dirs.length)}</span>
              : <span className="nsp-ws-item-path path-tail" data-tip={dir}><bdi>{tildePath(dir)}</bdi></span>}
          </span>
          {selected && <CheckIcon className="nsp-ws-check" />}
        </button>
        {onTogglePin && (
          <button
            type="button"
            className="nsp-ws-pin"
            aria-pressed={isPinned}
            aria-label={`${isPinned ? t.chat.wsUnpin : t.chat.wsPin} ${folderName(dir)}`}
            data-tip={isPinned ? t.chat.wsUnpin : t.chat.wsPinTip}
            // 只切固定，不选中、不关菜单：常是一口气固定好几个。
            onClick={(event) => { event.stopPropagation(); onTogglePin(dir, !isPinned); }}
          >
            <Icon glyph={icPin} size={14} />
          </button>
        )}
      </div>
    );
  };
  return (
    <div className="nsp-ws" ref={ref} onKeyDown={onKeyDown} data-testid="nsp-workspace">
      <button
        ref={btnRef}
        type="button"
        className={"nsp-ws-btn" + (open ? " open" : "") + (cwd ? "" : " is-empty")}
        aria-haspopup="listbox"
        aria-expanded={open}
        // 工作区的提示列出它挂的文件夹（中枢目录路径对用户没有意义），与侧栏分组头一致。
        data-tip={currentWs ? currentWs.dirs.map((d) => d.path).join(NL) : cwd || undefined}
        onClick={toggle}
      >
        <FolderIcon workspace={!!currentWs} />
        <span className="nsp-ws-name">{cwd ? folderName(cwd) : t.newSession.chooseWorkspace}</span>
        <ChevronDownIcon className="nsp-ws-chev" />
      </button>
      {open && (
        // 宽度随内容（路径要看全），不钉成按钮宽：pos.width 不用。
        <div className="nsp-ws-menu" role="listbox" ref={menuRef} style={{ position: "fixed", top: pos.top, bottom: pos.bottom, left: pos.left }}>
          {/* 两个新建动作放最上面：放在列表底下要滚过一长串目录才看得到，用户找不到新建工作区
              （2026-12-06：「在新建会话里面都没有看到」）。顺序与侧栏工作区页签一致。 */}
          {onCreateWorkspace && (
            <button type="button" role="option" aria-selected={false} className="nsp-ws-item is-action" data-testid="nsp-ws-create" onClick={() => choose(onCreateWorkspace)}>
              <FolderIcon plus />
              <span className="nsp-ws-text"><span className="nsp-ws-item-name">{t.chat.wsCreate}</span></span>
            </button>
          )}
          <button type="button" role="option" aria-selected={false} className="nsp-ws-item is-action" onClick={() => choose(onPickFolder)}>
            <FolderIcon />
            <span className="nsp-ws-text"><span className="nsp-ws-item-name">{t.newSession.pickFolder}</span></span>
          </button>
          {(folderDirs.length > 0 || virtualDirs.length > 0) && <div className="nsp-ws-sep" role="separator" />}
          {virtualDirs.length > 0 && <div className="nsp-ws-section">{t.chat.sidebarWorkspaces}</div>}
          {virtualDirs.map(row)}
          {folderDirs.length > 0 && <div className="nsp-ws-section">{t.newSession.folders}</div>}
          {folderDirs.map(row)}
        </div>
      )}
    </div>
  );
}
