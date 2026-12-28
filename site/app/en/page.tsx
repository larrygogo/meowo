import type { Metadata } from "next";
import HomeContent from "@/components/pages/HomeContent";

export const metadata: Metadata = {
  title: "Meowo: Desktop workbench for AI coding agents",
  description:
    "Meowo is a desktop app for using several AI coding CLIs at once: deep integration for Claude Code, Codex, Kimi Code, Antigravity CLI, OpenCode, Grok and Qwen Code, plus 36 basic-tier CLIs. Sessions open in the chat window by default, next to changes, file editing, Git branches, a terminal and a browser. The island alerts you when a session waits, and you can handle it on your phone over LAN, Tailscale or P2P. Open source, MIT, Windows and macOS.",
  alternates: { canonical: "/en/", languages: { "zh-CN": "/", en: "/en/" } },
};

export default function HomeEn() {
  return <HomeContent lang="en" />;
}
