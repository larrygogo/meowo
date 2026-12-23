# winget 收录与自动更新

收录进 [winget-pkgs](https://github.com/microsoft/winget-pkgs) 并发布到 WinGet 源后，
用户可以运行 `winget install --id larrygogo.Meowo --exact` 安装 Meowo。

## 链路

- **manifest 指向 NSIS 安装器 `Meowo_x.y.z_x64-setup.exe`**（官网与 GitHub 下载的也是它）。
  清单使用 `InstallerType: nullsoft`、`Scope: user` 和 `Architecture: x64`。
- **自动对账**：`.github/workflows/winget.yml` 每天和每次发布正式版时运行，比较 winget 已收录的
  版本和本仓库最新正式版（判断逻辑在 `scripts/winget-sync.mjs`）：

  | 情况 | 自动做什么 |
  |---|---|
  | 首次收录还在排队 | 等待，不报错 |
  | 已收录，但落后于最新正式版 | 提交最新版的更新 PR，中间的版本跳过 |
  | 最新版的更新 PR 正在处理（包括别人提交的） | 等待，不重复提交 |
  | PR 在等我们回应、被关闭，或提交失败 | 在本仓库开 issue「winget 收录需要处理」，解决后自动关闭 |
  | wingetcreate 出了新版 | 同一条 issue 里提醒，附上新哈希 |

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
   PR 标题用 `New package: larrygogo.Meowo version X.Y.Z`，对账脚本从标题里读包名和版本号。
   关注 `Needs-Author-Feedback` 标签。自动验证通过后仍可能需要回复审核意见。

## 注意

- winget 的升级卸载走 NSIS 静默路径（`/S`、卸载器 `/S`），与 updater 的 `/P /UPDATE`
  语义互不相干。winget 装出来与手动安装是同一个包、同一种形态（应用已没有轻量模式）。
- 想马上对账，不等每天那次：`gh workflow run winget.yml`。重复运行不会重复提交。
- 同一版本的更新 PR 被关闭后不会自动重交，避免原因没解决就反复提交。查明原因后手动补一次：
  `wingetcreate update larrygogo.Meowo --version X.Y.Z --urls <asset url> --submit`。
