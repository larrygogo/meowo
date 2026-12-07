// 测试专用：面板外壳改成「model + 外壳参数」之前，测试按散装参数写的。这里把散装参数拆回去，
// 测试照旧按会话数据逐项给，渲染的仍是真实外壳与真实页签。生产代码不引用本文件。
import type { ComponentProps } from "react";
import { SidePanel as SidePanelShell } from "../../views/chat/SidePanel";
import { RemotePanel } from "./RemotePanel";
import type { SessionPanelModel } from "./model";

type ModelFields = Partial<Omit<SessionPanelModel, "cwd" | "onMention" | "onInsertPrompt" | "lead">> & {
  cwd: string;
  onMention?: SessionPanelModel["onMention"];
  onInsertPrompt?: SessionPanelModel["onInsertPrompt"];
  lead?: SessionPanelModel["lead"];
};

export function testPanelModel(fields: ModelFields): SessionPanelModel {
  return {
    sessionId: null,
    summary: null,
    repos: null,
    selectedRoot: null,
    onSelectRoot: () => {},
    onChanged: () => {},
    comments: [],
    onAddComment: () => {},
    onRemoveComment: () => {},
    touchedPaths: [],
    turnTouchedPaths: [],
    browserSuggestions: [],
    ...fields,
    onMention: fields.onMention ?? null,
    onInsertPrompt: fields.onInsertPrompt ?? null,
    lead: fields.lead ?? null,
  };
}

type SidePanelShellProps = Omit<ComponentProps<typeof SidePanelShell>, "model">;

/** 按旧的散装参数渲染桌面 SidePanel。 */
export function LegacySidePanel(props: SidePanelShellProps & ModelFields) {
  const { state, actions, shells, panes, width, ...fields } = props;
  return <SidePanelShell model={testPanelModel(fields)} state={state} actions={actions} shells={shells} panes={panes} width={width} />;
}

type RemoteShellProps = Omit<ComponentProps<typeof RemotePanel>, "model">;

/** 按旧的散装参数渲染手机面板（原 GitDiffView 外壳）。 */
export function LegacyRemotePanel(props: RemoteShellProps & ModelFields) {
  const { width, collapsed, maximized, onCollapse, onToggleMaximize, activeTab, onTabChange, ...fields } = props;
  return (
    <RemotePanel
      model={testPanelModel(fields)}
      width={width}
      collapsed={collapsed}
      maximized={maximized}
      onCollapse={onCollapse}
      onToggleMaximize={onToggleMaximize}
      activeTab={activeTab}
      onTabChange={onTabChange}
    />
  );
}
