// 打样专用（不合并）：Lead 面板重做的三版，用项目自己的设计变量与图标，数据取自真实任务「代码托管：多平台 PR」。
// ?theme=light|dark  ?v=all|A|B|C|M（M = 手机版 A）
import React, { useState } from "react";
import ReactDOM from "react-dom/client";
import "../src/fonts";
import "../src/styles.css";
import "./design-lead.css";
import { Icon } from "../src/icons/Icon";
import * as GC from "../src/icons/glyphs.chat";
import * as GB from "../src/icons/glyphs";
import * as GS from "../src/icons/glyphs.settings";
import * as GSC from "../src/icons/glyphs.scm";

const G: Record<string, any> = { ...GB, ...GS, ...GSC, ...GC };
const I = ({ g, s = 16, c }: { g: string; s?: number; c?: string }) => <Icon glyph={G[g]} size={s} className={c} />;

const q = new URLSearchParams(location.search);
document.documentElement.dataset.theme = q.get("theme") === "dark" ? "dark" : "light";
const only = q.get("v") ?? "all";

/** 面板外框：照侧边面板的页签条（更改 / Lead / 终端 / 浏览器）。 */
function Frame({ children, width = 460, label }: { children: React.ReactNode; width?: number; label?: string }) {
  return (
    <figure className="d-fig">
      {label && <figcaption>{label}</figcaption>}
      <div className="d-frame" style={{ width }}>
        <div className="d-tabs">
          <span className="d-tab"><I g="icGitBranch" s={15} /></span>
          <span className="d-tab is-on"><I g="icFlag" s={15} /><span className="d-x">×</span></span>
          <span className="d-tab"><I g="icTerminal" s={15} /></span>
          <span className="d-tab"><I g="icGlobe" s={15} /></span>
          <span className="d-sp" />
          <span className="d-tab"><I g="icExpand" s={15} /></span>
        </div>
        <div className="d-body">{children}</div>
      </div>
    </figure>
  );
}

function Shot({ tone = "a" }: { tone?: "a" | "b" | "c" }) {
  // 截图缩略：画成设置页的迷你样子（真实产物是 agent 存下的 PNG）。
  return (
    <span className={"d-shot is-" + tone} aria-hidden="true">
      <span className="d-shot-bar" />
      <span className="d-shot-row" /><span className="d-shot-row is-s" /><span className="d-shot-row" />
      <span className="d-shot-btn" />
    </span>
  );
}

function Disclosure({ icon, title, meta }: { icon: string; title: string; meta?: string }) {
  return (
    <button type="button" className="d-row is-link">
      <I g={icon} s={16} c="d-row-ic" />
      <span className="d-row-title">{title}</span>
      {meta && <span className="d-row-meta">{meta}</span>}
      <I g="icChevronRight" s={14} c="d-row-caret" />
    </button>
  );
}

/* ───────────── A：简报（推荐） ───────────── */
function VersionA({ phone = false }: { phone?: boolean }) {
  const [howOpen, setHowOpen] = useState(true);
  return (
    <div className={"va" + (phone ? " is-phone" : "")}>
      <header className="va-head">
        <h2 className="va-title">代码托管：多平台 PR</h2>
        <button type="button" className="d-icon-btn" aria-label="更多"><I g="icMore" s={16} /></button>
      </header>
      <p className="va-status"><span className="d-dot is-warn" />等你处理 3 件事<span className="va-status-sub">Agent 已做完，2 小时前</span></p>
      <p className="va-summary">GitLab、Gitea、Bitbucket、Gitee 的 PR 都能在 Meowo 里看、评论和合并了。</p>

      <section className="d-sec">
        <h3 className="d-sec-title">需要你</h3>
        <div className="va-asks">
          <div className="va-ask">
            <I g="icGitPr" s={18} c="va-ask-ic" />
            <div className="va-ask-body">
              <div className="va-ask-title">决定是否合并两个 PR</div>
              <div className="va-ask-sub">CI 全部通过，独立审查通过</div>
            </div>
            <button type="button" className="btn-primary va-btn">合并…</button>
          </div>
          <div className="va-ask">
            <I g="icPackage" s={18} c="va-ask-ic" />
            <div className="va-ask-body">
              <div className="va-ask-title">用安装包添加一个非 GitHub 账号试试</div>
              <button type="button" className="va-how" aria-expanded={howOpen} onClick={() => setHowOpen(!howOpen)}>
                怎么试<I g={howOpen ? "icChevronDown" : "icChevronRight"} s={12} />
              </button>
              {howOpen && (
                <ol className="va-steps">
                  <li>安装 <code>meowo-0.9.3-local.exe</code></li>
                  <li>设置 › 代码托管 › 添加账号，选 Gitee</li>
                  <li>打开任一 PR，能看到检查结果和合并按钮</li>
                </ol>
              )}
              <span className="va-btns is-below">
                <button type="button" className="btn-primary va-btn">试过了，没问题</button>
                <button type="button" className="va-btn">有问题…</button>
              </span>
            </div>
          </div>
          <div className="va-ask">
            <I g="icUserCircle" s={18} c="va-ask-ic" />
            <div className="va-ask-body">
              <div className="va-ask-title">给一个 gitlab.com 测试账号</div>
              <div className="va-ask-sub">有了才能实测 GitLab 登录；不给就记为没测</div>
            </div>
            <button type="button" className="va-btn">回复</button>
          </div>
        </div>
      </section>

      <section className="d-sec">
        <h3 className="d-sec-title">成果</h3>
        <div className="d-list">
          <a className="d-row is-link" href="#">
            <I g="icGitPr" s={16} c="d-row-ic is-ok" />
            <span className="d-row-title">#197 多平台 PR 接口</span>
            <span className="d-row-meta"><I g="icCheck" s={12} c="is-ok" /> CI</span>
            <I g="icExternal" s={13} c="d-row-caret" />
          </a>
          <a className="d-row is-link" href="#">
            <I g="icGitPr" s={16} c="d-row-ic is-ok" />
            <span className="d-row-title">#198 设置里的「代码托管」分区</span>
            <span className="d-row-meta"><I g="icCheck" s={12} c="is-ok" /> CI</span>
            <I g="icExternal" s={13} c="d-row-caret" />
          </a>
          <a className="d-row is-link" href="#">
            <I g="icPackage" s={16} c="d-row-ic" />
            <span className="d-row-title">meowo-0.9.3-local.exe</span>
            <span className="d-row-meta">本地安装包</span>
            <I g="icFolderOpen" s={13} c="d-row-caret" />
          </a>
        </div>
        <div className="va-shots"><Shot tone="a" /><Shot tone="b" /><Shot tone="c" /></div>
      </section>

      <section className="d-sec">
        <div className="d-list">
          <button type="button" className="d-row is-link">
            <I g="icCircleCheck" s={16} c="d-row-ic" />
            <span className="d-row-title">验收</span>
            <span className="d-row-meta">5 项已验证 · 1 项等账号 · 1 项不做</span>
            <I g="icChevronRight" s={14} c="d-row-caret" />
          </button>
          <Disclosure icon="icFileText" title="需求与方案" />
          <Disclosure icon="icLightbulb" title="定下的事" meta="4" />
          <Disclosure icon="icList" title="工作记录" meta="23" />
        </div>
      </section>
    </div>
  );
}

/* ───────────── B：按负责人分的清单（保守） ───────────── */
function VersionB() {
  return (
    <div className="vb">
      <header className="va-head">
        <h2 className="va-title">代码托管：多平台 PR</h2>
        <span className="vb-ring"><svg width="16" height="16" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="none" stroke="var(--fill-selected)" strokeWidth="2" /><circle cx="8" cy="8" r="6" fill="none" stroke="var(--cc-ok-vivid)" strokeWidth="2" strokeLinecap="round" strokeDasharray="26.9 37.7" transform="rotate(-90 8 8)" /></svg>5/7</span>
      </header>
      <div className="vb-stage"><span className="vb-pill">验证</span>Agent 的部分都做完了，剩下的要你来</div>
      <div className="vb-links">
        <a href="#" className="vb-chip"><I g="icGitPr" s={13} />#197</a>
        <a href="#" className="vb-chip"><I g="icGitPr" s={13} />#198</a>
        <a href="#" className="vb-chip"><I g="icPackage" s={13} />安装包</a>
        <a href="#" className="vb-chip"><I g="icImage" s={13} />截图 3</a>
      </div>
      <div className="lead-tabs vb-tabs">
        <button className="lead-tab is-active">清单</button><button className="lead-tab">方案</button><button className="lead-tab">记录</button>
      </div>
      <section className="d-sec">
        <h3 className="d-sec-title">你来 · 3</h3>
        <ul className="vb-list">
          <li><span className="vb-box" />合并 #197、#198<span className="vb-act">打开</span></li>
          <li><span className="vb-box" />装本地安装包，添加一个非 GitHub 账号试用<span className="vb-act">怎么试</span></li>
          <li><span className="vb-box" />提供 gitlab.com 测试账号，用来实测登录<span className="vb-act">回复</span></li>
        </ul>
      </section>
      <section className="d-sec">
        <h3 className="d-sec-title">Agent 已完成 · 5</h3>
        <ul className="vb-list is-done">
          <li><I g="icCheck" s={14} c="is-ok" />四家平台的 PR 列表、检查、合并、评论走同一套接口<span className="vb-ev">证据</span></li>
          <li><I g="icCheck" s={14} c="is-ok" />设置里新增「代码托管」分区</li>
          <li><I g="icCheck" s={14} c="is-ok" />没账号时引导去设置添加</li>
          <li><I g="icCheck" s={14} c="is-ok" />合并前有人推了新提交，拒绝合并并说明原因<span className="vb-ev">证据</span></li>
          <li><I g="icCheck" s={14} c="is-ok" />CI 全部通过<span className="vb-ev">证据</span></li>
        </ul>
      </section>
      <section className="d-sec">
        <h3 className="d-sec-title">不做 · 1</h3>
        <ul className="vb-list is-done"><li><I g="icMinus" s={14} />Azure DevOps<span className="vb-ev">原因</span></li></ul>
      </section>
    </div>
  );
}

/* ───────────── C：项目里的全部 Lead 任务（大胆） ───────────── */
function TaskRow({ title, line, tone, meta, current, children }: { title: string; line: string; tone: "warn" | "run" | "done"; meta?: string; current?: boolean; children?: React.ReactNode }) {
  return (
    <div className={"vc-task" + (current ? " is-current" : "")}>
      <div className="vc-task-head">
        <span className={"d-dot is-" + tone} />
        <span className="vc-task-title">{title}</span>
        {current && <span className="vc-here">本会话</span>}
        {meta && <span className="d-row-meta">{meta}</span>}
      </div>
      <div className="vc-task-line">{line}</div>
      {children}
    </div>
  );
}
function VersionC() {
  return (
    <div className="vc">
      <header className="va-head">
        <h2 className="va-title">Lead · meowo</h2>
        <span className="vc-filter">全部任务<I g="icChevronDown" s={12} /></span>
      </header>
      <section className="d-sec">
        <h3 className="d-sec-title">等你 · 2</h3>
        <TaskRow current title="代码托管：多平台 PR" tone="warn" line="Agent 已做完，等你：合并 2 个 PR、试安装包、给测试账号">
          <div className="vc-actions">
            <button type="button" className="btn-primary va-btn">合并 #197、#198…</button>
            <button type="button" className="va-btn">怎么试安装包</button>
            <button type="button" className="va-btn">回复账号</button>
          </div>
        </TaskRow>
        <TaskRow title="面板浏览器：Agent 控制体验" tone="warn" line="控制态样式出了 3 版，等你挑">
          <div className="vc-actions"><button type="button" className="va-btn">看样稿</button></div>
        </TaskRow>
      </section>
      <section className="d-sec">
        <h3 className="d-sec-title">进行中 · 3</h3>
        <TaskRow title="终端拆分成独立 crate" tone="run" line="正在跑 clippy，零警告后开 PR" meta="6/9" />
        <TaskRow title="对话页标题自动命名" tone="run" line="写测试中" meta="2/5" />
        <TaskRow title="工具结果里的图片存成文件" tone="run" line="等独立审查" meta="4/4" />
      </section>
      <section className="d-sec">
        <div className="d-list"><Disclosure icon="icCircleCheck" title="已完成" meta="13" /></div>
      </section>
    </div>
  );
}

/* ───────────── 现状（对照） ───────────── */

function App() {
  if (only === "A") return <div className="d-page is-one"><Frame><VersionA /></Frame></div>;
  if (only === "B") return <div className="d-page is-one"><Frame><VersionB /></Frame></div>;
  if (only === "C") return <div className="d-page is-one"><Frame><VersionC /></Frame></div>;
  if (only === "M") return <div className="d-page is-one is-phone"><div className="d-phone"><div className="d-phone-bar"><I g="icChevronLeft" s={20} /><span>Lead</span></div><VersionA phone /></div></div>;
  return (
    <div className="d-page">
      <Frame label="A 简报：等谁 → 需要你 → 成果（推荐）"><VersionA /></Frame>
      <Frame label="B 清单按负责人分（保守）"><VersionB /></Frame>
      <Frame label="C 项目里全部任务（大胆）"><VersionC /></Frame>
    </div>
  );
}

ReactDOM.createRoot(document.getElementById("root")!).render(<App />);
