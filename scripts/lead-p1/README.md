# Windows 会话委派联测

从 Windows 独立开发检出根目录运行。需要已安装并位于 PATH 的 Node 26、Rust 工具链、claude.exe、codex.exe、系统 WebView2，以及已准备好的 app/node_modules、app/src-tauri/binaries 与离线 Cargo 缓存。命令不会安装依赖。

在 PowerShell 中执行第一条命令，记下输出开头的 probe root 目录。编译成功再运行第二条命令，替换为刚才的实际路径。

~~~powershell
node scripts/lead-p1/build.mjs
$probe = 'C:\实际的临时目录\lead-p1-xxxxxx'
node scripts/lead-p1/desktop.mjs $probe $env:TEMP
~~~

更新代码后用原临时目录重建，可复用该副本自己的 Cargo 缓存。每次联测仍会使用全新的主目录和 SQLite 数据库。

~~~powershell
node scripts/lead-p1/build.mjs $probe
if ($LASTEXITCODE -eq 0) { node scripts/lead-p1/desktop.mjs $probe $env:TEMP }
~~~

省略场景名时逐一运行下列全部场景，每个场景重建独立环境。可在输出路径后加一个或多个场景名做定向复验。运行全部场景时任何一项失败即非零退出。

~~~powershell
node scripts/lead-p1/desktop.mjs $probe $env:TEMP auto-claude auto-codex explicit-claude explicit-codex
node scripts/lead-p1/desktop.mjs $probe $env:TEMP file-claude file upgrade-claude upgrade-codex denied-claude read-only workspace-full-claude workspace-ask-claude
node scripts/lead-p1/desktop.mjs $probe $env:TEMP ordinary interrupt role role-codex queue reassign clear profile legacy draft limits restart unbound
node scripts/lead-p1/desktop.mjs $probe $env:TEMP question-codex question-claude result-codex result-claude
~~~

切换模型失败的场景单独运行，另需 kimi.exe。它让目标模型被拒，检查消息没有发给原来的模型、输入内容还在、排队的消息也没有发出，再换成可用模型重发。

~~~powershell
node scripts/lead-p1/model-switch.mjs $probe $env:TEMP
~~~

换账号、换 Agent 的场景同样单独运行，每个都用全新的主目录和数据库。acp-refuse 另需 qwen。

~~~powershell
node scripts/lead-p1/account-switch.mjs $probe $env:TEMP
node scripts/lead-p1/engine-switch.mjs $probe $env:TEMP
node scripts/lead-p1/engine-failure.mjs $probe $env:TEMP
node scripts/lead-p1/engine-restart.mjs $probe $env:TEMP
node scripts/lead-p1/acp-refuse.mjs $probe $env:TEMP
node scripts/lead-p1/acp-refuse.mjs $probe $env:TEMP missing
~~~

执行者和自带子任务的现行行为由 workers.mjs 核对，每次跑一个场景，互不影响，可以同时跑。

~~~powershell
node scripts/lead-p1/workers.mjs $probe $env:TEMP claude
node scripts/lead-p1/workers.mjs $probe $env:TEMP codex
node scripts/lead-p1/workers.mjs $probe $env:TEMP approve
node scripts/lead-p1/workers.mjs $probe $env:TEMP lower
node scripts/lead-p1/workers.mjs $probe $env:TEMP routing
node scripts/lead-p1/workers.mjs $probe $env:TEMP stop
~~~

- claude、codex 从这一家的主会话派两件给另一家，各用自己的 worktree。执行者没做完时主会话照常写文件、跑命令、换模型。结果叫醒主会话，两分钟后进程关闭，再补要求时接着原来的会话做。各需三分钟左右。
- approve 在窗口藏着时让两个执行者同时要批准，等过 10 秒，两张卡都还能处理。
- lower 在 Codex 主会话完全访问时派出，再切到计划模式，执行者的下一条命令要改为询问。
- routing 把 Codex 存档改回旧说明后恢复，核对只补一次新说明，压缩之后会再补上。
- stop 派出一个 Codex 自带的子任务，用面板上的按钮单独停下，主对话继续。

desktop.mjs 里的场景写于主会话派出后会锁定、交付后要结项的时期，还没有按现在的行为改，失败不一定是产品问题。

协调期间放行的查看工具单独核对，不需要 probe root。它启动真实 Claude CLI，比较锁定时和平时对拒绝规则、询问规则、工作区外路径和用户自己的钩子的处理。

~~~powershell
node scripts/lead-p1/claude-rules.mjs
~~~

- account-switch 在官方登录与 API 账号之间来回切换，按请求里的凭据判断消息发给了谁，另开一条会话检查不受影响，并覆盖目标账号起不来和应用重启。
- engine-switch 依次使用 Codex、Claude Code、Kimi Code 再回到 Codex，检查始终一条会话、前文只带一次、原线程能接回、完全访问不会带过去。
- engine-failure 让目标 Agent 起不来，检查退回原 Agent 且草稿还在，再从界面菜单完成一次切换。副本里的确认框改为自动同意，文案记在 host.log。
- acp-refuse 在回合进行中改选用不了的模型，检查后面的消息退回排队，没有发给原来的模型。

## 验证范围

测试使用真实 Tauri AppHandle、产品 ChatWindow、会话适配器、SQLite、Claude Code 和 Codex CLI。HTTP 模型响应由本机脚本按场景合成，工具调用仍由真实 CLI 交给宿主执行。不能从结果推断线上模型会怎样判断任务难度。WebView2 的开发者协议经独立子进程管道收发，鼠标和文字输入通过浏览器分发。不会打开浏览器调试端口或操作其他窗口。

- auto-claude、auto-codex 在普通会话讨论表格，再用自然语言要求核查日期。主会话决定派发、转达问题、接收补充、退回修改、核对第二版。用户直接提出下一件事，完成后继续普通对话。检查实际工具集、同一原生主会话、聊天记录和两件任务的独立历史。explicit-claude、explicit-codex 从新建页选择具体模型再次执行。主、子会话真实 HTTP 请求中的模型、账号和存档必须一致。
- file-claude、file 进入普通会话后切换模型，通过聊天要求修改测试目录的 sample.csv。Claude 默认权限须在常规审批卡点「允许一次」，Codex 沿用已有工作区写入和按需审批。子会话通过限定目录的 Read、Write 或真实 exec_command 读、改、读回，再按对话中的新要求增加次数列。驱动独立读取磁盘，校验两版文件的全部行、随机批次、SHA-256 和发送给主会话的证据。
- upgrade-claude、upgrade-codex 在只读任务已提交时补充修改文件的要求。先拒绝审批，确认原任务、版本和文件都没变。再次提出要求并批准，检查原执行者确已停止，新一代保留原目标、补充、成果和模型，再实际改写样本。denied-claude 与 read-only 分别验证首次申请被拒、明确只读不能启动写任务。
- workspace-full-claude、workspace-ask-claude 从多目录工作区发起，项目仓库不在会话目录内。子会话须读到仓库文件并执行真实命令。完全访问的主会话不再逐条询问，请求批准的主会话须在子会话点「允许一次」。子会话提问后主会话停掉它，同一轮里直接写文件，检查确认停止后立即恢复执行。
- ordinary 从普通对话发起，另外覆盖可选的面板答复、两次交付、手动验收、查看历史、返回主会话、插话优先、暂停恢复、直接在子会话补充、确认停止、从主会话要求重做、离线回报和补充。未交付回执按子会话、主会话、版本、类型和实际内容匹配。
- Codex 的自动派发、重新安排和只读交接失败按对应的用户消息、回合 ID、日志与主对话分隔线核对。interrupt 在真实推理请求发出后按主会话的「中断」，检查真实中断仍保留。
- role、role-codex 在任务执行时尝试让主会话直接写入专用目录，检查工具调用被拒且标记文件未创建。重开后仍须拒绝，受限会话还能读进度。
- queue 与 reassign 在子会话忙时从子任务面板连续补充六次，分别验证下一轮和重做后新线程能按顺序收到全部限制。clear 验证有未送达补充时拒绝清空主会话。draft 验证状态变化和会话切换时草稿保留。limits 验证单条、累计超限时都能保留原文，且不会覆盖已排队的要求。
- question-codex、question-claude、result-codex、result-claude 在执行者已请求模型、尚未发出提问或交付时，通过产品命令切换测试账号。进展只落库，不单独唤醒主会话，由 ordinary 核对它随下一次提问送达。检查子任务面板收起和打开时均提示原因，切回后不发新消息，原主会话自动收到更新。重复切换四次，核对实际请求只有一份对应更新，执行者身份和原用户输入不变。
- profile 切换两个本机测试账号，恢复失败时保留暂停和原版本，切回后仅恢复一次。legacy 先真实创建同模型任务并暂停，关闭宿主后只在本场景新建的库里改名保留模型表和代次授权表，模拟旧版缺表的升级。重启后核对历史和提示，确认不能恢复执行或另选模型。通过界面确认停止后，只有原主会话可以按原生 ID 继续聊天。该场景模拟缺表状态，未导入任何用户旧库。
- restart 与 unbound 专门测试并发和宿主崩溃。生产构建没有手动启动命令。为精确重放同一个请求号，只有这两个场景调用测试副本的 probe_reserved_dispatch，它固定只读，经 probe-dispatch.rs 跳过「必须来自真实工具调用」的核对，登记、去重和启动仍走产品代码。这项核对由 Rust 测试覆盖。restart 验证中断后重开补送、幂等和线程续用。unbound 在登记后、绑定前中断，重开后禁止重复启动。如果未捕获短暂的登记窗口，测试会报错，需单独重试。此时无法判断中断前原生线程是否已启动。

## 隔离与证据

build.mjs 在系统临时目录创建专用副本，离线编译。Rust 产品业务源码保持原样，只在 delegation/dispatch.rs 末尾追加 probe-dispatch.rs 的测试入口。host.rs 替换副本的启动装配，复用 AppState，按白名单保留 IPC，保留会话数据监听和消息队列恢复。省去单实例、贴纸、托盘、自动配置、孤儿清扫、导入、心跳、升级和远程服务。窗口切换仍发产品事件，仅移除唤醒前台窗口的动作，同时撤销前端显示窗口的权限。Vite 对实际前端构建，输出到副本，不修改应用 dist。

runtime.mjs 只透传系统启动项，为 HOME、USERPROFILE、临时目录、WebView2、工作目录、默认账号和测试账号生成独立路径。模型只监听 127.0.0.1 的动态端口，每次为默认账号与 probe 分别生成不同的合成凭据。Claude 对应各自的登录文件，Codex 按账号配置选取独立的模型提供方和环境变量。模型端逐条检查收到的是 probe 凭据，日志只记录账号别名。代理指向本机不可用端口，并关闭 CLI 更新、遥测等非必要流量。Codex 仅在测试账号中使用 Windows unelevated 沙箱配置。测试宿主和子进程由独立 Windows Job 管理，驱动退出会关闭私有管道，窗口与子进程一并收尾。

输出目录须已存在。脚本在其中新建 run-* 并打印位置。desktop.json 保存构建指纹、CLI 版本及环境信息，events.jsonl 按时间记录实际请求摘要、Tauri 操作断言和 SQLite 快照，编号 PNG 与文本为界面证据。shutdown.json 记录宿主退出结果。每个场景断言与该场景最终宿主正常退出后，在自己的 run-* 中创建注明场景的 PASS。临时目录保留给复验，各次运行不会复用旧账号或数据库。
