# 版本发布规范

发版前从头读一遍。能交给机器检查的规则都已经写进 workflow 和脚本，见文末「机器检查」一节。本文写的是检查拦不住、要靠人判断的部分。

## 版本号

只有两种：

- 正式版 `X.Y.Z`。有新功能或明显的行为变化时升 `Y`，只有修复时升 `Z`。
- 试用版 `X.Y.Z-beta.N`。`X.Y.Z` 是它将来转正时用的正式版号，`N` 从 1 开始递增。

规则：

- 不用 `rc`、`alpha` 或其他后缀。客户端靠「版本号带 `-`」判断是不是试用版，试用通道脚本也只认这两种写法。
- `X.Y.Z` 正式版发出后，不再发 `X.Y.Z-beta.*`。下一轮试用从 `X.(Y+1).0-beta.1` 开始。
- 版本号的唯一来源是 `app/src-tauri/Cargo.toml`，`app/package.json` 要同步修改，改完跑 `cargo check` 刷新 Cargo.lock。

## 从哪里发

- 正式版只从 `main` 发。
- 试用版可以从 `main` 发，也可以从功能分支发。改动大、要试用一段时间的改版放在分支上发试用版，这样 `main` 随时都能发正式补丁，不会把还在试用的改动带给正式用户。
- 试用期间 `main` 要发补丁时，`main` 上的版本号必须是正式版号。如果 `main` 已经改成试用版号，并且合进了试用中的改动，那么这次补丁就等于把这些改动提前转正，发之前要确认它们可以给所有人用。
- 从分支发试用版之前，先把 `main` 合进这个分支。Publish 时跑的是 tag 所在提交里的 `update-channel.yml` 和 `release.yml`，分支里没有它们，试用通道就不会同步，试用版草稿也不会自动标成预发布。

## 两条更新通道

| | 正式通道 | 试用通道 |
|---|---|---|
| 清单地址 | `releases/latest/download/latest.json` | `releases/download/channel-beta/latest.json` |
| 谁会读 | 设置里没勾「接收试用版」的用户 | 勾了的用户；没设置过、但装着试用版的用户 |
| 包含哪些版本 | 只有正式版（GitHub 的「最新版」不算预发布） | 试用版和正式版里最新的那个 |
| 什么时候更新 | 在 Releases 页点 Publish 时 | 点 Publish 后，由 `update-channel.yml` 同步 |

几点说明：

- **只升不降**：从 `main` 晚发的旧补丁（比如 0.8.9 晚于 0.9.0-beta.2 发布）不会覆盖试用通道。
- **转正**：正式版 `X.Y.Z` 发布后也会进入试用通道，因为它比 `X.Y.Z-beta.N` 新。所以试用用户会自动升级到正式版，更新窗口的标题是「正式版 vX.Y.Z 已发布」。
- **关掉试用**：用户关掉「接收试用版」后，会留在当前的试用版上，等正式版追上来再自动更新。设置 → 关于里会出现「回到正式版」按钮，点了会降级安装当前最新的正式版。
- **回退包不会在退出时被装上**：只有在更新窗口里点「重启并更新」才会降级。关掉更新窗口就等于放弃回退，已经下载的回退包会被丢掉。
- **0.9.0-beta.2 及更早的试用版没有这个功能**：它们只读正式通道，收不到下一个试用版，要手动安装一次。装上带这个功能的版本之后，就会自动按试用通道收更新（没设置过时，装着试用版即视为开着「接收试用版」）。这一点要写进下一个试用版的发布说明。
- `channel-beta` 是一个固定的预发布条目，第一次同步时自动创建，不会被设为 latest。不要手动删除它，也不要往里面上传别的文件。官网的更新日志和发版次数会跳过它（`site/lib/release.ts`）。

## 试用版的数据要能回退

试用用户随时可能回到正式版，所以试用版不能留下正式版读不了的数据：

- 数据库迁移只能加表、加列，不能删除、改名或改类型。旧版本打开 `user_version` 更高的库时会直接沿用（`Store::init`），新加的表和列它不会去读。
- 数据库版本号（`USER_VERSION`）不能撞号。试用分支和 `main` 各自把它加到同一个数字、加的却是不同的列时，回到正式版后 `Store::init` 会认为库已经是最新的，正式版需要的列永远补不上，写库就会报「no such column」。所以试用期间 `main` 上的补丁不要新增迁移；确实要加，先在 `main` 上占号，再把 `main` 合进试用分支。
- `settings.json` 新增的字段要带 `#[serde(default)]`。旧版本会忽略它不认识的字段，但保存时也会把这些字段丢掉，所以回到正式版后，试用版新加的设置会恢复成默认值。更新窗口只承诺「会话和对话记录都会保留」。
- 必须做不可逆的迁移时，这个改动不能先发成试用版。确实要发的话，在发布说明的「注意」里写清回到正式版会丢失什么，并在 PR 里标出来。

## 发布说明

- 每个版本写一份 `docs/release-notes/vX.Y.Z.md`（试用版是 `vX.Y.Z-beta.N.md`），写法按 `docs/release-notes/README.md`。
- 试用版的说明必须有「注意」小节，写清两件事：怎么回到正式版（设置 → 关于，关掉「接收试用版」，再点「回到正式版」），以及勾着「接收试用版」时下一个试用版会自动推送。
- 转正版本的说明要面向从上一个正式版直接升级的用户来写，汇总这一轮所有试用版的改动，不能只写最后一个试用版和正式版之间的差别。

## 发版步骤

1. 写发布说明，用 `node scripts/check-release-notes.mjs <文件>` 自查。
2. 同时 bump `Cargo.toml` 和 `package.json`，跑 `cargo check`。
3. 推送并等 CI 变绿，然后从对应分支手动运行 Release workflow：`gh workflow run release.yml --ref <分支>`。它会打 tag、构建三个包、生成 latest.json，最后产出一个 draft release。试用版的草稿会自动标成预发布。不要手工推 tag。
4. macOS 按 `docs/macos-acceptance-checklist.md` 在真机上过一遍。
5. 在 Releases 页点 Publish。

## 发布后自检

```bash
gh release view vX.Y.Z --json tagName,isPrerelease,isDraft      # tag 已挂上、预发布标记正确
curl -sL https://github.com/larrygogo/meowo/releases/latest/download/latest.json | jq .version
curl -sL https://github.com/larrygogo/meowo/releases/download/channel-beta/latest.json | jq .version
gh run list --workflow update-channel.yml --limit 1              # 同步成功
```

- 正式版：两个清单都应该是新版本号。
- 试用版：正式清单不变，试用清单是新版本号。
- 同步失败或漏跑时，手动补一次：`gh workflow run update-channel.yml -f tag=vX.Y.Z`。重复运行不会造成影响，版本相同时脚本不会重新上传。

## 机器检查

| 规则 | 在哪里拦 |
|---|---|
| 版本号只能是 `X.Y.Z` 或 `X.Y.Z-beta.N` | release.yml「读取版本」一步；`scripts/update-channel.mjs` |
| `package.json` 和 `Cargo.toml` 的版本号一致 | release.yml |
| 正式版只能从 `main` 发 | release.yml |
| 试用版草稿自动标成预发布 | release.yml「打 tag 并建 draft release」一步 |
| 发布说明存在，并且符合长度和用词要求 | release.yml + `scripts/check-release-notes.mjs` |
| 试用版的说明有「注意」小节 | `scripts/check-release-notes.mjs` |
| 试用通道只升不降、草稿不同步、非版本 tag 跳过 | `scripts/update-channel.mjs`（单测在 CI 里跑） |
| 试用版不提交到 winget；正式版漏交时每天自动补 | winget.yml + `scripts/winget-sync.mjs` |
