// 设置页「通用」里的网络代理（全局默认 + 按 Agent 覆盖）。原先独占一个「网络」分区、整页只有这一项，
// 设置页精简（2026-11-19）把它并进通用页第一张卡：默认代理一行，各 Agent 的单独设置折在下面一行里。
//
// 这个分区的**核心难点是如实**：三家 CLI 的代理能力差得很远，UI 不能假装它们一样（2026-07 复核）——
//
//   claude → 代理写进它自己的 settings.json（`env` 块，官方支持）→ 谁启动都生效，含你自己开的终端。
//   codex  → 没有任何配置键能代理它自己的 API 请求（`shell_environment_policy.set` 只注入给它派生的
//            子进程，`features.network_proxy` 只管沙箱内的工具执行）。只能靠进程环境变量，而且连这个
//            都只是部分成立——见 openai/codex#4242，它的各个 HTTP client 并未统一读代理环境变量。
//   kimi   → 配置文件同样无处设代理（`[providers.*.env]` 是给 provider 传 GOOGLE_CLOUD_PROJECT 之类的，
//            官方从没说能拿它设代理）；但它的环境变量支持是三家里最好的：官方明确 HTTP(S)/SOCKS 全走，
//            覆盖模型调用、MCP、登录、更新检查等全部出站流量。
//
// 于是覆盖面天生不齐：claude 是「全部会话」，codex / kimi 只覆盖**从 Meowo 打开的**会话——因为进程
// 环境变量只能注入给我们自己拉起的进程，你在别处开的终端我们够不着。每张卡片必须如实标注这一点。
//
// **不走「写进系统环境变量」那条路**：系统里只有一份 HTTPS_PROXY，三家就得共用同一个代理，
// per-agent 隔离当场作废（「Claude 走境外代理、Kimi 直连」正是最常见的配法），还会波及系统上每一个
// 新开的程序。代价远大于收益。详见 Rust 侧 `proxy.rs` 里的同名说明。
//
// 静默是这里最大的失败模式：代理没生效却不告诉用户为什么（SOCKS 不被支持 / 用户自己设过同名变量
// 而我们没覆盖 / 只对部分场景生效），会让人对着「连不上」毫无线索地瞎试。
import { Fragment, useEffect, useRef, useState } from "react";
import {
  listAgents,
  getEffectiveProxy,
  type AgentDescriptor,
  type ProxyMode,
  type ProxySettings,
} from "../../api";
import { useT } from "../../i18n";
import { useTauriEvent } from "../../hooks/useTauriEvent";
import { useAgentListRefresh } from "../../useAgents";
import { SETTINGS_DEFAULTS, useSettingsState } from "./state";
import { Segmented, SavedNote, useSavedFlash } from "./widgets";
import { InfoTip } from "./InfoTip";
import { Dropdown } from "../menu";

/// 每个模型行的模式，比全局多一个「跟随默认」（= per_agent 里没有该条目）。
type RowMode = ProxyMode | "follow";

/// 后端 apply_to_agent_configs 的单条结果（proxy-applied 事件 / 保存后回传）。
type AgentReport = {
  agent: string;
  skipped: string[];
  unsupported: string | null;
  error: string | null;
};

/// 「能把代理写进自己配置文件（全场景生效）」与「支持 SOCKS」两项，此前是前端自己
/// 维护的两张 agent 名单。它们与后端 ProxySpec 是同一事实的两份拷贝——新 agent 接进来
/// 时前端名单不会自动更新，用户看到的覆盖面说明就是错的，而且不会有任何报错。
/// 现在两项都由 descriptor 随 agent 一起下发（proxy_covers_all_launches /
/// proxy_accepts_socks）。判定与写入一如既往以后端为准，这里只用于选文案。
const isSocks = (u: string) => /^socks[45]?h?:\/\//i.test(u.trim());

/// 代理地址输入框：本地草稿 + 失焦/回车提交。
/// 不做「每键一存」——每敲一个字符都打一次后端校验，非法中间态（如刚敲完 "h"）会疯狂报错。
/// onCommit 返回保存结果（null = 成功，字符串 = 已格式化的失败原因）。
function UrlInput({
  value,
  placeholder,
  onCommit,
}: {
  value: string;
  placeholder: string;
  onCommit: (url: string) => Promise<string | null>;
}) {
  const t = useT();
  const [text, setText] = useState(value);
  const [error, setError] = useState<string | null>(null);
  const saved = useSavedFlash();
  // T-3（2026-11-12 走查，log「input now=http://127.0.0.1:7890」）：保存被拒后 patch 会回读磁盘，
  // value 先变新值再变回旧值，下面的同步 effect 把用户刚敲的草稿冲掉，想改一个字也得重输。
  // 失败后留住草稿（标红 + 原因贴在框下），直到下一次提交成功才重新跟磁盘值同步。
  const keepDraftRef = useRef(false);
  useEffect(() => { if (!keepDraftRef.current) setText(value); }, [value]);
  const commit = () => {
    const u = text.trim();
    // 「没改动」跳过;「改成空」照样提交——删空是明确的清空操作,此前被当成「还没填完」
    // 跳过,失焦后草稿又被磁盘值同步回来,旧代理原地复活。空串的落库语义由 onCommit
    // 方决定(custom+空地址后端会拒,不能原样写)。失败留着的草稿哪怕与磁盘值相同也不重发。
    if (u === value.trim()) return;
    keepDraftRef.current = true;
    void onCommit(u).then((err) => {
      if (err) { setError(err); saved.hide(); return; }
      keepDraftRef.current = false;
      setError(null);
      saved.flash();
    });
  };
  return (
    <>
      <input
        className={"ns-input" + (error ? " is-invalid" : "")}
        type="text"
        autoComplete="off"
        spellCheck={false}
        aria-invalid={error ? true : undefined}
        value={text}
        placeholder={placeholder}
        onChange={(e) => { setText(e.target.value); saved.hide(); }}
        onBlur={commit}
        onKeyDown={(e) => {
          // T-5：回车提交但焦点留在框里（此前 blur() 让焦点掉到 body，键盘用户得从页首重新 Tab）。
          if (e.key === "Enter") commit();
        }}
      />
      <SavedNote shown={saved.shown} fx={saved.fx} />
      {error && <div className="proxy-err remote-port-err" role="alert">{t.settings.saveFailed(error)}</div>}
    </>
  );
}

/// 代理的几行，放进调用方的卡片里（通用页第一张卡）。保存失败经 onError 交给调用方，和同页其他
/// 设置的失败提示放在同一处（卡片里塞不下吸底的错误块）。expandAll：设置搜索时把各 Agent 的行全展开，
/// 否则折起来的行搜不到。
export function ProxyRows({ expandAll = false, onError }: { expandAll?: boolean; onError?: (error: string | null) => void }) {
  const t = useT();
  const [settings, patch] = useSettingsState();
  const setErr = (e: string | null) => onError?.(e ? t.settings.saveFailed(e) : null);
  // 各 Agent 单独设置默认折起：大多数人只设一个默认代理，五家各一行会把通用页撑过一屏。
  // 已经有单独设置的，首次打开就展开，免得人以为设置丢了。
  const [openState, setOpenState] = useState<boolean | null>(null);
  const [agents, setAgents] = useState<AgentDescriptor[]>([]);
  // 各模型（以及全局，键 ""）当前**生效**的代理串。system 模式下这是唯一能看到
  // 「环境变量里到底是什么」的地方——只显示 mode 对用户毫无信息量。
  const [effective, setEffective] = useState<Record<string, string | null>>({});
  // 后端写入 agent 配置的结果：跳过了哪些键、哪家用不了这个代理、哪家写失败了。
  const [reports, setReports] = useState<Record<string, AgentReport>>({});
  // 选了「自定义」但还没填地址的中间态：此时不落盘（后端会拒空地址），只把输入框亮出来。
  const [pending, setPending] = useState<Record<string, boolean>>({});

  const proxy: ProxySettings = settings?.proxy ?? SETTINGS_DEFAULTS.proxy;

  // 只保留**已安装且能被套上代理**的 agent。两层过滤各有其忌讳：
  //   - 配不了代理的 → 给它画输入框，就是请用户配一个静默不生效的代理（这一分区最怕的失败）；
  //   - 没装的 → 还没有可运行的 agent，代理配了也无处生效，先把它装上再说。
  const reloadAgents = () => {
    listAgents()
      .then((all) => setAgents(all.filter((a) => a.supports_proxy && a.installed)))
      .catch(() => {});
  };
  useEffect(reloadAgents, []);
  // 装完一个 agent 它才够格出现在这里（上面按 installed 过滤）——立刻重取，不必重开设置页。
  useAgentListRefresh(reloadAgents);

  // 设置一变就重算生效值（含 system 模式下读到的环境变量）。
  useEffect(() => {
    if (!settings) return;
    let alive = true;
    const keys = ["", ...agents.map((a) => a.id)];
    Promise.all(
      keys.map((k) =>
        getEffectiveProxy(k || undefined)
          .then((p) => [k, p] as const)
          .catch(() => [k, null] as const),
      ),
    ).then((entries) => {
      if (alive) setEffective(Object.fromEntries(entries));
    });
    return () => {
      alive = false;
    };
  }, [settings, agents]);

  // 后端每次写完 agent 配置都会 emit，据此显示「你手设了 HTTPS_PROXY，我没覆盖」这类提示。
  useTauriEvent<AgentReport[]>("proxy-applied", (e) => {
    setReports(Object.fromEntries(e.payload.map((r) => [r.agent, r])));
  });

  const save = (next: ProxySettings) => {
    setErr(null);
    void patch({ proxy: next }).then(setErr);
  };
  // 地址框的保存：失败原因贴在输入框下（T-3），不再同时出底部那条，免得一件事报两遍。
  // 失败时把该行留在「自定义」（pending），否则磁盘值回读成 off/跟随默认后输入框整个卸载，草稿照样丢。
  const saveUrl = (next: ProxySettings, key: string): Promise<string | null> => {
    setErr(null);
    return patch({ proxy: next }).then((e) => {
      if (e) setPending((p) => ({ ...p, [key]: true }));
      return e;
    });
  };

  // ── 全局默认 ──
  const globalMode: ProxyMode = pending[""] ? "custom" : proxy.mode;
  const changeGlobalMode = (m: ProxyMode) => {
    setErr(null);
    // 选 custom 但还没有地址 → 先亮出输入框，等填完再落盘。
    if (m === "custom" && !proxy.url.trim()) {
      setPending((p) => ({ ...p, "": true }));
      return;
    }
    setPending((p) => ({ ...p, "": false }));
    save({ ...proxy, mode: m });
  };

  // ── 按 Agent 覆盖 ──
  const rowMode = (id: string): RowMode =>
    pending[id] ? "custom" : (proxy.per_agent[id]?.mode ?? "follow");

  const changeRowMode = (id: string, m: RowMode) => {
    setErr(null);
    const per = { ...proxy.per_agent };
    if (m === "follow") {
      delete per[id]; // 没有条目 = 跟随全局，不留 {mode:"follow"} 这种后端不认识的值
      setPending((p) => ({ ...p, [id]: false }));
      save({ ...proxy, per_agent: per });
      return;
    }
    if (m === "custom" && !per[id]?.url?.trim()) {
      setPending((p) => ({ ...p, [id]: true }));
      return;
    }
    setPending((p) => ({ ...p, [id]: false }));
    per[id] = { mode: m, url: per[id]?.url ?? "" };
    save({ ...proxy, per_agent: per });
  };

  const commitRowUrl = (id: string, url: string): Promise<string | null> => {
    if (!url) {
      // 删空 = 撤掉该 agent 的自定义代理。后端拒绝 custom+空地址,不能原样落库;
      // 删掉条目即回到「跟随默认」,同时置 pending 让输入框留在原地等重填。
      const per = { ...proxy.per_agent };
      delete per[id];
      setPending((p) => ({ ...p, [id]: true }));
      return saveUrl({ ...proxy, per_agent: per }, id);
    }
    setPending((p) => ({ ...p, [id]: false }));
    return saveUrl({ ...proxy, per_agent: { ...proxy.per_agent, [id]: { mode: "custom", url } } }, id);
  };

  const modeOptions: { value: ProxyMode; label: string }[] = [
    { value: "off", label: t.proxy.off },
    { value: "system", label: t.proxy.system },
    { value: "custom", label: t.proxy.custom },
  ];
  const rowOptions: { value: RowMode; label: string }[] = [
    { value: "follow", label: t.proxy.followGlobal },
    ...modeOptions,
  ];

  const hasEffective = (k: string) => Object.prototype.hasOwnProperty.call(effective, k);

  const effLabel = (k: string) => {
    if (!hasEffective(k)) return null;
    const p = effective[k];
    return p ? t.proxy.effective(p) : t.proxy.effectiveDirect;
  };

  // 有模型正走在一个它不支持的 SOCKS 代理上 → 顶部告警。用生效值判断（含 system 模式读到的环境变量），
  // 不能只看用户填的那一栏。
  const socksBroken = agents.some(
    (a) => !a.proxy_accepts_socks && (effective[a.id] ?? "") !== "" && isSocks(effective[a.id] ?? ""),
  );

  const overrides = Object.keys(proxy.per_agent).length;
  const perAgentOpen = expandAll || (openState ?? overrides > 0);

  return (
    <>
        <div className="row">
          <div className="row-text">
            <div className="row-label">{t.proxy.mode}<InfoTip tip={t.proxy.modeDesc} /></div>
            {/* 不显示、只供设置搜索：搜旧分区名「网络」或英文 network / proxy 时命中这一行，整组子行随它显示，
                通用页其余卡片照常滤掉（挂在分区名上会把整页都带出来，代理又在页尾，窄窗要滚三张卡才看得到）。 */}
            <span className="chat-sronly" aria-hidden="true">{t.proxy.searchExtra}</span>
          </div>
          <Segmented value={globalMode} options={modeOptions} onChange={changeGlobalMode} label={t.proxy.mode} />
        </div>

        {/* 以下各行都是「网络代理」名下的 .row-sub：设置搜索把表头和子行当一组（searchFilter），
            表头命中就整组带出——此前地址行没有可搜的文字，搜「代理」时地址框被滤掉（审查 2026-11-19）。
            proxy-flat：视觉上不缩进，地址框和各 Agent 表头仍贴卡片左内边距。 */}
        {globalMode === "custom" && (
          <div className="row row-sub proxy-flat proxy-url-row">
            <UrlInput
              value={proxy.url}
              placeholder={t.proxy.urlPlaceholder}
              onCommit={(url) => {
                if (!url) {
                  // 删空 = 清掉自定义代理。后端拒绝 custom+空地址,不能原样落库;存成
                  // 直连并清掉旧地址(防复活),置 pending 让输入框留在原地等重填。
                  setPending((p) => ({ ...p, "": true }));
                  return saveUrl({ ...proxy, mode: "off", url: "" }, "");
                }
                setPending((p) => ({ ...p, "": false }));
                return saveUrl({ ...proxy, mode: "custom", url }, "");
              }}
            />
          </div>
        )}

        {globalMode === "system" && (
          <div className="row row-sub proxy-flat proxy-url-row">
            <div className="row-text">
              <div className="row-desc">
                {effective[""] ? t.proxy.systemHint(effective[""]!) : t.proxy.systemNone}
              </div>
            </div>
          </div>
        )}

        {socksBroken && <div className="row row-sub proxy-flat proxy-url-row"><div className="row-text"><div className="row-desc proxy-err">{t.proxy.socksWarn}</div></div></div>}
        {effective[""] && isSocks(effective[""]!) && (
          <div className="row row-sub proxy-flat proxy-url-row"><div className="row-text"><div className="row-desc proxy-err">{t.proxy.updaterSocksHint}</div></div></div>
        )}

      {agents.length > 0 && (
        <>
          <div className="row row-sub proxy-flat proxy-sub-head">
            <div className="row-text">
              <div className="row-label">{t.proxy.perAgent}</div>
              <div className="row-desc">{overrides > 0 ? t.proxy.perAgentCount(overrides) : t.proxy.perAgentNone}</div>
            </div>
            {!expandAll && (
              <button type="button" className="sbtn" aria-expanded={perAgentOpen} onClick={() => setOpenState(!perAgentOpen)}>
                {perAgentOpen ? t.proxy.perAgentClose : t.proxy.perAgentOpen}
              </button>
            )}
          </div>
          {/* 各 Agent 的行同样是「网络代理」的子行（缩进一级），搜「codex」带出「网络代理」表头。 */}
          {perAgentOpen && agents.map((a) => {
            const m = rowMode(a.id);
            const rep = reports[a.id];
            const full = a.proxy_covers_all_launches;
            const label = effLabel(a.id);
            const proxied = hasEffective(a.id) && (effective[a.id] ?? "") !== "";
            return (
              <Fragment key={a.id}>
                <div className="row row-sub">
                  <div className="row-text">
                    <div className="row-label proxy-agent-name">{a.display_name}</div>
                    {/* 自定义模式的输入框已经展示同一个地址，不再在上方重复一遍。 */}
                    {m !== "custom" && label && <div className="row-desc">{label}</div>}
                    {/* 覆盖面：只有真的走了代理才谈得上「生效范围」，直连时说这个是噪音。 */}
                    {proxied && (
                      <div className="row-desc proxy-coverage">
                        {full ? t.proxy.coverageFull : t.proxy.coveragePartial}
                        {/* 为什么覆盖范围不同（写进配置文件 vs 只注环境变量）：样式 .proxy-why 早已存在，
                            文案键却一直没接上——不说原因，用户只会当它是套话。 */}
                        <span className="proxy-why">{full ? t.proxy.coverageFullWhy : t.proxy.coveragePartialWhy}</span>
                      </div>
                    )}
                    {rep?.unsupported && <div className="row-desc proxy-err">{t.proxy.unsupported(rep.unsupported)}</div>}
                    {rep?.skipped?.length ? (
                      <div className="row-desc proxy-err">{t.proxy.skipped(rep.skipped.join("、"))}</div>
                    ) : null}
                    {rep?.error && <div className="row-desc proxy-err">{t.proxy.applyError(rep.error)}</div>}
                  </div>
                  {/* Dropdown 而非 Segmented：4 个选项 × N 个模型的分段控件会把左侧名字挤到换行。 */}
                  <Dropdown value={m} options={rowOptions} onChange={(v: RowMode) => changeRowMode(a.id, v)} />
                </div>
                {m === "custom" && (
                  <div className="row row-sub proxy-url-row">
                    <UrlInput
                      value={proxy.per_agent[a.id]?.url ?? ""}
                      placeholder={t.proxy.urlPlaceholder}
                      onCommit={(url) => commitRowUrl(a.id, url)}
                    />
                  </div>
                )}
              </Fragment>
            );
          })}
        </>
      )}
    </>
  );
}
