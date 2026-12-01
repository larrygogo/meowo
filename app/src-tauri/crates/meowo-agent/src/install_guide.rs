//! 每家 agent 怎么装：官网地址，和各平台的官方安装命令。照 Orca 的两张表搬来：
//! 官网取自 `agent-catalog-entries*.ts` 的 `homepageUrl`，命令取自
//! `agent-session-setup-commands.ts` 的 `installCommand` / `windowsInstallScript`。
//!
//! 深度档 5 家另有后台一键安装（[`crate::install`]）。其余 agent 的命令只在用户点「安装」后，
//! 放进一个看得见的终端里跑：第三方安装脚本可能要交互，也不该在后台静默执行。
//! 当前平台没有官方命令的 agent 只给官网链接。

use crate::AgentId;

/// 一家 agent 的安装信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallGuide {
    pub id: &'static str,
    /// 官网或安装说明页。
    pub homepage: &'static str,
    /// macOS / Linux 的一行 shell 安装命令（POSIX）。
    pub posix: Option<&'static str>,
    /// Windows 官方 PowerShell 安装脚本的地址；拼成 `irm … | iex` 跑。
    pub windows_script: Option<&'static str>,
    /// Windows 上原样能跑的命令（npm 包）。Orca 在 Windows 只认官方 PowerShell 安装器，
    /// npm 包因此只给链接；`npm install -g` 在 PowerShell 里一样能跑，这里照给（opencode 的
    /// Windows 一键安装早就这么做）。
    pub windows_command: Option<&'static str>,
}

const fn row(id: &'static str, homepage: &'static str) -> InstallGuide {
    InstallGuide { id, homepage, posix: None, windows_script: None, windows_command: None }
}

const fn cmd(id: &'static str, homepage: &'static str, posix: &'static str) -> InstallGuide {
    InstallGuide { id, homepage, posix: Some(posix), windows_script: None, windows_command: None }
}

/// npm 全局包：两个平台同一条命令。
const fn npm(id: &'static str, homepage: &'static str, command: &'static str) -> InstallGuide {
    InstallGuide {
        id,
        homepage,
        posix: Some(command),
        windows_script: None,
        windows_command: Some(command),
    }
}

const fn both(
    id: &'static str,
    homepage: &'static str,
    posix: &'static str,
    windows_script: &'static str,
) -> InstallGuide {
    InstallGuide {
        id,
        homepage,
        posix: Some(posix),
        windows_script: Some(windows_script),
        windows_command: None,
    }
}

/// 声明表里每家都在这里有一行（测试守着）。
pub static GUIDES: &[InstallGuide] = &[
    both(
        "claude",
        "https://code.claude.com/docs",
        "curl -fsSL https://claude.ai/install.sh | bash",
        "https://claude.ai/install.ps1",
    ),
    both(
        "codex",
        "https://github.com/openai/codex",
        "curl -fsSL https://chatgpt.com/codex/install.sh | sh",
        "https://chatgpt.com/codex/install.ps1",
    ),
    cmd(
        "kimi",
        "https://www.kimi.com/code/docs/en/kimi-code-cli/getting-started.html",
        "curl -fsSL https://code.kimi.com/kimi-code/install.sh | bash",
    ),
    cmd("opencode", "https://opencode.ai/docs/cli/", "curl -fsSL https://opencode.ai/install | bash"),
    row("antigravity", "https://antigravity.google/docs/cli-overview"),
    npm(
        "codebuddy",
        "https://www.codebuddy.ai/cli",
        "npm install -g @tencent-ai/codebuddy-code",
    ),
    row("openclaude", "https://openclaude.gitlawb.com/"),
    row("autohand", "https://github.com/autohandai/code-cli"),
    row("ante", "https://github.com/AntigmaLabs/ante-preview"),
    row("trae", "https://docs.trae.cn/cli_get-started-with-trae-cli"),
    row("opencode2", "https://opencode.ai/v2/docs/"),
    both(
        "mimo-code",
        "https://mimo.xiaomi.com/coder",
        "curl -fsSL https://mimo.xiaomi.com/install | bash",
        "https://mimo.xiaomi.com/install.ps1",
    ),
    row("pi", "https://pi.dev"),
    row("omp", "https://omp.sh"),
    row("prime-agent", "https://github.com/PrimeIntellect-ai/prime-agent"),
    row("qoder", "https://docs.qoder.com/cli/overview"),
    row("qoder-cn", "https://docs.qoder.cn/cli/overview"),
    row("aider", "https://aider.chat/docs/"),
    both(
        "goose",
        "https://goose-docs.ai/docs/quickstart/",
        "curl -fsSL https://github.com/aaif-goose/goose/releases/download/stable/download_cli.sh | bash",
        "https://raw.githubusercontent.com/aaif-goose/goose/main/download_cli.ps1",
    ),
    row("amp", "https://ampcode.com/manual#install"),
    cmd("kilo", "https://kilo.ai/docs/cli", "curl -fsSL https://kilo.ai/cli/install | bash"),
    cmd("kiro", "https://kiro.dev/docs/cli/", "curl -fsSL https://cli.kiro.dev/install | bash"),
    row("crush", "https://github.com/charmbracelet/crush"),
    npm(
        "aug",
        "https://docs.augmentcode.com/cli/overview",
        "npm install -g @augmentcode/auggie",
    ),
    npm("cline", "https://docs.cline.bot/cline-cli/overview", "npm install -g cline"),
    row("freebuff", "https://freebuff.com/cli"),
    row("codebuff", "https://www.codebuff.com/docs/help/quick-start"),
    row("command-code", "https://commandcode.ai/docs/quickstart"),
    row("continue", "https://docs.continue.dev/cli/quickstart"),
    cmd("cursor", "https://cursor.com/cli", "curl https://cursor.com/install -fsS | bash"),
    cmd(
        "droid",
        "https://docs.factory.ai/cli/getting-started/quickstart",
        "curl -fsSL https://app.factory.ai/cli | sh",
    ),
    row("mistral-vibe", "https://github.com/mistralai/mistral-vibe"),
    both(
        "qwen-code",
        "https://github.com/QwenLM/qwen-code",
        "curl -fsSL https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone.sh | bash",
        "https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone.ps1",
    ),
    row(
        "rovo",
        "https://support.atlassian.com/rovo/docs/install-and-run-rovo-dev-cli-on-your-device/",
    ),
    cmd(
        "hermes",
        "https://hermes-agent.nousresearch.com/docs/",
        "curl -fsSL https://hermes-agent.nousresearch.com/install.sh | bash",
    ),
    row("openclaw", "https://github.com/openclaw/openclaw"),
    cmd(
        "copilot",
        "https://docs.github.com/en/copilot/how-tos/set-up/install-copilot-cli",
        "curl -fsSL https://gh.io/copilot-install | bash",
    ),
    row("grok", "https://x.ai/cli"),
    row("muse", "https://dev.meta.ai/docs/muse-code"),
    row("dsh", "https://github.com/ccch1mneyyy/dsh-TUI#quick-start"),
    row("zcode", "https://zcode.z.ai/en/docs"),
    both(
        "devin",
        "https://devin.ai/cli",
        "curl -fsSL https://cli.devin.ai/install.sh | bash",
        "https://cli.devin.ai/install.ps1",
    ),
    row("jcode", "https://github.com/1jehuang/jcode"),
];

/// 这家 agent 的安装信息；声明表外的 id 返回 None。
pub fn guide_for(id: AgentId) -> Option<&'static InstallGuide> {
    GUIDES.iter().find(|row| row.id == id.as_str())
}

/// 见 [`InstallGuide::terminal_argv`]：有 HTTPS_PROXY 时让 irm 走它。
const IRM_PROXY_PRELUDE: &str = "if ($env:HTTPS_PROXY) { [System.Net.WebRequest]::DefaultWebProxy = New-Object System.Net.WebProxy($env:HTTPS_PROXY) }; ";

impl InstallGuide {
    /// 在 `windows` 平台（否则按 POSIX）上跑的一行安装命令；该平台没有官方命令时 None。
    ///
    /// Why powershell.exe 包一层：同一行在 PowerShell、cmd、Git Bash 起的终端里都能跑（Orca 同款）。
    pub fn command(&self, windows: bool) -> Option<String> {
        if windows {
            self.windows_script
                .map(|url| {
                    format!(
                        "powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \"irm {url} | iex\""
                    )
                })
                .or_else(|| self.windows_command.map(str::to_string))
        } else {
            self.posix.map(str::to_string)
        }
    }

    /// 交给终端执行的 argv：Windows 起 powershell.exe 跑 `irm … | iex`（或 npm 命令）；其它平台交给
    /// `sh -c`（命令本身已带 `| bash` / `| sh`）。
    pub fn terminal_argv(&self, windows: bool) -> Option<Vec<String>> {
        if windows {
            // Windows PowerShell 5.1 的 irm 不读 HTTPS_PROXY，只走系统代理；Meowo 注入了代理变量时
            // 先把它设成默认代理，否则靠 Meowo 代理出网的用户下载会失败。没注入时这句什么都不做。
            let script = self
                .windows_script
                .map(|url| format!("{IRM_PROXY_PRELUDE}irm {url} | iex"))
                .or_else(|| self.windows_command.map(str::to_string))?;
            Some(
                ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command"]
                    .into_iter()
                    .map(String::from)
                    .chain(std::iter::once(script))
                    .collect(),
            )
        } else {
            self.posix.map(|cmd| vec!["sh".into(), "-c".into(), cmd.to_string()])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_agent_has_an_install_row() {
        let missing: Vec<_> = crate::all()
            .iter()
            .map(|a| a.id())
            .filter(|id| guide_for(*id).is_none())
            .collect();
        assert!(missing.is_empty(), "声明表里这些 agent 没写安装信息：{missing:?}");
        let mut ids: Vec<_> = GUIDES.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len(), "安装表里有重复的 id");
    }

    #[test]
    fn install_mode_keeps_deep_agents_on_the_app_installer() {
        use crate::descriptor::InstallMode;
        let mode = |id: &str, windows: bool| {
            InstallMode::of(crate::resolve(Some(id)).expect(id), windows)
        };
        for windows in [true, false] {
            for deep in ["claude", "codex", "kimi", "opencode", "antigravity"] {
                assert_eq!(mode(deep, windows), InstallMode::App, "{deep} windows={windows}");
            }
            // npm 包两平台同一条命令。
            assert_eq!(mode("cline", windows), InstallMode::Terminal);
            assert_eq!(mode("aider", windows), InstallMode::Link, "aider 没有官方一行命令");
        }
        // 只有 POSIX 脚本的：Windows 上只给官网。
        assert_eq!(mode("cursor", false), InstallMode::Terminal);
        assert_eq!(mode("cursor", true), InstallMode::Link);
        assert_eq!(mode("qwen-code", true), InstallMode::Terminal);
    }

    /// 照 Orca 抄的命令表钉住：哪几家有 POSIX 命令、哪几家有 Windows 安装（官方脚本或 npm）。
    /// 改动这张表（加一家、删一家的命令）要同时改这里，避免手滑把某家的命令删成只剩链接。
    #[test]
    fn command_bearing_agents_are_pinned() {
        let with = |f: fn(&InstallGuide) -> bool| {
            let mut ids: Vec<&str> = GUIDES.iter().filter(|g| f(g)).map(|g| g.id).collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(
            with(|g| g.posix.is_some()),
            [
                "aug", "claude", "cline", "codebuddy", "codex", "copilot", "cursor", "devin", "droid",
                "goose", "hermes", "kilo", "kimi", "kiro", "mimo-code", "opencode", "qwen-code",
            ]
        );
        assert_eq!(
            with(|g| g.windows_script.is_some()),
            ["claude", "codex", "devin", "goose", "mimo-code", "qwen-code"]
        );
        assert_eq!(with(|g| g.windows_command.is_some()), ["aug", "cline", "codebuddy"]);
    }

    #[test]
    fn windows_irm_uses_the_injected_proxy() {
        let goose = guide_for(AgentId::new("goose")).unwrap();
        let argv = goose.terminal_argv(true).unwrap();
        assert_eq!(argv[0], "powershell.exe");
        let script = argv.last().unwrap();
        assert!(script.starts_with("if ($env:HTTPS_PROXY)"), "{script}");
        assert!(script.ends_with("irm https://raw.githubusercontent.com/aaif-goose/goose/main/download_cli.ps1 | iex"));
        let posix = goose.terminal_argv(false).unwrap();
        assert_eq!(&posix[..2], ["sh", "-c"]);
    }

    #[test]
    fn homepages_are_https_and_windows_wraps_in_powershell() {
        for row in GUIDES {
            assert!(row.homepage.starts_with("https://"), "{}", row.id);
            if let Some(url) = row.windows_script {
                assert!(url.starts_with("https://") && url.ends_with(".ps1"), "{}", row.id);
            }
        }
        let claude = guide_for(AgentId::new("claude")).unwrap();
        assert_eq!(
            claude.command(true).as_deref(),
            Some(
                "powershell.exe -NoProfile -ExecutionPolicy Bypass -Command \"irm https://claude.ai/install.ps1 | iex\""
            )
        );
        assert_eq!(
            claude.command(false).as_deref(),
            Some("curl -fsSL https://claude.ai/install.sh | bash")
        );
        let kimi = guide_for(AgentId::new("kimi")).unwrap();
        assert_eq!(kimi.command(true), None, "Kimi 没有官方 Windows 安装脚本");
        assert!(guide_for(AgentId::new("antigravity")).unwrap().command(false).is_none());
    }
}
