import type { ComponentProps, ReactNode } from "react";
import { ImageAnnotator } from "../../views/chat/ImageAnnotator";
import { ModelPicker } from "../../views/chat/ModelPicker";
import { QuickSwitcher, RenameModal, ShortcutSheet } from "../../views/chat/WindowModals";

export type ChatWindowDialogsProps = {
  annotation: ComponentProps<typeof ImageAnnotator> | null;
  rename: ComponentProps<typeof RenameModal> | null;
  quickSwitcher: ComponentProps<typeof QuickSwitcher> | null;
  shortcuts: ComponentProps<typeof ShortcutSheet> | null;
  modelMarket: ComponentProps<typeof ModelPicker> | null;
  children?: ReactNode;
};

export function ChatWindowDialogs({ annotation, rename, quickSwitcher, shortcuts, modelMarket, children }: ChatWindowDialogsProps) {
  return <>
    {annotation && <ImageAnnotator key={annotation.path} {...annotation} />}
    {rename && <RenameModal {...rename} />}
    {quickSwitcher && <QuickSwitcher {...quickSwitcher} />}
    {shortcuts && <ShortcutSheet {...shortcuts} />}
    {children}
    {modelMarket && <ModelPicker {...modelMarket} />}
  </>;
}
