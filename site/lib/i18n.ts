// 双语（中文默认在根路径 / ，英文在 /en）。静态导出，不用 Next 内置 i18n 路由。
// 页面正文各自内联对应语言；此处集中放导航/页脚/共享组件的字符串与路径助手。

export type Lang = "zh" | "en";
export const LOCALES: Lang[] = ["zh", "en"];
export const DEFAULT_LOCALE: Lang = "zh";

/** 从路径判断语言：/en 或 /en/... 为英文，其余为中文。 */
export function langFromPath(pathname: string): Lang {
  return pathname === "/en" || pathname.startsWith("/en/") ? "en" : "zh";
}

/** 给一个「中文根路径」（如 "/features"、"/"）套上语言前缀。 */
export function withLang(lang: Lang, path: string): string {
  const clean = path === "/" ? "" : path.replace(/\/$/, "");
  if (lang === "en") return `/en${clean}` || "/en";
  return clean || "/";
}

/** 把当前路径切换到目标语言的等价路径（保持子路径）。 */
export function switchLangPath(pathname: string, target: Lang): string {
  const current = langFromPath(pathname);
  if (current === target) return pathname;
  if (target === "en") {
    const rest = pathname === "/" ? "" : pathname.replace(/\/$/, "");
    return `/en${rest}` || "/en";
  }
  // en -> zh：去掉 /en 前缀
  const rest = pathname.replace(/^\/en/, "");
  return rest || "/";
}

type NavDict = {
  links: { path: string; label: string }[];
  download: string;
  github: string;
  menu: string;
  switchTo: string; // 语言切换按钮的 aria/title
};

type FooterDict = {
  tagline: string;
  cols: { title: string; links: { label: string; path?: string; href?: string }[] }[];
  license: string;
  tip: string;
};

type CtaDict = { title: string; subtitle: string; download: string; star: string };

type Feature = { title: string; body: string };


export type Dict = {
  htmlLang: string;
  nav: NavDict;
  footer: FooterDict;
  cta: CtaDict;
  // 与 components/FeatureGrid.tsx 的 ICONS 一一对应，共 8 张卡。
  features: Feature[];
  featuresMore: string; // 首页「查看全部功能」
};

const ZH: Dict = {
  htmlLang: "zh-CN",
  nav: {
    links: [
      { path: "/features", label: "功能" },
      { path: "/download", label: "下载" },
      { path: "/docs", label: "文档" },
      { path: "/changelog", label: "更新日志" },
      { path: "/faq", label: "FAQ" },
    ],
    download: "下载",
    github: "GitHub",
    menu: "菜单",
    switchTo: "English",
  },
  footer: {
    tagline: "同时使用多个 AI 编程 CLI 时用的桌面应用。开源，数据存在本机。",
    cols: [
      {
        title: "产品",
        links: [
          { label: "功能", path: "/features" },
          { label: "下载", path: "/download" },
          { label: "更新日志", path: "/changelog" },
        ],
      },
      {
        title: "资源",
        links: [
          { label: "文档", path: "/docs" },
          { label: "FAQ", path: "/faq" },
          { label: "Releases", href: "releases" },
        ],
      },
      {
        title: "项目",
        links: [
          { label: "GitHub", href: "repo" },
          { label: "License", href: "license" },
        ],
      },
    ],
    license: "MIT © larrygogo",
    tip: "名字来自猫叫 meow，中文译作「喵呜」",
  },
  cta: {
    title: "下载 Meowo",
    subtitle: "支持 Windows 和 macOS，免费开源。AI 编程 CLI 可以装好 Meowo 之后再装。",
    download: "下载最新版",
    star: "在 GitHub 上 Star",
  },
  features: [
    { title: "统一的会话与工作区", body: "默认以对话界面新建会话，Claude Code、Codex、Kimi、Antigravity CLI、OpenCode、Grok、Qwen Code 等会话共处同一侧栏，可按工作区组织多个目录、拖动排序或归档到「已完成」。" },
    { title: "托管终端与外部会话", body: "会话运行在 Meowo 托管的终端里，对话窗与终端查看的是同一个会话。你在自己终端里开的外部会话默认隐藏，可在「设置 → 会话 → 显示外部会话」开启。" },
    { title: "多任务协作与子任务", body: "进度面板列出 Agent 的待办清单、派出的子任务与后台命令；主会话可以拆出子任务并行推进，在侧栏和右侧面板查看进展与结果。" },
    { title: "审批、提问与菜单按钮化", body: "待批准的命令、终端信任确认与模型菜单显示成按钮。提问卡支持直接在对话界面作答（Claude Code、Kimi 也支持终端会话里的提问）。" },
    { title: "多账号与 API 中转", body: "Claude Code、Codex、Kimi、OpenCode 与 Grok 支持多个官方账号；除 Qwen Code 外其余 6 家深度档均支持 API 中转，Antigravity CLI 官方账号与中转共享对话。" },
    { title: "本地优先与公共记忆", body: "会话、设置和记忆存在本机 ~/.meowo/ 的 SQLite 数据库里，无自有服务器，断网也能用。开启「设置 → 通知」里的 Bark 推送是例外，推送内容会经 Bark 服务器转发。" },
    { title: "安装、登录与浏览器工具", body: "CLI 可在 Meowo 里安装与修复接入（Antigravity CLI 在 agy 内登录）。Claude Code、Codex、Kimi、Antigravity CLI 和 OpenCode 可操作右侧面板浏览器，随时可点「接管」。" },
    { title: "额度、上下文与试用通道", body: "灵动岛展示 Claude Code、Codex、Kimi、Antigravity CLI（Windows）和 OpenCode（OpenCode Go）额度，前四家显示上下文用量。「设置 → 关于 → 接收试用版」可提前试用新版本。" },
  ],
  featuresMore: "查看全部功能",
};

const EN: Dict = {
  htmlLang: "en",
  nav: {
    links: [
      { path: "/features", label: "Features" },
      { path: "/download", label: "Download" },
      { path: "/docs", label: "Docs" },
      { path: "/changelog", label: "Changelog" },
      { path: "/faq", label: "FAQ" },
    ],
    download: "Download",
    github: "GitHub",
    menu: "Menu",
    switchTo: "中文",
  },
  footer: {
    tagline: "A desktop app for using several AI coding CLIs at once. Open source, with your data kept on your machine.",
    cols: [
      {
        title: "Product",
        links: [
          { label: "Features", path: "/features" },
          { label: "Download", path: "/download" },
          { label: "Changelog", path: "/changelog" },
        ],
      },
      {
        title: "Resources",
        links: [
          { label: "Docs", path: "/docs" },
          { label: "FAQ", path: "/faq" },
          { label: "Releases", href: "releases" },
        ],
      },
      {
        title: "Project",
        links: [
          { label: "GitHub", href: "repo" },
          { label: "License", href: "license" },
        ],
      },
    ],
    license: "MIT © larrygogo",
    tip: "Named after a cat's “meow”, written 喵呜 in Chinese",
  },
  cta: {
    title: "Download Meowo",
    subtitle: "Free and open source, for Windows and macOS. You can install the AI coding CLIs after Meowo.",
    download: "Download latest",
    star: "Star on GitHub",
  },
  features: [
    { title: "One session list & workspaces", body: "New sessions open in the chat window by default. Sessions from Claude Code, Codex, Kimi, Antigravity CLI, OpenCode, Grok, Qwen Code and more share one sidebar, grouped into multi-folder workspaces." },
    { title: "Managed terminal & external sessions", body: "Sessions run in a terminal managed by Meowo, and chat and terminal show the same session. External sessions from your own terminal are hidden by default; turn them on under Settings → Sessions → Show external sessions." },
    { title: "Collaboration & subtasks", body: "The progress panel lists todos, subtasks and background commands. A main session can dispatch subtasks to run in parallel, with progress and results in the sidebar and right panel." },
    { title: "Approvals, questions & menus as buttons", body: "Pending commands, terminal trust prompts and model menus show up as buttons. Multiple-choice questions can be answered on the card in chat view (and in terminal sessions for Claude Code and Kimi)." },
    { title: "Multiple accounts & API relay", body: "Claude Code, Codex, Kimi, OpenCode and Grok support multiple official accounts. Six deep-tier agents (all except Qwen Code) support API relay; Antigravity CLI shares conversations across official login and relay." },
    { title: "Local-first & shared memory", body: "Sessions, settings and memory live in SQLite under ~/.meowo/, with no server of our own and offline support. Optional Bark push under Settings → Notifications sends push text through Bark's server." },
    { title: "Install, sign in & browser tools", body: "Install CLIs and repair hook wiring in Meowo (Antigravity CLI signs in inside agy). Claude Code, Codex, Kimi, Antigravity CLI and OpenCode can operate the panel browser; click Take over anytime." },
    { title: "Quota, context & beta channel", body: "The island shows quota for Claude Code, Codex, Kimi, Antigravity CLI (Windows) and OpenCode (OpenCode Go), with context usage for the first four. Opt into beta builds under Settings → About → Get beta versions." },
  ],
  featuresMore: "See all features",
};

const DICTS: Record<Lang, Dict> = { zh: ZH, en: EN };

export function getDict(lang: Lang): Dict {
  return DICTS[lang] ?? ZH;
}
