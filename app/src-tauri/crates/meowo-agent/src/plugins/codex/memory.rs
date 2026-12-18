use std::path::Path;
use std::process::Command;

pub fn review_command(profiles: &Path, dir: &Path, output: &Path) -> Command {
    let mut cmd = Command::new("codex");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let profile = profiles
        .join("codex/codex");
    if profile.is_dir() {
        cmd.env("CODEX_HOME", profile);
    }
    cmd
        .current_dir(dir)
        .args([
            "exec",
            "--ephemeral",
            "--ignore-user-config",
            "--ignore-rules",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "-c",
            "features.shell_tool=false",
            "--output-last-message",
        ])
        .arg(output)
        .arg("-");
    cmd
}
