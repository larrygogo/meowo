import Link from "next/link";
import type { ReactNode } from "react";
import { RELEASES } from "@/lib/site";
import { getLatestRelease } from "@/lib/release";
import DownloadCards from "@/components/DownloadCards";
import Reveal from "@/components/Reveal";
import { withLang, type Lang } from "@/lib/i18n";

type Step = { title: string; body: ReactNode };

function buildContent(lang: Lang): {
  eyebrow: string;
  title: string;
  leadVersion: (tag: string) => string;
  leadRest: string;
  allVersions: string;
  stepsEyebrow: string;
  stepsTitle: string;
  steps: Step[];
  reqsEyebrow: string;
  reqsTitle: string;
  reqs: { k: string; v: string }[];
} {
  const docs = withLang(lang, "/docs");
  const faq = withLang(lang, "/faq");

  if (lang === "en") {
    return {
      eyebrow: "Download",
      title: "Download Meowo",
      leadVersion: (tag) => `Latest version ${tag}. `,
      leadRest: "Open source, MIT. You don't need an AI coding CLI beforehand; install and sign in to one from Meowo's Settings after installing Meowo.",
      allVersions: "See all past releases",
      stepsEyebrow: "Install",
      stepsTitle: "Install steps",
      steps: [
        { title: "Click a button above to download", body: "Pick your platform above (Windows also supports winget, and macOS provides separate Apple silicon and Intel DMGs)." },
        { title: "Install and open", body: "On Windows, double-click the -setup.exe installer (click More info → Run anyway if SmartScreen prompts). On macOS, drag Meowo to Applications and open it." },
        {
          title: "Install and sign in to an AI CLI",
          body: (
            <>
              In Settings, install or sign in to a CLI (Antigravity CLI signs in inside agy). Existing CLIs are detected automatically. If anything is missing, check <Link href={`${docs}#troubleshoot`}>troubleshooting</Link> or the <Link href={faq}>FAQ</Link>.
            </>
          ),
        },
        {
          title: "Start using it",
          body: (
            <>
              New sessions open in the chat window by default. Pick an agent and workspace to start. To pair your phone over LAN, Tailscale or P2P direct connection, see the <Link href={`${docs}#remote`}>phone access docs</Link>.
            </>
          ),
        },
      ],
      reqsEyebrow: "Requirements",
      reqsTitle: "System requirements",
      reqs: [
        { k: "Operating system", v: "Windows 10 / 11, or macOS 14 Sonoma and later" },
        { k: "AI coding CLI", v: "Not needed beforehand. Install Claude Code, Codex, Kimi, Antigravity CLI, OpenCode, Grok, Qwen Code or any of the 36 basic-tier CLIs" },
        { k: "Windows dependency", v: "WebView2 Runtime (bundled on Windows 11); the installer adds it as needed" },
        { k: "Disk", v: "Tens of MB. Data lives in ~/.meowo, a local SQLite database." },
      ],
    };
  }

  return {
    eyebrow: "下载",
    title: "下载 Meowo",
    leadVersion: (tag) => `最新版本 ${tag}。`,
    leadRest: "开源，MIT 许可。AI 编程 CLI 不需要提前装，可以在装好 Meowo 之后，从设置里安装和登录。",
    allVersions: "查看全部历史版本",
    stepsEyebrow: "安装",
    stepsTitle: "安装步骤",
    steps: [
      { title: "点上方按钮下载", body: "直接点上方对应平台的下载按钮即可（Windows 也可使用 winget 安装，macOS 提供 Apple 芯片与 Intel 两个 DMG）。" },
      { title: "安装并打开", body: "Windows 上双击 -setup.exe 安装包（若 SmartScreen 拦截，点「更多信息」→「仍要运行」）。macOS 上把 Meowo 拖进「应用程序」，再双击打开。" },
      {
        title: "安装并登录 AI CLI",
        body: (
          <>
            在设置里选择要用的 CLI，安装后登录账号（Antigravity CLI 在 agy 自己的界面里登录）。已装好的 CLI 会自动识别。遇到问题可查<Link href={`${docs}#troubleshoot`}>首次打开排查</Link>或 <Link href={faq}>FAQ</Link>。
          </>
        ),
      },
      {
        title: "开始使用",
        body: (
          <>
            默认在对话窗里选 Agent 和工作区即可开始。要在手机上查看或审批，可在「设置 → 移动端」配对，局域网 / Tailscale 和 P2P 直连步骤见<Link href={`${docs}#remote`}>移动端文档</Link>。
          </>
        ),
      },
    ],
    reqsEyebrow: "环境",
    reqsTitle: "环境要求",
    reqs: [
      { k: "操作系统", v: "Windows 10 / 11，或 macOS 14 Sonoma 及以上" },
      { k: "AI 编程 CLI", v: "不需要提前安装。支持 Claude Code、Codex、Kimi、Antigravity CLI、OpenCode、Grok、Qwen Code 及 36 款基础档 CLI" },
      { k: "Windows 依赖", v: "WebView2 Runtime（Windows 11 自带），安装包会按需安装" },
      { k: "磁盘占用", v: "几十 MB。数据存在 ~/.meowo，本地 SQLite。" },
    ],
  };
}

export default async function DownloadContent({ lang }: { lang: Lang }) {
  const release = await getLatestRelease();
  const c = buildContent(lang);

  return (
    <main>
      <section className="pagehead">
        <div className="container">
          <span className="eyebrow">{c.eyebrow}</span>
          <h1 className="h1">{c.title}</h1>
          <p className="lead">
            {release ? c.leadVersion(release.tag) : ""}
            {c.leadRest}
          </p>
        </div>
      </section>

      <section className="section-sm">
        <div className="container">
          <DownloadCards lang={lang} release={release} />
          <p className="more-row">
            <a className="btn btn-ghost" href={RELEASES} target="_blank" rel="noopener noreferrer">
              {c.allVersions}
            </a>
          </p>
        </div>
      </section>

      <section className="section">
        <div className="container">
          <div className="section-head">
            <span className="eyebrow">{c.stepsEyebrow}</span>
            <h2 className="h1">{c.stepsTitle}</h2>
          </div>
          <div className="steps">
            {c.steps.map((s, i) => (
              <Reveal key={s.title}>
                <div className="step">
                  <span className="sn">{i + 1}</span>
                  <h3>{s.title}</h3>
                  <p>{s.body}</p>
                </div>
              </Reveal>
            ))}
          </div>
        </div>
      </section>

      <section className="section section-sunken">
        <div className="container container-narrow">
          <div className="section-head">
            <span className="eyebrow">{c.reqsEyebrow}</span>
            <h2 className="h1">{c.reqsTitle}</h2>
          </div>
          <div className="rows">
            {c.reqs.map((r) => (
              <div className="row" key={r.k}>
                <div className="k">{r.k}</div>
                <div className="v">{r.v}</div>
              </div>
            ))}
          </div>
        </div>
      </section>
    </main>
  );
}
