# winget 收录与自动更新

收录进 [winget-pkgs](https://github.com/microsoft/winget-pkgs) 并发布到 WinGet 源后，
用户可以运行 `winget install --id larrygogo.Meowo --exact` 安装 Meowo。

## 链路

- **manifest 指向 NSIS 安装器 `Meowo_x.y.z_x64-setup.exe`**（官网与 GitHub 下载的也是它）。
  清单使用 `InstallerType: nullsoft`、`Scope: user` 和 `Architecture: x64`。
- 发版自动化：`.github/workflows/winget.yml` 挂在 **release published** 事件上——
  draft release 由 tauri-action 生成，你人工点 Publish 即触发提交，不会把草稿发出去。
  首次收录 PR 还在审核时，工作流会提示 PR 链接并跳过更新。
  合并后的下一次正式发版会用 `wingetcreate update --submit` 向 winget-pkgs 提交更新。

## 一次性准备

1. **PAT**：GitHub 建 classic PAT，勾 `public_repo`，存进本仓库 secrets，名字
   `WINGET_PAT`。工作流通过 `WINGET_CREATE_GITHUB_TOKEN` 环境变量传给 WingetCreate。
2. **首次提交**。先检查[已有 PR](https://github.com/microsoft/winget-pkgs/pull/512950)，避免重复提交。
   如果需要重新提交，使用最新正式版安装包生成清单。

   ```powershell
   winget install --id Microsoft.WingetCreate --exact
   wingetcreate new https://github.com/larrygogo/meowo/releases/download/vX.Y.Z/Meowo_X.Y.Z_x64-setup.exe
   ```

   交互字段建议值：

   | 字段 | 值 |
   |---|---|
   | PackageIdentifier | `larrygogo.Meowo` |
   | PackageVersion | `X.Y.Z`（与 tag 一致，不带 v） |
   | Publisher | `larrygogo` |
   | PackageName | `Meowo` |
   | License | `MIT` |
   | PackageUrl | `https://meowo.io/` |
   | PublisherUrl | `https://github.com/larrygogo` |
   | ShortDescription | Manage multiple AI coding sessions from your desktop. |

   按 [WinGet PR 模板](https://github.com/microsoft/winget-pkgs/blob/master/.github/PULL_REQUEST_TEMPLATE.md)
   核对每个文件的 `ManifestVersion` 和 `$schema` 版本（本次为 `1.28.0`）。
   运行 `winget validate --manifest <版本目录>`，在隔离环境测试安装，再提交清单。
   PR 标题用 `New package: larrygogo.Meowo version X.Y.Z`，工作流据此识别首次收录。
   关注 `Needs-Author-Feedback` 标签。自动验证通过后仍可能需要回复审核意见。

## 注意

- winget 的升级卸载走 NSIS 静默路径（`/S`、卸载器 `/S`），与 updater 的 `/P /UPDATE`
  语义互不相干。winget 装出来与手动安装是同一个包、同一种形态（应用已没有轻量模式）。
- 等待首次收录时跳过的版本不会自动补交。首次 PR 合并后，如需立即补交最新正式版，或某版工作流失败，可运行
  `wingetcreate update larrygogo.Meowo --version X.Y.Z --urls <asset url> --submit` 即可，
  不影响已发布的 release 与自动更新。
