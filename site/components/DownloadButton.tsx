"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";
import { DownloadIcon } from "./icons";
import type { Asset } from "@/lib/release";
import { withLang, type Lang } from "@/lib/i18n";

// "macos" = 认出是 Mac 但分不清芯片（Safari/Firefox 没有 userAgentData），默认按 Apple 芯片处理，
// 同时在按钮旁提供「Intel Mac？」轻链切换，避免老 Intel 用户误下错包。
type Platform = "windows" | "macos-arm" | "macos-intel" | "macos" | null;
type StartedKey = "win" | "mac-arm" | "mac-intel";

type Props = {
  windows: Asset | null;
  macosArm: Asset | null;
  macosIntel: Asset | null;
  /** 认不出平台、或该平台没有安装包时的去处（下载页 / GitHub releases）。 */
  fallbackHref: string;
  className?: string;
  lang?: Lang;
  /** 当前版本号（如 v0.9.11），紧凑显示在按钮下方。 */
  version?: string;
};

const LABELS = {
  zh: {
    macosArm: "下载 .dmg（Apple 芯片）",
    macosIntel: "下载 .dmg（Intel Mac）",
    windows: "下载 .exe（Windows）",
    latest: "下载最新版",
    osWindows: "Windows x64",
    osMacArm: "macOS Apple 芯片",
    osMacIntel: "macOS Intel",
    osMacUnknown: "macOS（默认 Apple 芯片）",
    intelPrompt: "Intel Mac？",
    armPrompt: "Apple 芯片？",
  },
  en: {
    macosArm: "Download .dmg (Apple silicon)",
    macosIntel: "Download .dmg (Intel Mac)",
    windows: "Download .exe (Windows)",
    latest: "Download latest",
    osWindows: "Windows x64",
    osMacArm: "macOS Apple silicon",
    osMacIntel: "macOS Intel",
    osMacUnknown: "macOS (defaults to Apple silicon)",
    intelPrompt: "Intel Mac?",
    armPrompt: "Apple silicon?",
  },
};

type UADataArch = { getHighEntropyValues?: (hints: string[]) => Promise<{ architecture?: string }> };

// 服务端渲染时还不知道访客的系统，先给一个中性按钮；hydrate 后换成对应平台的直链。
function detectBase(): "windows" | "macos" | null {
  if (typeof navigator === "undefined") return null;
  const ua = navigator.userAgent;
  if (/iPhone|iPad|iPod|Android/i.test(ua)) return null; // 移动端没得下
  // iPadOS 桌面模式 UA 带 "Macintosh"，靠触屏点数排除
  if (/Mac/i.test(ua)) return navigator.maxTouchPoints > 1 ? null : "macos";
  if (/Win/i.test(ua)) return "windows";
  return null;
}

// Mac 的芯片只有 Chromium 系（Chrome / Edge / Arc）能经 userAgentData 报出来；
// Safari 与 Firefox 拿不到，UA 串里 Apple 芯片也伪装成 "Intel Mac OS X"，不能拿它判。
// 认不出时按 Apple 芯片给：Sonoma 能装的机器里 Apple 芯片占绝大多数，同时在旁给 Intel 切换入口。
async function detect(): Promise<Platform> {
  const base = detectBase();
  if (base !== "macos") return base;
  const uaData = (navigator as unknown as { userAgentData?: UADataArch }).userAgentData;
  if (!uaData?.getHighEntropyValues) return "macos";
  try {
    const { architecture } = await uaData.getHighEntropyValues(["architecture"]);
    if (architecture === "arm") return "macos-arm";
    if (architecture === "x86") return "macos-intel";
  } catch {
    // 浏览器拒绝给高熵值时保持未知
  }
  return "macos";
}

export default function DownloadButton({
  windows,
  macosArm,
  macosIntel,
  fallbackHref,
  className = "btn btn-primary btn-lg",
  lang = "zh",
  version,
}: Props) {
  const router = useRouter();
  const [platform, setPlatform] = useState<Platform>(null);
  const [manualMac, setManualMac] = useState<"arm" | "intel" | null>(null);

  useEffect(() => {
    let alive = true;
    void detect().then((p) => {
      if (alive) setPlatform(p);
    });
    return () => {
      alive = false;
    };
  }, []);

  const t = LABELS[lang];
  let asset: Asset | null = null;
  let label = t.latest;
  let osMeta = "";
  let startedKey: StartedKey | null = null;

  if (platform === "windows" && windows) {
    asset = windows;
    label = t.windows;
    osMeta = t.osWindows;
    startedKey = "win";
  } else if (platform === "macos-intel" || (platform === "macos" && manualMac === "intel")) {
    if (macosIntel) {
      asset = macosIntel;
      label = t.macosIntel;
      osMeta = t.osMacIntel;
      startedKey = "mac-intel";
    }
  } else if (platform === "macos-arm" || platform === "macos") {
    if (macosArm) {
      asset = macosArm;
      label = t.macosArm;
      osMeta = platform === "macos" && manualMac !== "arm" ? t.osMacUnknown : t.osMacArm;
      startedKey = "mac-arm";
    }
  }

  const href = asset ? asset.url : fallbackHref;
  const external = href.startsWith("http");
  const showMacSwitch = platform === "macos" && (macosArm || macosIntel);
  const showMeta = Boolean(version || osMeta || showMacSwitch);

  const onDownloadClick = () => {
    if (!asset || !startedKey) return;
    // 延迟切到下一步引导页，避免抢在浏览器发起文件下载之前取消请求。
    const nextUrl = `${withLang(lang, "/download")}/?started=${startedKey}`;
    window.setTimeout(() => {
      router.push(nextUrl);
    }, 350);
  };

  return (
    <div className="dl-btn-wrap">
      <a
        className={className}
        href={href}
        onClick={onDownloadClick}
        {...(external ? { rel: "noopener noreferrer" } : {})}
      >
        <DownloadIcon />
        {label}
      </a>
      {showMeta && (
        <span className="dl-btn-meta">
          {[version, osMeta].filter(Boolean).join(" · ")}
          {showMacSwitch && (
            <button
              type="button"
              className="dl-intel-link"
              onClick={() => setManualMac((cur) => (cur === "intel" ? "arm" : "intel"))}
            >
              {manualMac === "intel" ? t.armPrompt : t.intelPrompt}
            </button>
          )}
        </span>
      )}
    </div>
  );
}
