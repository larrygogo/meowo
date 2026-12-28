"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { RELEASE_LATEST, RELEASES } from "@/lib/site";
import type { Asset, Release } from "@/lib/release";
import { AppleIcon, DownloadIcon, WindowsIcon } from "@/components/icons";
import { withLang, type Lang } from "@/lib/i18n";

type DetectedPlatform = "windows" | "macos-arm" | "macos-intel" | "macos" | null;
type StartedKey = "win" | "mac-arm" | "mac-intel";
type UADataArch = { getHighEntropyValues?: (hints: string[]) => Promise<{ architecture?: string }> };

const WINGET_CMD = "winget install --id larrygogo.Meowo --exact";

function detectBase(): "windows" | "macos" | null {
  if (typeof navigator === "undefined") return null;
  const ua = navigator.userAgent;
  if (/iPhone|iPad|iPod|Android/i.test(ua)) return null;
  if (/Mac/i.test(ua)) return navigator.maxTouchPoints > 1 ? null : "macos";
  if (/Win/i.test(ua)) return "windows";
  return null;
}

async function detectPlatform(): Promise<DetectedPlatform> {
  const base = detectBase();
  if (base !== "macos") return base;
  const uaData = (navigator as unknown as { userAgentData?: UADataArch }).userAgentData;
  if (!uaData?.getHighEntropyValues) return "macos";
  try {
    const { architecture } = await uaData.getHighEntropyValues(["architecture"]);
    if (architecture === "arm") return "macos-arm";
    if (architecture === "x86") return "macos-intel";
  } catch {
    // 浏览器拒绝返回高熵架构时维持未知，按默认 Apple 芯片高亮
  }
  return "macos";
}

// 避免从 lib/release.ts 值导入，防止 webpack 将 node:fs / node:https 打进客户端包。
function formatSize(bytes: number) {
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function assetSub(asset: Asset | null, fallback: string) {
  return asset ? `${asset.name} · ${formatSize(asset.size)}` : fallback;
}

function parseStarted(raw: string | null): StartedKey | null {
  if (raw === "win" || raw === "mac-arm" || raw === "mac-intel") return raw;
  return null;
}

const COPY = {
  zh: {
    win: {
      meta: "x64 安装包 · Windows 10 / 11",
      btn: "下载 .exe",
      fallback: "在 GitHub Releases 里选 x64-setup.exe",
      smartScreen: "首次运行可能出现「Windows 已保护你的电脑」：Windows 安装包暂时没有代码签名，点「更多信息」→「仍要运行」即可。安装包由 GitHub Actions 从公开源码构建，应用内自动更新另有 minisign 签名校验。",
      wingetLabel: "也可以通过 winget 安装：",
      copy: "复制",
      copied: "已复制",
      verifyPre: "如需核对安装包来源与文件信息，请前往 ",
      verifyLink: "GitHub Releases",
      verifyPost: "（当前 Release API 不提供 SHA-256 摘要，请认准官方仓库 larrygogo/meowo 发布的资产）。",
    },
    mac: {
      meta: "Apple 芯片与 Intel 各一个 DMG · ≥ Sonoma",
      btnArm: "下载 .dmg（Apple 芯片）",
      btnIntel: "下载 .dmg（Intel）",
      fallbackArm: "在 GitHub Releases 里选 aarch64.dmg",
      fallbackIntel: "在 GitHub Releases 里选 x64.dmg",
      hint: "不确定芯片：苹果菜单 → 关于本机，看「芯片」一行",
      note: "macOS 安装包已签名并公证。首次通过外部终端（Terminal / iTerm2）打开会话时，系统会请求「自动化」授权，允许即可。",
    },
    started: {
      dismiss: "关闭提示",
      winTitle: "正在下载 Windows 安装包，接下来只需 2 步",
      winSteps: [
        "下载完成后双击 -setup.exe。若提示「Windows 已保护你的电脑」，点「更多信息」→「仍要运行」。",
        "打开 Meowo 后在设置里安装或登录 CLI，遇到拦截或 hook 问题可看",
      ],
      winDocs: "首次打开排查",
      macArmTitle: "正在下载 macOS（Apple 芯片）安装包",
      macIntelTitle: "正在下载 macOS（Intel）安装包",
      macSteps: [
        "打开 .dmg，把 Meowo 拖进「应用程序」后双击启动（已签名公证）。",
        "如果下错了芯片架构，可在下方改选 ",
      ],
      macAltArm: "Apple 芯片版",
      macAltIntel: "Intel 版",
      macStepsTail: "；安装与接入排查见",
    },
  },
  en: {
    win: {
      meta: "x64 installer · Windows 10 / 11",
      btn: "Download .exe",
      fallback: "Pick x64-setup.exe in GitHub Releases",
      smartScreen: "On first run Windows may show “Windows protected your PC”: the installer isn't code-signed yet. Click “More info” → “Run anyway”. Builds come from GitHub Actions using public source, and in-app updates verify a minisign signature.",
      wingetLabel: "Or install with winget:",
      copy: "Copy",
      copied: "Copied",
      verifyPre: "To verify the download source and asset details, check ",
      verifyLink: "GitHub Releases",
      verifyPost: " (the release API doesn't publish SHA-256 checksums yet; make sure it comes from larrygogo/meowo).",
    },
    mac: {
      meta: "Separate DMG for Apple silicon and Intel · ≥ Sonoma",
      btnArm: "Download .dmg (Apple silicon)",
      btnIntel: "Download .dmg (Intel)",
      fallbackArm: "Pick aarch64.dmg in GitHub Releases",
      fallbackIntel: "Pick x64.dmg in GitHub Releases",
      hint: "Not sure which chip? Apple menu → About This Mac, see the Chip line",
      note: "macOS builds are signed and notarized. The first time a session opens in an external terminal (Terminal / iTerm2), macOS asks for Automation permission; allow it.",
    },
    started: {
      dismiss: "Dismiss",
      winTitle: "Downloading the Windows installer (2 quick steps next)",
      winSteps: [
        "Once downloaded, run the -setup.exe file. If SmartScreen shows “Windows protected your PC”, click “More info” → “Run anyway”.",
        "Open Meowo and install or sign in to a CLI from Settings. For setup help, see ",
      ],
      winDocs: "first-launch troubleshooting",
      macArmTitle: "Downloading macOS (Apple silicon)",
      macIntelTitle: "Downloading macOS (Intel)",
      macSteps: [
        "Open the .dmg, drag Meowo to Applications, and launch it (signed and notarized).",
        "Picked the wrong chip? Grab the ",
      ],
      macAltArm: "Apple silicon build",
      macAltIntel: "Intel build",
      macStepsTail: " below, or see ",
    },
  },
} as const;

export default function DownloadCards({ lang, release }: { lang: Lang; release: Release | null }) {
  const c = COPY[lang];
  const docs = withLang(lang, "/docs");
  const [platform, setPlatform] = useState<DetectedPlatform>(null);
  const [started, setStarted] = useState<StartedKey | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    let alive = true;
    void detectPlatform().then((p) => {
      if (alive) setPlatform(p);
    });
    // 从 window.location.search 读取避免 Next.js 静态导出时 useSearchParams 需要额外 Suspense 边界。
    const params = new URLSearchParams(window.location.search);
    setStarted(parseStarted(params.get("started")));
    return () => {
      alive = false;
    };
  }, []);

  // 同页始终只高亮一个主按钮，其余降级为 ghost，避免三个绿色实心按钮争夺视觉焦点。
  const primary: StartedKey =
    platform === "macos-intel"
      ? "mac-intel"
      : platform === "macos-arm" || platform === "macos"
        ? "mac-arm"
        : "win";

  const copyWinget = async () => {
    try {
      await navigator.clipboard.writeText(WINGET_CMD);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      /* 剪贴板不可用时保留命令行可选中复制 */
    }
  };

  return (
    <>
      {started && (
        <div className="dl-started" role="status">
          <div className="dl-started-head">
            <h2>
              {started === "win"
                ? c.started.winTitle
                : started === "mac-intel"
                  ? c.started.macIntelTitle
                  : c.started.macArmTitle}
            </h2>
            <button
              type="button"
              className="dl-started-close"
              aria-label={c.started.dismiss}
              onClick={() => setStarted(null)}
            >
              ×
            </button>
          </div>
          {started === "win" ? (
            <ol>
              <li>{c.started.winSteps[0]}</li>
              <li>
                {c.started.winSteps[1]}
                <Link href={`${docs}#troubleshoot`}>{c.started.winDocs}</Link>
                {lang === "zh" ? "。" : "."}
              </li>
            </ol>
          ) : (
            <ol>
              <li>{c.started.macSteps[0]}</li>
              <li>
                {c.started.macSteps[1]}
                <a
                  href={
                    (started === "mac-intel" ? release?.macosArm?.url : release?.macosIntel?.url) ??
                    RELEASE_LATEST
                  }
                  onClick={() => setStarted(started === "mac-intel" ? "mac-arm" : "mac-intel")}
                >
                  {started === "mac-intel" ? c.started.macAltArm : c.started.macAltIntel}
                </a>
                {c.started.macStepsTail}
                <Link href={`${docs}#troubleshoot`}>{c.started.winDocs}</Link>
                {lang === "zh" ? "。" : "."}
              </li>
            </ol>
          )}
        </div>
      )}

      <div className="platforms">
        <div className="platform">
          <div className="platform-top">
            <WindowsIcon />
            <h3>Windows</h3>
          </div>
          <p className="meta">{c.win.meta}</p>
          <a
            className={`btn ${primary === "win" ? "btn-primary" : "btn-ghost"} btn-lg`}
            href={release?.windows?.url ?? RELEASE_LATEST}
            onClick={() => setStarted("win")}
          >
            <DownloadIcon />
            {c.win.btn}
          </a>
          <p className="sub">{assetSub(release?.windows ?? null, c.win.fallback)}</p>
          <p className="dl-card-note">{c.win.smartScreen}</p>
          <div className="dl-cmd-wrap">
            <p className="dl-cmd-label">{c.win.wingetLabel}</p>
            <div className="dl-cmd">
              <code>{WINGET_CMD}</code>
              <button type="button" className="dl-cmd-copy" onClick={copyWinget}>
                {copied ? c.win.copied : c.win.copy}
              </button>
            </div>
          </div>
          <p className="dl-card-note">
            {c.win.verifyPre}
            <a href={RELEASES} target="_blank" rel="noopener noreferrer">
              {c.win.verifyLink}
            </a>
            {c.win.verifyPost}
          </p>
        </div>

        <div className="platform">
          <div className="platform-top">
            <AppleIcon />
            <h3>macOS</h3>
          </div>
          <p className="meta">{c.mac.meta}</p>
          <a
            className={`btn ${primary === "mac-arm" ? "btn-primary" : "btn-ghost"} btn-lg`}
            href={release?.macosArm?.url ?? RELEASE_LATEST}
            onClick={() => setStarted("mac-arm")}
          >
            <DownloadIcon />
            {c.mac.btnArm}
          </a>
          <p className="sub">{assetSub(release?.macosArm ?? null, c.mac.fallbackArm)}</p>
          <a
            className={`btn ${primary === "mac-intel" ? "btn-primary" : "btn-ghost"} btn-lg`}
            href={release?.macosIntel?.url ?? RELEASE_LATEST}
            onClick={() => setStarted("mac-intel")}
          >
            <DownloadIcon />
            {c.mac.btnIntel}
          </a>
          <p className="sub">{assetSub(release?.macosIntel ?? null, c.mac.fallbackIntel)}</p>
          <p className="sub sub-hint">{c.mac.hint}</p>
          <p className="dl-card-note">{c.mac.note}</p>
        </div>
      </div>
    </>
  );
}
