import type { Metadata } from "next";
import DocsContent from "@/components/pages/DocsContent";

export const metadata: Metadata = {
  title: "文档 · Meowo",
  description:
    "Meowo 文档：工作原理、自动接入 AI 编程 CLI、手动接入 Claude Code、首次打开排查、外部会话、浏览器工具、移动端远程与 P2P 直连、数据与配置文件的位置。",
  alternates: { canonical: "/docs/", languages: { "zh-CN": "/docs/", en: "/en/docs/" } },
};

export default function DocsPage() {
  return <DocsContent lang="zh" />;
}
