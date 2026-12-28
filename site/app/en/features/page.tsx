import type { Metadata } from "next";
import FeaturesContent from "@/components/pages/FeaturesContent";

export const metadata: Metadata = {
  title: "Features · Meowo",
  description:
    "Meowo features: the chat window, multi-folder workspaces, file editing and Git branches/history, subtasks, a right panel with Changes, Files, Terminal and Browser, phone access and P2P direct connection, the island, quota and context, multiple accounts and API relay, proxy settings, and an agent capability matrix.",
  alternates: { canonical: "/en/features/", languages: { "zh-CN": "/features/", en: "/en/features/" } },
};

export default function FeaturesEn() {
  return <FeaturesContent lang="en" />;
}
