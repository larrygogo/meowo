---
version: alpha
name: Meowo
description: >-
  Meowo 的项目设计规范：托管多个 AI CLI 会话的 Tauri 桌面应用（灵动岛、对话窗）和手机远程页。
  默认深色、近黑中性灰底配猫眼青柠强调色，12/13/14 三档小字撑起全部界面，层级靠色阶和字重而不是放大。
  下面的 token 取自 app/src/styles.css 的深色块（代码默认主题），浅色主题的对应值写在正文 Colors 一节。
  尺寸类 token 写的是界面缩放 --cc-ui = 1 时的值，贴纸窗与对话窗默认缩放 112%。
colors:
  primary: "#d4f64c"
  primary-hover: "#c3e63a"
  on-primary: "#1c2600"
  primary-soft: "rgba(212, 246, 76, 0.1)"
  accent-text: "#d4f64c"
  brand-line: "#d4f64c"
  window: "#101112"
  panel: "#18191b"
  panel-raised: "#222325"
  menu: "#222325"
  code-bg: "#101112"
  user-bubble: "#2a2b2f"
  text: "rgba(255, 255, 255, 0.92)"
  text-chat: "rgba(255, 255, 255, 0.86)"
  text-dim: "rgba(255, 255, 255, 0.66)"
  text-faint: "rgba(255, 255, 255, 0.52)"
  border: "rgba(255, 255, 255, 0.12)"
  fill-hover: "rgba(255, 255, 255, 0.05)"
  fill-selected: "rgba(255, 255, 255, 0.1)"
  fill-selected-hover: "rgba(255, 255, 255, 0.14)"
  fill-tab: "rgba(255, 255, 255, 0.18)"
  ok: "#2fcfa0"
  ok-text: "#5fe0bc"
  warn: "#ffb829"
  warn-text: "#ffc457"
  error: "#ee4b55"
  error-text: "#ff8580"
  claude: "#d97757"
typography:
  title:
    fontFamily: "Inter Variable, Noto Sans SC Variable, sans-serif"
    fontSize: 16px
    fontWeight: 560
    lineHeight: 1.25
  body-md:
    fontFamily: "Inter Variable, Noto Sans SC Variable, sans-serif"
    fontSize: 14px
    fontWeight: 370
    lineHeight: 1.5
  body-sm:
    fontFamily: "Inter Variable, Noto Sans SC Variable, sans-serif"
    fontSize: 13px
    fontWeight: 370
    lineHeight: 1.5
  label-md:
    fontFamily: "Inter Variable, Noto Sans SC Variable, sans-serif"
    fontSize: 13px
    fontWeight: 460
    lineHeight: 1.25
  label-sm:
    fontFamily: "Inter Variable, Noto Sans SC Variable, sans-serif"
    fontSize: 12px
    fontWeight: 370
    lineHeight: 1.25
  caption:
    fontFamily: "Inter Variable, Noto Sans SC Variable, sans-serif"
    fontSize: 11px
    fontWeight: 370
    lineHeight: 1.25
  chat-body:
    fontFamily: "Inter Variable, Noto Sans SC Variable, sans-serif"
    fontSize: 14px
    fontWeight: 370
    lineHeight: 1.571
  code:
    fontFamily: "JetBrains Mono, Cascadia Code, Consolas, monospace"
    fontSize: 13px
    fontWeight: 400
    lineHeight: 1.571
rounded:
  xs: 4px
  sm: 6px
  md: 8px
  lg: 12px
  xl: 16px
  2xl: 20px
  dock-pill: 10px
  composer: 32px
  full: 999px
spacing:
  hairline: 0.5px
  sp-2: 2px
  sp-4: 4px
  sp-6: 6px
  sp-8: 8px
  sp-10: 10px
  sp-12: 12px
  sp-14: 14px
  sp-16: 16px
  sp-24: 24px
  sp-30: 30px
  chat-turn-gap: 16px
  chat-section-gap: 18px
  chat-strip-gap: 12px
  chat-block-gap: 10px
  chat-group-gap: 6px
  chat-bar-h: 44px
  btn-h-sm: 24px
  btn-h-md: 28px
  btn-h-lg: 32px
  icon-button-xs: 20px
  icon-button-sm: 26px
  icon-button-md: 32px
  touch-min: 44px
motion:
  hover:
    duration: 120ms
    timingFunction: cubic-bezier(0.4, 0, 0.2, 1)
  press:
    duration: 120ms
    timingFunction: cubic-bezier(0.4, 0, 1, 1)
  state:
    duration: 160ms
    timingFunction: cubic-bezier(0.4, 0, 0.2, 1)
  enter:
    duration: 200ms
    timingFunction: cubic-bezier(0.16, 1, 0.3, 1)
  expand:
    duration: 260ms
    timingFunction: cubic-bezier(0.16, 1, 0.3, 1)
  snap:
    duration: 260ms
    timingFunction: cubic-bezier(0.34, 1.2, 0.5, 1)
  value-change:
    duration: 400ms
    timingFunction: cubic-bezier(0.16, 1, 0.3, 1)
  island-leave:
    duration: 180ms
    timingFunction: cubic-bezier(0.16, 1, 0.3, 1)
components:
  button-primary:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.on-primary}"
    rounded: "{rounded.md}"
    height: "{spacing.btn-h-md}"
    typography: "{typography.label-md}"
  button-primary-hover:
    backgroundColor: "{colors.primary-hover}"
    textColor: "{colors.on-primary}"
  button-primary-disabled:
    backgroundColor: "{colors.fill-selected}"
    textColor: "{colors.text-faint}"
  button-secondary:
    backgroundColor: "{colors.fill-selected}"
    textColor: "{colors.text}"
    rounded: "{rounded.md}"
    height: "{spacing.btn-h-md}"
  button-secondary-hover:
    backgroundColor: "{colors.fill-selected-hover}"
    textColor: "{colors.text}"
  button-ghost:
    backgroundColor: transparent
    textColor: "{colors.text-dim}"
    rounded: "{rounded.md}"
    height: "{spacing.btn-h-md}"
  button-ghost-hover:
    backgroundColor: "{colors.fill-hover}"
    textColor: "{colors.text}"
  composer:
    backgroundColor: "{colors.panel-raised}"
    rounded: "{rounded.composer}"
  composer-pill:
    backgroundColor: transparent
    textColor: "{colors.text-dim}"
    rounded: "{rounded.md}"
    height: "{spacing.btn-h-lg}"
    padding: "{spacing.sp-10}"
    typography: "{typography.body-md}"
  menu:
    backgroundColor: "{colors.menu}"
    rounded: "{rounded.lg}"
    padding: "{spacing.sp-4}"
  menu-item:
    rounded: "{rounded.md}"
    typography: "{typography.body-sm}"
    height: 30px
  tooltip:
    backgroundColor: "{colors.menu}"
    textColor: "{colors.text}"
    rounded: "{rounded.md}"
  user-bubble:
    backgroundColor: "{colors.user-bubble}"
    textColor: "{colors.text-chat}"
    typography: "{typography.chat-body}"
  code-block:
    backgroundColor: "{colors.code-bg}"
    textColor: "{colors.text}"
    typography: "{typography.code}"
  menu-separator:
    backgroundColor: "{colors.border}"
    height: 1px
  content-panel:
    backgroundColor: "{colors.panel}"
  window-shell:
    backgroundColor: "{colors.window}"
  segment-selected:
    backgroundColor: "{colors.fill-tab}"
    rounded: "{rounded.md}"
  count-badge:
    backgroundColor: "{colors.primary-soft}"
    textColor: "{colors.accent-text}"
    rounded: "{rounded.full}"
    typography: "{typography.caption}"
  status-dot-running:
    backgroundColor: "{colors.ok}"
    size: 8px
    rounded: "{rounded.full}"
  status-dot-waiting:
    backgroundColor: "{colors.warn}"
    size: 8px
    rounded: "{rounded.full}"
  status-dot-error:
    backgroundColor: "{colors.error}"
    size: 8px
    rounded: "{rounded.full}"
  status-dot-unread:
    backgroundColor: "{colors.brand-line}"
    size: 8px
    rounded: "{rounded.full}"
  status-text-ok:
    textColor: "{colors.ok-text}"
  status-text-warn:
    textColor: "{colors.warn-text}"
  status-text-fail:
    textColor: "{colors.error-text}"
  agent-mark-claude:
    textColor: "{colors.claude}"
---

# Meowo 设计规范

本文件只写 Meowo 自己的取值和例外。数值的唯一真源是 `@app/src/styles.css`（手机远程页另有 `@app/src/mobile/mobile.css`），两边冲突时以样式表为准，并回头改这里。

## Overview

Meowo 是放在桌面边上、长时间开着的工具：灵动岛在屏幕顶部告诉你哪些 Agent 会话在跑、哪些需要你处理，对话窗用来读写、看改动和派执行者。它要做到「瞟一眼就懂，盯久了不累」，所以界面整体压暗、压小、压安静，只把青柠色和状态色留给真正需要注意的地方。视觉上逐项对照 Kimi Code 桌面的全局 token（样式表里约百处注明出处），再按 Meowo 的实拍反馈调整。

风格旋钮（按代码现状）：

- 风格方向：安静的工具型界面，深色优先，近黑中性灰分层，Kimi Code 同源。
- 色彩：中性灰底加一个品牌色「猫眼青柠」`#d4f64c`。青柠只用于主按钮、键盘焦点环、链接线和进度弧；浅色主题强调色换成墨色，青柠只画线不铺面。状态色走红绿灯语言（绿 = 正常，琥珀 = 要你，红 = 出错）。
- 字体：Inter Variable 配 Noto Sans SC Variable（都随安装包内置），代码与终端用 JetBrains Mono。深色下字重整体降一档（370/460/560/660），浅色用 400/500/600/700。
- 圆角：按容器尺度递增，4 / 6 / 8 / 12 / 16 / 20，圆点和开关用 full；输入框是 32px 超椭圆。
- 密度：紧凑。字号只用 12/13/14 三档撑起全部界面，按钮 24/28/32 三档高度；用户可调界面缩放（100/112/124，默认 112）。
- 层级表达：靠底色色阶和字重，不靠放大字号，不画卡片外框。阴影只给浮在内容之上的东西。
- 动效性格：短、克制、有目的。悬停 120ms，状态切换 160ms，展开 260ms；只有「吸附到格」的位移带一点回弹。所有动效在减少动效设置下关掉。
- 图形语言：手绘单色线性图标，24 网格，只开 12/14/16/20 四档尺寸，屏幕线宽统一 1.25px（全应用唯一出口 `Icon`）；细线分隔（高分屏 0.5px）；Agent 品牌标记用各家自己的颜色。
- 语气：亲近但书面，用「你」，写用户看到的东西，不写实现。详见 Voice & Content Strategy。
- 签名元素：灵动岛（恒黑刘海浮层，白眼珠黑瞳孔的眼睛，额度环平时是绿）、32px 超椭圆输入框和它底部那排胶囊。
- 禁用清单：卡片和浮层的实线外框、第二种主按钮长相、原生 `<select>` / `<datalist>` 弹出层、写死的时长和 z-index、450/475/650 这类非 token 字重、emoji。
- 文字密度：低。标签和按钮自己说清的不配说明，补充信息进 ⓘ 悬停提示。

## Colors

代码默认主题是深色（`appearance.ts` 的 `DEFAULTS.theme = "dark"`），front matter 的色值都是深色值。浅色主题（`:root[data-theme="light"]`）的对应值如下，没列出的 token 两套同值或由引用自动换值：

- primary `#151618`（墨色），primary-hover `#2a2c31`，on-primary `#d4f64c`（墨底青柠字），accent-text `#1b1d17`，brand-line `#a9cc1f`，primary-soft `rgba(16, 17, 20, 0.06)`
- window `#f4f4f6`，panel `#fdfdfe`，panel-raised / menu `#ffffff`，code-bg `#f4f4f6`，user-bubble `#f0f0f3`
- text `rgba(16, 17, 20, 0.92)`（text-chat 同值），text-dim `rgba(16, 17, 20, 0.7)`，text-faint `rgba(16, 17, 20, 0.62)`，border `rgba(16, 17, 20, 0.13)`
- fill-hover / selected / selected-hover / tab 换成黑色 3% / 5% / 8% / 12%，分段控件选中块换成 panel-raised 白块
- ok `#0c8f7c`、ok-text `#0a7362`，warn `#ad7400`、warn-text `#855800`，error / error-text `#a81c2e`，claude `#b0532f`
- 计数徽标在浅色下改成 primary 底配 on-primary 字
- 语法色同一组色相逐色压深（如 keyword `#6b3fc0`、func `#1259b8`），工具行着色另用一组低饱和的 `--cc-tone-*`，避免白底上一排彩虹

字重也跟主题走，见 Typography。手机远程页的明暗只记在手机本地，默认跟随手机系统。

- **底色分层**（由深到浅）：窗口底 `window` → 内容面 `panel` → 卡面和菜单 `panel-raised` / `menu`。深色下卡面对内容面只差约 1.1:1，所以浮层额外加一圈 6% 的内高光（`--edge-float`），浅色下这一项为空。
- **文字四档**：`text`（正文，对内容面和卡面 ≥ 7:1）、`text-chat`（深色对话正文专用，比 `text` 暗一档，避免近白字在近黑底上发晕）、`text-dim`、`text-faint`（两档次要文字都 ≥ 4.5:1）。对话窗另有一组 `--kt-*` 文字档，低分屏（≤ 1.1dppx）自动加深一档。
- **品牌色**：`primary` 是填充色，`on-primary` 是压在它上面的字（深色青柠底墨字，浅色墨底青柠字）。当文字用时走 `accent-text`，当线条用时走 `brand-line`。
- **状态色**：每种状态两档。`ok` / `warn` / `error` 是圆点和环用的鲜亮色（对窗口底、内容面、选中行 ≥ 3:1）；当文字用一律走 `*-text` 档（≥ 4.5:1）。
- **交互底色**固定四级：`fill-hover`、`fill-selected`、`fill-selected-hover`、`fill-tab`；控件默认透明。
- **细线**：除 `border` 外还有 `--line-subtle`（白 5%）和 `--line-strong`（白 18%），浅色换成黑 5% / 15%。
- **语法色与工具着色**（`--cc-syn-*`，深色）：keyword `#c4a0f5`、string `#b9cf9c`、number `#f58fc8`、comment `#9b9d94`、func `#7ab6ff`、type `#d9cfa4`、attr `#e9b8cd`、builtin `#62d0ec`。和青柠、状态色两两色差 ΔE2000 ≥ 10；工具行着色复用语法色。
- **终端**跟随主题明暗（`--term-*`）：深色底 `#101112` 配青柠光标，浅色底 `#fdfdfe` 配墨色光标、浅色 ANSI 16 色板与 xterm 最小对比度保护（4.5:1）。
- **外观预设**：窗口与对话窗默认深色中性灰；系统材质（Windows Mica、macOS 面板材质）生效时根容器底色走 `--cc-l0` 染色层。历史上的贴纸底色/风格预设已随贴纸下线。

以上对比度约束有测试守护（`brandPalette.test.ts`、`a11yStyles.test.ts`），改色值时不达标会直接失败。交互底色、文字档和 `primary-soft` 都是半透明色，对比度要先叠到实际底色上再算，测试就是这样算的；直接拿两个半透明值比会得出 1:1。

## Typography

- 字体栈：`"Inter Variable", -apple-system, "Segoe UI", "Noto Sans SC Variable", "PingFang SC", "Microsoft YaHei", sans-serif`。中文字体以约 4.6MB 安装包体积换来各平台观感一致，这是用户的明确决定；苹方和微软雅黑只在字体加载完成前的首帧兜底。
- 等宽：JetBrains Mono 子集（只打包 400/700，不含中文，中文逐字回退到系统字体）。
- 字号梯：11（角标小字）、12、13、14（正文）、16（少数标题）。九成以上界面只用 12/13/14。整梯乘 `--cc-ui`。
- 行高三档：控件和标签 1.25，常规 1.5，对话正文 22/14（约 1.571）。
- 字重四档：深色 370/460/560/660，浅色 400/500/600/700（front matter 写的是深色值）。UA 默认的粗体（strong、b、th、标题）统一接到 bold 档。
- 对话文字大小用户可调：范围 11–24，默认 14；行距三档（紧凑 ×0.9、默认、宽松 ×1.15）。手机和桌面各存一份，只在 `.chat-scroll` 里按新字号重排，不用 zoom。见 `@app/src/chatTextSize.ts`。
- 断行：标题类 `text-wrap-style: balance`；正文不用 `pretty`（WebKit 下中文会提前折行），中文段尾孤字由 `keepCjkTail` 处理。

## Layout

- 间距阶梯 `--sp-*` 按像素值命名（1–14、16、18、22、24、28、30），同一个值 3 处以上复用才立档，整梯乘 `--cc-ui`。
- 对话区有自己的一组间距：两轮之间 16，回合头到正文 18，活动条带之间 12，正文块之间 10，条带内条目 6，同一条目内紧贴 4。
- 对话内容列默认固定宽 720px，用户可切成占满（`data-chat-width="full"`）。
- 标题行 `.chat-bar` 高 44px，不随界面缩放（macOS 为让红绿灯居中另取 52px）。
- 设置、引导、更新等独立窗口按固定密度设计，不套用界面缩放。
- 手机远程页：触控目标不小于 44px（输入框 40px），顶栏让出安全区。

## Elevation & Depth

- 阴影只给浮在内容之上的东西：菜单、弹窗、浮动胶囊、输入卡。常驻面板不靠阴影分层。
- 阴影档：`--shadow-sm / md / lg / xl`，菜单专用 `--shadow-menu`，常驻卡片（设置分组、本轮改动、PR 卡）用更散更淡的 `--shadow-card`，输入框用 `--shadow-input`。浅色档阴影整体加深到在白底上看得出浮起。
- 卡片和浮层不画实线外框，靠底色层次加阴影分开；深色下浮层阴影前面拼一圈 `--edge-float` 内高光。输入框、分隔线、表格、代码块、按钮仍用细线，那是看出「哪里能输入、哪里是格子」的需要。
- 分隔线：高分屏 0.5px（等于 1 个物理像素），低分屏退回 1px。
- 系统材质：Windows 用 Mica、macOS 用面板材质时，窗口根容器底色走 `--cc-l0` 染色层；系统要求减少透明或开了高对比度时回到不透明底。
- z 层全部从 `--z-*` 阶梯取（base 0 … tooltip 1000），组件内部叠放写 `calc(档位 + n)`。

## Shapes

- 圆角按容器尺度递增：标签和复选 4，列表行和小按钮 6，按钮、输入、卡片 8，菜单和气泡 12，对话框 16，圆点、开关、徽标、浮动胶囊 full；停靠栏胶囊 10。
- 菜单条目圆角 = 外壳圆角减内边距（12 − 4 = 8），拐角同心。提示框只有一两行字，收到 8，避免鼓成药丸。
- 输入框 32px 超椭圆（`corner-shape: superellipse(1.5)`），输入框长高时四角不会鼓成半个胶囊。Apple 的 WebKit 画不出超椭圆，一律退回普通圆角。

## Motion & Micro-interaction

- 时长只从 `--dur-*` 取，缓动只从 `--ease-*` 取，每条 transition 都要写缓动；`scripts/lint-tokens.mjs` 和测试会拦写死的值。
- 过渡四档：悬停和按压 120ms，状态和表面切换 160ms，位移和展开 260ms，「量在变」的长过渡（额度条、进度环）400ms。对话里实时新增的段落和工具行用 200ms 的模糊渐显（只动透明度和模糊，不引起重排）；历史首屏、加载更早、切换会话不播。
- 缓动四种：`ease-out` 给位移和展开，`ease-in-out` 给对称的状态切换，`ease-in` 只给按下，`ease-spring` 只给分段滑块、离散滑杆这类吸附到格的位移，以及成功反馈的回弹。
- 按压反馈：按钮按下缩到 0.98；复制、导出这类即时反馈按钮按下缩到 0.92，成功那一刻弹回（`.fb-press` / `.fb-flash`）。
- 环境循环按语义分档，同一语义全应用一个节拍：转圈 0.8s、慢转 1.5s、运行中呼吸 1.2s、等待呼吸 1.6s、催促 0.9s、不确定进度 1.3s、三点跳动 1.1s。
- 减少动效时一律关掉，兜底时长用 0.01ms 而不是 0，保证 `animationend` 照常触发。

## Voice & Content Strategy

界面文案以 `@docs/copy-style.md` 为准，写任何用户看得到的文字前先读它。要点：

- 写给不知道 Meowo 怎么实现的人：不出现进程、上报、回执、PTY 这类实现词。
- 先问这句话该不该存在；补充信息默认进 ⓘ 悬停提示，危险操作的后果留在确认弹窗或按钮上。
- 中文语气亲近、句子完整、用词书面，用「你」；中英文之间加空格，不用分号、破折号和 emoji；问句只出现在确认弹窗里。
- 一个东西全产品一个叫法，以术语表和 `@app/src/i18n/statusVocab.json` 为准（例如只写「Agent」，不写「智能体」）。
- 中文是基准，英文按同样的规则写，不逐字翻译。

## Components

- **按钮**：三种角色。主按钮只有一种长相（`primary` 底配 `on-primary` 字，悬停取 `primary-hover`），每个视图最多一个；禁用的主按钮退回中性底加 faint 字，不靠降透明度。次级按钮是 `fill-selected` 底、无描边；幽灵按钮透明底、`text-dim` 字。文字按钮高度只有 24/28/32 三档，图标按钮另有 20/26/32 三档。灵动岛的白色胶囊按钮是它自己的材质，不走这套。
- **输入框（composer）**：`panel-raised` 底、细线边、32px 超椭圆、`--shadow-input`。底部一排胶囊（`PillSelect`，样式 `.chat-model-button`）放权限、模型、Agent 这类选项：短名上胶囊，完整名和灰色说明进菜单，高风险档才标红。新建会话页和对话页用同一套。
- **弹出菜单**：一份外壳加一份条目。外壳 `menu` 底、12 圆角、4 内边距、`--shadow-menu`；条目 13px 字、约 30px 高、8 圆角。下拉选择用应用自绘的 `Dropdown`（`views/menu.tsx`），支持键盘导航和首字母跳项。
- **弹层**：新的自绘弹层必须接入 `escLayers` / `useDismissable`，Esc 按层关闭。
- **焦点环**：只在键盘导航时显示（`data-im="kbd"`），2px 实线 `primary`，偏移 2px。
- **对话**：用户气泡 `user-bubble` 底；代码块 `code-bg` 底、JetBrains Mono 13px。
- **灵动岛**：恒黑、不随主题，字重钉回浅色那组；眼睛是白眼珠黑瞳孔，额度环平时是绿，不用青柠（用户评价青柠眼睛「有种病态的感觉」）。
- **设置页**：复用主工作台 L0 / L1 / L2 外壳与全应用 `--cc-*` 色板（已移除独立 `--stg-*`）：顶栏与左侧分组导航直接坐在 L0 上，右侧为圆角 12 的 L1 内容面；分组卡直接继承 `.row-card`（`--shadow-card`，无实线外框），行间与标题下走 hairline 细线；标题上限 16px，账号区在 `.settings` 内同样回到 Meowo 的字体、字重、开关与填充下拉，底部状态条与用量浮层保留 `.ou` 样式不变。

## Do's and Don'ts

- **Do** 新建页上的选项开关做成能点亮的胶囊：带图标，点亮时铺选中色，和输入框底部那排胶囊用同一种控件，手机和电脑一样。**Don't** 在新建页上用勾选框做选项开关。
- **Do** 桌面 WebView 里的弹出层用应用自绘菜单（`Dropdown` / `PillSelect`，走 `menu` 外壳）。**Don't** 用原生 `<datalist>` / `<select>`：它们不跟随主题和圆角，也接不进 Esc 分层。
- **Do** 青柠只留给主按钮、键盘焦点环、链接线和进度弧。**Don't** 把青柠当大面积底色，浅色主题下也不把青柠铺到白底上，灵动岛上不用青柠。
- **Do** 状态色当文字时用 `*-text` 档。**Don't** 拿圆点用的鲜亮档写字，浅色下它在白底上只有 2.45～4.26:1。
- **Do** 圆角、字号、字重、间距、时长、缓动、z-index 全部取 token。**Don't** 引用已删除的旧档（`--r-*`、`--fs-*`、`--cc-surface*`、`--cc-shadow-*`），也不写 450/475/650 这类字重（微软雅黑只有 400/700，同一行中英文会粗细不一）。
- **Do** 层级用色阶和字重表达。**Don't** 为了强调把字号放大到 16 以上，也不给卡片和浮层画实线外框。
- **Do** 每个视图最多一个主按钮，统一组合 `btn-primary`。**Don't** 另写 `is-primary`、`.primary` 之类的主按钮样式（`buttonSystem.test.ts` 会拦）。
- **Do** 深色和浅色两套都看一遍再交付，手机远程页在 iOS Safari 上看一遍。**Don't** 用 `text-wrap: pretty` 排中文正文，也不在 Apple WebKit 上依赖超椭圆圆角。
