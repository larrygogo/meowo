# 会话级 Lead 探针

这组脚本用独立 Node 宿主、SQLite 测试库和本机 CLI 验证一条候选路径。Claude Code 负责协调，Codex 作为同目录的独立执行者。任务样本是修改一份验收配置，保留原有标题、允许逐题作答，并使未答题保持待处理。

脚本尚未接入 Meowo 的桌面窗口、手机桥、账号选择、真实项目数据库或用户的 Lead 任务。无需运行开发版。CLI 所见的模型响应由本机回环服务按固定剧本返回。可以据此判断工具调用、消息和文件是否到达，无法评价真实模型的理解、调度策略、成本或在线延迟。

## 复跑

在仓库根目录使用 PowerShell。建议 Windows、Node.js 26，需内置 `node:sqlite` 且无需实验开关。实测版本为 Node.js 26.4.0、Claude Code 2.1.353 与 Codex 0.179.0。脚本不依赖第三方 Node 包。

只跑调度、故障与工具校验测试时无需安装 CLI。默认跳过真实 CLI 用例。

```powershell
node --test scripts/lead-p0/*.test.mjs
```

真实 CLI 探针要求能从 PATH 启动官方 `claude`、`codex` 和 `node`。使用独立测试账号目录、临时工作目录、合成凭据和本机回环端口。不要传入自己的账号、授权文件或项目目录。启动前可检查程序来源。

```powershell
Get-Command node,claude,codex | Select-Object Name,Source
$env:LEAD_P0_CLI = '1'
node --test --test-concurrency=1 scripts/lead-p0/*.test.mjs
```

需要保留单独报告时，在临时目录新建一份证据文件夹。以下两条探针命令会直接运行真实 CLI。检查退出码和 JSON 内容，失败时不要把空文件当成结果。

```powershell
$evidence = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ("lead-proof-" + [guid]::NewGuid()))
node scripts/lead-p0/capabilities.mjs | Out-File -Encoding utf8 (Join-Path $evidence.FullName 'matrix.json')
if ($LASTEXITCODE -ne 0) { throw '权限探针未完成' }
node scripts/lead-p0/flow.mjs | Out-File -Encoding utf8 (Join-Path $evidence.FullName 'timeline.json')
if ($LASTEXITCODE -ne 0) { throw '会话探针未完成' }
$evidence.FullName
```

## 核对结果

| 入口 | 成功时应能核对的事实 |
| --- | --- |
| `engine.test.mjs` | 两个模拟调度进程竞争只产生一次启动许可。执行者启动后、绑定前强制结束调度进程，再打开数据库。未知归属时冻结，核实原进程后只允许原执行者修改样本 |
| `capabilities.mjs` | `matrix.json` 分别记录真实 CLI 版本、工具清单、协调回执、拒绝原因和是否写入测试标记。调用抵达、明确拒绝、最终文本分别检查 |
| `flow.mjs` | `timeline.json` 记录两个会话的脱敏标识、分派批次、领信顺序、各自调用的工具、事件时刻和实际文件内容。脚本验证成功才会输出报告 |

调度用例用独立 Node 子进程和 IPC 模拟宿主保管执行者。可指定已有的 `MEOWO_LEAD_P0_TEST_ROOT` 目录保留每例的 SQLite 数据库、样本和启动记录，默认位置是系统临时目录。CLI 探针使用另一组临时目录，结束时回收。失败排查可单独执行 `node --test scripts/lead-p0/flow.test.mjs` 或 `node --test scripts/lead-p0/capabilities.test.mjs` 并保留上述 CLI 开关。

### 权限

本次 Claude Code 的全新会话和切换权限档后恢复的会话都只列出 `dispatch`、`reply`、`status` 三个 MCP 工具。受限 Codex 的请求中仍可见额外工具，暂不选作严格协调者。核对报告的 `extra`、`rejected` 与 `strict`。CLI 升级后应按实际证据重新评估。工具白名单只覆盖测试启动方式及样本，不能替代宿主鉴权与系统隔离。

### 父子通信

1. Claude Code 进程每轮退出，再用原会话 ID 恢复。记录想法时未派发。收到实施请求后，实际通过 MCP 传递任务名、版本和正文。宿主按真实会话身份登记意图，启动 Codex 线程并绑定。
2. 回环模型延后主回合结束。子会话通过动态工具先提问，样本用户再补充要求。两者在忙时均不能领取。主会话空闲后从同一数据库优先领取用户输入，再处理问题。回复时核实主会话恢复后的请求仍含补充要求。
3. 子会话收到答复后，回环模型暂缓交付，主会话此时仍需真实调用 `status` 并收到执行中状态。主会话关闭后，Codex 通过受限工具修改和复核 `review.json`，再调用提交工具。工具只处理探针新建的指定样本。
4. 关闭并重新打开 SQLite 连接，关闭状态仍不得投递。重新打开主会话，原会话收到一次摘要并确认领取。最终 `submitted` 表示成果已交来，用户验收仍是单独决定。

`timingMs` 使用实际单调时钟。包含 CLI 启动、恢复、回环往返和脚本设置的同步等待。两处等待按真实事件释放，用于稳定复现忙闲顺序。每次 `requests[].bodyBytes` 是 CLI 向本机模型发送的 HTTP 请求正文大小，包含工具定义和历史。每次 `messages[].bodyBytes` 是收件箱业务正文的 UTF-8 字节数。`sourceSkillBytes` 来自仓库中的原版 Lead 技能模板。三者口径不同，不能据此估算节约了多少模型用量。
