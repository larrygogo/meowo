import { forwardRef, type ComponentPropsWithoutRef } from "react";
import { enterKeyHint } from "./promptKeys";

type PromptInputProps = Omit<ComponentPropsWithoutRef<"textarea">, "onPaste" | "enterKeyHint"> & {
  onPasteFiles: (files: File[]) => void;
};

// 纯文本由浏览器处理。剪贴板带文件时只添加附件，避免文件名同时粘进正文。
export const PromptInput = forwardRef<HTMLTextAreaElement, PromptInputProps>(function PromptInput(
  { onPasteFiles, ...props }, ref,
) {
  return (
    <textarea
      {...props}
      ref={ref}
      enterKeyHint={enterKeyHint()}
      onPaste={(event) => {
        const files = Array.from(event.clipboardData?.files ?? []);
        if (files.length === 0) return;
        event.preventDefault();
        onPasteFiles(files);
      }}
    />
  );
});
