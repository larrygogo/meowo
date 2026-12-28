import type { Metadata } from "next";
import FeaturesContent from "@/components/pages/FeaturesContent";

export const metadata: Metadata = {
  title: "功能 · Meowo",
  description:
    "Meowo 的功能：对话窗口、多目录工作区、文件编辑与 Git 分支历史、子任务协作、右侧更改 / 文件 / 终端 / 浏览器面板、手机远程与 P2P 直连、灵动岛、额度与上下文、多账号与 API 中转、网络代理设置，以及各家 Agent 的能力对照。",
  alternates: { canonical: "/features/", languages: { "zh-CN": "/features/", en: "/en/features/" } },
};

export default function FeaturesPage() {
  return <FeaturesContent lang="zh" />;
}
