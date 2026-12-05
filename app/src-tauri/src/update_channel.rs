//! 更新通道：正式版（stable）和试用版（beta）各读一份 updater 清单。
//!
//! 正式通道沿用 tauri.conf.json 里的默认地址（GitHub「最新正式版」的 latest.json）。GitHub 的
//! latest 不含预发布，所以试用版另放在固定 tag `channel-beta` 的预发布条目里，由
//! `.github/workflows/update-channel.yml` 在每次 Publish 后同步（只升不降，正式版也会同步进去，
//! 试用用户因此能收到转正）。规范见 docs/releasing.md。

/// 试用通道清单。tag 固定，条目由 update-channel workflow 维护，不会成为 latest。
pub(crate) const BETA_MANIFEST_URL: &str =
    "https://github.com/larrygogo/meowo/releases/download/channel-beta/latest.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channel {
    Stable,
    Beta,
}

/// 版本号带预发布后缀（`0.9.0-beta.2`）即试用版。发版规范只允许 `X.Y.Z` 与 `X.Y.Z-beta.N`
/// 两种形态（release.yml 校验），带 `-` 就是后者。
pub(crate) fn is_prerelease(version: &str) -> bool {
    version.contains('-')
}

/// 设置里存的通道值只认这两个；其余（手改 settings.json、旧版本写入的怪值）一律当没设过。
pub(crate) fn normalize_setting(value: Option<String>) -> Option<String> {
    value.filter(|v| v == "stable" || v == "beta")
}

/// 实际生效的通道。没设过时按当前装的版本推断：手动装了试用版的人默认继续收试用版——
/// 否则 0.9.0-beta.2 这类手装用户升到带本功能的版本后，还得自己去设置里再勾一次，
/// 和「装了试用版却收不到下一个试用版」的老问题一样。
pub(crate) fn effective(setting: Option<&str>, current_version: &str) -> Channel {
    match setting {
        Some("beta") => Channel::Beta,
        Some("stable") => Channel::Stable,
        _ if is_prerelease(current_version) => Channel::Beta,
        _ => Channel::Stable,
    }
}

/// 「回到正式版」模式下接受哪个远端版本：只要是正式版就装，哪怕比当前试用版旧。
/// 只在用户点了按钮后放开，平时比较器保持插件默认（只升不降）。同 electron-updater：
/// allowDowngrade 只在切回稳定通道时生效。
pub(crate) fn rollback_accepts(remote_version: &str) -> bool {
    !is_prerelease(remote_version)
}

/// 一次检查更新怎么做：读哪份清单（None = tauri.conf.json 的默认正式清单）、是否允许降级到正式版。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CheckPlan {
    pub(crate) manifest: Option<&'static str>,
    pub(crate) rollback: bool,
}

/// 回退模式只给更新窗口用：设置页点「回到正式版」后，只有更新窗口发起的检查放开降级。
/// 主窗、设置窗的自动检查照常按通道只升不降——否则它们会把回退目标当成「新版本」自动下载
/// （redteam-2 实测：回退窗口开着时切换通道即触发），退出时再被静默装上。
pub(crate) fn plan(
    setting: Option<&str>,
    current_version: &str,
    rollback_mode: bool,
    from_updater_window: bool,
) -> CheckPlan {
    if rollback_mode && from_updater_window {
        return CheckPlan { manifest: None, rollback: true };
    }
    match effective(setting, current_version) {
        Channel::Beta => CheckPlan { manifest: Some(BETA_MANIFEST_URL), rollback: false },
        Channel::Stable => CheckPlan { manifest: None, rollback: false },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_picks_manifest_by_channel() {
        let beta = plan(Some("beta"), "0.8.8", false, false);
        assert_eq!(beta, CheckPlan { manifest: Some(BETA_MANIFEST_URL), rollback: false });
        let stable = plan(Some("stable"), "0.9.0-beta.2", false, true);
        assert_eq!(stable, CheckPlan { manifest: None, rollback: false }, "正式通道沿用默认清单，只请求一个地址");
    }

    #[test]
    fn rollback_only_applies_to_the_updater_window() {
        assert_eq!(
            plan(Some("stable"), "0.9.0-beta.2", true, true),
            CheckPlan { manifest: None, rollback: true }
        );
        // 回退窗口开着时，主窗的自动检查不放开降级，也不改读正式清单（勾着试用版就还读试用清单）。
        assert!(!plan(Some("stable"), "0.9.0-beta.2", true, false).rollback);
        assert_eq!(
            plan(Some("beta"), "0.9.0-beta.2", true, false).manifest,
            Some(BETA_MANIFEST_URL)
        );
    }

    #[test]
    fn unset_channel_follows_installed_build() {
        assert_eq!(effective(None, "0.9.0-beta.2"), Channel::Beta);
        assert_eq!(effective(None, "0.8.8"), Channel::Stable);
    }

    #[test]
    fn explicit_setting_wins_over_installed_build() {
        assert_eq!(effective(Some("stable"), "0.9.0-beta.2"), Channel::Stable);
        assert_eq!(effective(Some("beta"), "0.8.8"), Channel::Beta);
    }

    #[test]
    fn unknown_setting_values_are_dropped() {
        assert_eq!(normalize_setting(Some("nightly".into())), None);
        assert_eq!(normalize_setting(Some("".into())), None);
        assert_eq!(normalize_setting(Some("beta".into())).as_deref(), Some("beta"));
        assert_eq!(effective(Some("nightly"), "0.8.8"), Channel::Stable);
    }

    #[test]
    fn rollback_only_takes_stable_builds() {
        assert!(rollback_accepts("0.8.8"));
        assert!(rollback_accepts("0.9.0"), "已转正时回退等于升到正式版，也接受");
        assert!(!rollback_accepts("0.9.0-beta.1"), "旧试用版不是正式版");
    }

    #[test]
    fn beta_manifest_is_a_valid_https_url() {
        let url: url::Url = BETA_MANIFEST_URL.parse().unwrap();
        assert_eq!(url.scheme(), "https");
        assert!(url.path().ends_with("/channel-beta/latest.json"));
    }
}
