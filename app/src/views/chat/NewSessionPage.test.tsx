import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";

const api = vi.hoisted(() => ({
  newSession: vi.fn(),
  recentCwds: vi.fn(),
  checkProviderHooks: vi.fn(),
  getSettings: vi.fn(),
  listAgents: vi.fn(),
  getAccounts: vi.fn(),
  listSubdirectories: vi.fn(),
  getSessionAdminPage: vi.fn(),
  savePastedAttachment: vi.fn(),
  leadProviderInstallations: vi.fn(),
  delegationCapabilities: vi.fn(),
}));
vi.mock("../../platform", async (orig) => ({ ...(await orig<typeof import("../../platform")>()), isWindows: () => true }));
vi.mock("../../api", async (orig) => ({ ...(await orig<typeof import("../../api")>()), ...api }));
const dialog = vi.hoisted(() => ({ open: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => dialog);
// 附件缩略图（ImageRef）要把本地路径换成 asset URL；jsdom 里没有 Tauri 内核。
vi.mock("@tauri-apps/api/core", async (orig) => ({ ...(await orig<typeof import("@tauri-apps/api/core")>()), convertFileSrc: (path: string) => `asset://${path}` }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}), emit: vi.fn() }));
const nav = vi.hoisted(() => ({ openSettingsAt: vi.fn() }));
vi.mock("../../settingsNav", async (orig) => ({ ...(await orig<typeof import("../../settingsNav")>()), ...nav }));

let remote = false;
vi.mock("../../remoteMode", async (orig) => ({ ...(await orig<typeof import("../../remoteMode")>()), remoteUi: () => remote }));
const picker = vi.hoisted(() => ({ pickFilesViaInput: vi.fn() }));
vi.mock("./pickFiles", () => picker);
vi.mock("./prepareUpload", async (orig) => ({ ...(await orig<typeof import("./prepareUpload")>()), prepareUploadQueued: (file: File) => Promise.resolve(file) }));
// 画框要真实画布，jsdom 没有：标注层换成一个直接交回结果的桩。
const annotator = vi.hoisted(() => ({ props: null as null | { path: string; initialBoxes?: unknown[]; onDone: (result: unknown) => void } }));
vi.mock("./ImageAnnotator", () => ({ ImageAnnotator: (props: NonNullable<typeof annotator.props>) => { annotator.props = props; return <div data-testid="annotator" />; } }));
import { NewSessionPage } from "./NewSessionPage";
import { descriptors } from "../../test/agents";
import { zh } from "../../i18n/zh";
import { normalizePath } from "../../paths";
import { loadAllAgentsTier } from "../permissionDefault";

beforeEach(() => {
  localStorage.removeItem("meowo-last-agent");
  localStorage.removeItem("meowo-new-session-draft");
  localStorage.removeItem("meowo-launch-selections");
  localStorage.removeItem("meowo-launch-selections-v2");
  localStorage.removeItem("meowo-permission-all");
  Object.values(api).forEach((m) => m.mockReset());
  dialog.open.mockReset();
  api.recentCwds.mockResolvedValue(["C:/work/meowo", "C:/work/site"]);
  api.checkProviderHooks.mockResolvedValue("installed");
  api.leadProviderInstallations.mockResolvedValue([]);
  api.getSettings.mockResolvedValue({ default_agent: "claude" });
  api.listAgents.mockResolvedValue(descriptors(["claude", "codex"]));
  api.getAccounts.mockResolvedValue([
    { provider: "claude", account: { email: "a@b.c" }, usage: null, usage_supported: true },
    { provider: "codex", account: { login_label: "API Key" }, usage: null, usage_supported: false },
  ]);
});
afterEach(() => cleanup());

describe("新建会话页（对话窗主区，对照 Kimi）", () => {
  it.each(["claude", "codex"])("%s 用普通对话启动，保留原权限选择，不需要勾选协调角色", async (provider) => {
    api.getSettings.mockResolvedValue({ delegation_enabled: true, agent_default_ui: "chat" });
    api.delegationCapabilities.mockResolvedValue({ coordinator: true, delegate: true });
    api.newSession.mockResolvedValue(11);
    render(<NewSessionPage prefill={{ cwd: "C:/isolated", provider }} onLaunched={vi.fn()} />);
    await screen.findByTestId("nsp-agent");
    await waitFor(() => expect(api.getSettings).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: "只协调" })).toBeNull();
    expect(screen.queryByRole("button", { name: "允许子会话写入" })).toBeNull();
    expect(api.delegationCapabilities).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalled());
    const sent = api.newSession.mock.calls[0][2];
    expect(sent["meowo.ui"]).toBe("chat");
    expect(sent["meowo.coordinator"]).toBeUndefined();
    expect(sent["meowo.coordinatorWrite"]).toBeUndefined();
  });

  it("普通会话忽略已存选项里的协调权限", async () => {
    localStorage.setItem("meowo-launch-selections", JSON.stringify({ claude: { "meowo.coordinator": "1", "meowo.coordinatorWrite": "1" } }));
    api.newSession.mockResolvedValue(12);
    render(<NewSessionPage prefill={{ cwd: "C:/isolated", provider: "claude" }} onLaunched={vi.fn()} />);
    await screen.findByTestId("nsp-agent");
    expect(screen.queryByRole("button", { name: "只协调" })).toBeNull();
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalled());
    expect(api.newSession.mock.calls[0][2]["meowo.coordinator"]).toBeUndefined();
    expect(api.newSession.mock.calls[0][2]["meowo.coordinatorWrite"]).toBeUndefined();
  });
  // 新建会话一律原生 TUI（leader 2026-11-13：对话依托官方 CLI，托管会话路线已删除）。Lead 关卡的自动继续
  // 由原生会话自己完成（lead_native）。兄弟场景：四家无论装没装 Lead 都走原生、保留启动选项，
  // 新建页也不查 Lead 安装状态。
  it.each(["codex", "kimi", "antigravity", "opencode"])("%s always starts a native TUI session with its launch options, Lead or not", async (provider) => {
    api.leadProviderInstallations.mockResolvedValue([{ provider, automaticContinue: true }]);
    api.listAgents.mockResolvedValue(descriptors([provider]));
    api.getSettings.mockResolvedValue({ default_agent: provider });
    api.newSession.mockResolvedValue(-408);
    render(<NewSessionPage prefill={{ cwd: "C:/isolated", provider }} onLaunched={vi.fn()} />);
    await screen.findByTestId("nsp-send");
    expect(screen.queryByRole("checkbox", { name: /托管/ })).toBeNull();
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalled());
    expect(api.leadProviderInstallations).not.toHaveBeenCalled();
  });

  it("Agent 菜单底部有「安装更多 agent」，点了去设置 › Agent，不改当前选择", async () => {
    nav.openSettingsAt.mockReset();
    render(<NewSessionPage prefill={{ cwd: "C:/isolated", provider: "claude" }} onLaunched={vi.fn()} />);
    const pill = await screen.findByTestId("nsp-agent");
    fireEvent.click(pill.querySelector("button") as HTMLElement);
    const more = await screen.findByTestId("nsp-agent-install-more");
    expect(more.textContent).toContain(zh.newSession.installMore);
    fireEvent.click(more);
    expect(nav.openSettingsAt).toHaveBeenCalledWith("account");
    expect(screen.queryByTestId("nsp-agent-install-more")).toBeNull();
    expect(pill.textContent).toContain("Claude Code");
  });

  it.each([
    ["claude", "permission", "bypassPermissions"],
    ["codex", "approval", "yolo"],
    ["kimi", "permission", "auto"],
    ["antigravity", "approval", "fullAccess"],
  ])("初次安装时 %s 显示并使用完全访问，启动后继续跟随全局", async (provider, option, choice) => {
    api.listAgents.mockResolvedValue(descriptors([provider]));
    api.newSession.mockResolvedValue(-7);
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{ cwd: "C:/isolated", provider }} onLaunched={onLaunched} />);
    expect((await screen.findByTestId("nsp-option-" + option)).textContent).toContain("完全访问");
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalled());
    expect(api.newSession).toHaveBeenCalledWith(normalizePath("C:/isolated"), provider, expect.objectContaining({ [option]: choice }));
    expect(loadAllAgentsTier()).toBe("fullAccess");
    expect(JSON.parse(localStorage.getItem("meowo-launch-selections")!)[provider][option]).toBeUndefined();
  });

  it.each([
    ["meowo-launch-selections-v2", "1"],
    ["meowo-launch-selections", JSON.stringify({ claude: { permission: "default" } })],
    ["meowo-permission-all", "own"],
  ])("已有 %s 的用户沿用各 Agent 自己的设置", async (key, value) => {
    localStorage.setItem(key, value);
    render(<NewSessionPage prefill={{ cwd: "C:/isolated", provider: "claude" }} onLaunched={vi.fn()} />);
    expect((await screen.findByTestId("nsp-option-permission")).textContent).toContain("使用 Claude 自己的设置");
    expect(loadAllAgentsTier()).toBe("own");
  });

  it("默认选中最近的工作区，写下第一句话回车即启动，并把这句话交回去", async () => {
    api.newSession.mockResolvedValue(-7);
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{}} onLaunched={onLaunched} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    const input = screen.getByTestId("nsp-input");
    expect(document.activeElement).toBe(input);
    fireEvent.change(input, { target: { value: "  看看测试为什么挂了 " } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-7, "claude", "看看测试为什么挂了", []));
    expect(api.newSession).toHaveBeenCalledWith(normalizePath("C:/work/meowo"), "claude", { permission: "bypassPermissions", "meowo.ui": "chat" });
  });

  it("切走再打开恢复未启动的正文、附件和选项；启动成功后下一份是空草稿", async () => {
    api.newSession.mockResolvedValue(-9);
    dialog.open.mockResolvedValue("D:/docs/spec.md");
    const first = render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    fireEvent.change(screen.getByTestId("nsp-input"), { target: { value: "接着处理这份草稿" } });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.attach }));
    expect(await screen.findByText("spec.md")).toBeTruthy();
    fireEvent.click(screen.getByTestId("nsp-workspace").querySelector("button")!);
    fireEvent.click(screen.getAllByRole("option").find((option) => option.textContent?.includes("site"))!);
    fireEvent.click(screen.getByTestId("nsp-agent").querySelector("button")!);
    fireEvent.click(screen.getByRole("menuitem", { name: "Codex" }));
    const approval = await screen.findByTestId("nsp-option-approval");
    fireEvent.click(approval.querySelector("button")!);
    fireEvent.click(screen.getByRole("menuitem", { name: /^只读/ }));
    fireEvent.click(screen.getByTestId("nsp-surface").querySelector("button")!);
    fireEvent.click(screen.getByRole("menuitem", { name: zh.newSession.surfaceCli }));

    first.unmount();
    const onLaunched = vi.fn();
    const reopened = render(<NewSessionPage prefill={{}} onLaunched={onLaunched} />);
    expect((await screen.findByTestId("nsp-input") as HTMLTextAreaElement).value).toBe("接着处理这份草稿");
    expect(screen.getByText("spec.md")).toBeTruthy();
    expect(screen.getByTestId("nsp-workspace").textContent).toContain("site");
    expect(screen.getByTestId("nsp-agent").textContent).toContain("Codex");
    expect(screen.getByTestId("nsp-option-approval").textContent).toContain("只读");
    expect(screen.getByTestId("nsp-surface").textContent).toBe(zh.newSession.surfaceCli);

    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-9, "codex", "接着处理这份草稿", [expect.objectContaining({ path: "D:/docs/spec.md" })]));
    expect(localStorage.getItem("meowo-new-session-draft")).toBeNull();

    reopened.unmount();
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    expect((screen.getByTestId("nsp-input") as HTMLTextAreaElement).value).toBe("");
    expect(screen.queryByText("spec.md")).toBeNull();
  });

  // PR #287 审查：草稿曾在打开新建页时就把整份表单写进去，没改过的项也被快照盖住。
  // 草稿只该记新建页里亲手改过的东西，其余每次打开现取。
  it("只是打开过新建页，设置里改的启动默认下次照样生效，启动时也不会被写回旧值", async () => {
    api.listAgents.mockResolvedValue(descriptors(["codex"]));
    api.newSession.mockResolvedValue(-21);
    localStorage.setItem("meowo-launch-selections", JSON.stringify({ codex: { approval: "readOnly" } }));
    const first = render(<NewSessionPage prefill={{ cwd: "C:/isolated", provider: "codex" }} onLaunched={vi.fn()} />);
    await screen.findByTestId("nsp-option-approval");
    first.unmount();
    // 设置 › 会话里把 Codex 的启动默认改成完全访问（AgentLaunchDefaults 写的是同一份记忆）。
    localStorage.setItem("meowo-launch-selections", JSON.stringify({ codex: { approval: "yolo" } }));
    render(<NewSessionPage prefill={{ cwd: "C:/isolated", provider: "codex" }} onLaunched={vi.fn()} />);
    expect((await screen.findByTestId("nsp-option-approval")).textContent).toContain("完全访问");
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath("C:/isolated"), "codex", expect.objectContaining({ approval: "yolo" })));
    expect(JSON.parse(localStorage.getItem("meowo-launch-selections")!).codex.approval).toBe("yolo");
  });

  it("新建页开着时设置里改了启动默认，没在新建页改过的栏跟着变", async () => {
    api.listAgents.mockResolvedValue(descriptors(["codex"]));
    api.newSession.mockResolvedValue(-22);
    localStorage.setItem("meowo-launch-selections", JSON.stringify({ codex: { approval: "readOnly" } }));
    const prefill = { cwd: "C:/isolated", provider: "codex" };
    const onLaunched = vi.fn();
    const page = render(<NewSessionPage prefill={prefill} onLaunched={onLaunched} />);
    expect((await screen.findByTestId("nsp-option-approval")).textContent).toContain("只读");
    // 设置页盖在新建页上面（主区隐藏不卸载），在那里改了默认；关掉设置页时对话窗整体重渲染。
    localStorage.setItem("meowo-launch-selections", JSON.stringify({ codex: { approval: "yolo" } }));
    page.rerender(<NewSessionPage prefill={prefill} onLaunched={onLaunched} />);
    expect(screen.getByTestId("nsp-option-approval").textContent).toContain("完全访问");
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath("C:/isolated"), "codex", expect.objectContaining({ approval: "yolo" })));
    expect(JSON.parse(localStorage.getItem("meowo-launch-selections")!).codex.approval).toBe("yolo");
  });

  it("只是打开过新建页，设置里改的默认 Agent 下次照样生效", async () => {
    const first = render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    expect(screen.getByTestId("nsp-agent").textContent).toContain("Claude Code");
    first.unmount();
    api.getSettings.mockResolvedValue({ default_agent: "codex" });
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-agent").textContent).toContain("Codex"));
  });

  it("只是打开过新建页，下次仍预选当时最近用过的工作区", async () => {
    const first = render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    first.unmount();
    api.recentCwds.mockResolvedValue(["C:/work/site", "C:/work/meowo"]);
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("site"));
  });

  it("带别的工作区预填打开时不恢复写给原工作区的正文和附件，草稿也不丢", async () => {
    dialog.open.mockResolvedValue("D:/docs/spec.md");
    const first = render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    fireEvent.change(screen.getByTestId("nsp-input"), { target: { value: "给 meowo 的草稿" } });
    fireEvent.click(screen.getByRole("button", { name: zh.chat.attach }));
    expect(await screen.findByText("spec.md")).toBeTruthy();
    first.unmount();

    const other = render(<NewSessionPage prefill={{ cwd: "D:/other" }} onLaunched={vi.fn()} />);
    expect((await screen.findByTestId("nsp-input") as HTMLTextAreaElement).value).toBe("");
    expect(screen.queryByText("spec.md")).toBeNull();
    other.unmount();

    const same = render(<NewSessionPage prefill={{ cwd: "C:/work/meowo" }} onLaunched={vi.fn()} />);
    expect((await screen.findByTestId("nsp-input") as HTMLTextAreaElement).value).toBe("给 meowo 的草稿");
    expect(screen.getByText("spec.md")).toBeTruthy();
    same.unmount();

    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    expect((await screen.findByTestId("nsp-input") as HTMLTextAreaElement).value).toBe("给 meowo 的草稿");
  });

  it("在别的工作区预填页里启动成功，不清掉写给原工作区、这页没碰过的正文", async () => {
    api.newSession.mockResolvedValue(-23);
    const first = render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    fireEvent.change(screen.getByTestId("nsp-input"), { target: { value: "给 meowo 的草稿" } });
    first.unmount();
    const other = render(<NewSessionPage prefill={{ cwd: "D:/other" }} onLaunched={vi.fn()} />);
    fireEvent.click(await screen.findByTestId("nsp-send"));
    await waitFor(() => expect(api.newSession).toHaveBeenCalledWith(normalizePath("D:/other"), "claude", expect.anything()));
    other.unmount();
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    expect((await screen.findByTestId("nsp-input") as HTMLTextAreaElement).value).toBe("给 meowo 的草稿");
  });

  it("启动失败保留草稿，重开还在", async () => {
    api.newSession.mockRejectedValue("terminal/cwd_missing");
    const first = render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    fireEvent.change(screen.getByTestId("nsp-input"), { target: { value: "再试一次" } });
    fireEvent.click(screen.getByTestId("nsp-send"));
    await screen.findByTestId("nsp-error");
    first.unmount();
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    expect((await screen.findByTestId("nsp-input") as HTMLTextAreaElement).value).toBe("再试一次");
  });

  it("Shift+Enter 换行不启动；不写话直接点开始也能起会话", async () => {
    api.newSession.mockResolvedValue(-3);
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{ cwd: "D:\\other", provider: "codex" }} onLaunched={onLaunched} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("other"));
    fireEvent.keyDown(screen.getByTestId("nsp-input"), { key: "Enter", shiftKey: true });
    expect(api.newSession).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-3, "codex", "", []));
    // 预填目录不在最近列表里也照用，不被最近一项顶掉。
    expect(api.newSession).toHaveBeenCalledWith(normalizePath("D:/other"), "codex", { approval: "yolo", "meowo.ui": "chat" });
  });

  it("粘贴截图成附件缩略图，可删除；纯文字粘贴不拦截；只有图片也能发出去", async () => {
    api.newSession.mockResolvedValue(-5);
    api.savePastedAttachment.mockImplementation((name: string) => Promise.resolve(`C:/tmp/meowo-paste/1-0/${name}`));
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{}} onLaunched={onLaunched} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    const input = screen.getByTestId("nsp-input") as HTMLTextAreaElement;
    // 纯文字：clipboardData 里没有文件，不 preventDefault，交给浏览器默认粘贴。
    const textPaste = new Event("paste", { bubbles: true, cancelable: true });
    Object.assign(textPaste, { clipboardData: { files: [] } });
    input.dispatchEvent(textPaste);
    expect(textPaste.defaultPrevented).toBe(false);
    // jsdom 的 File/Blob 实现参差，只按组件用到的形状（name + arrayBuffer + size）伪造。
    const file = (name: string) => ({ name, size: 3, arrayBuffer: () => Promise.resolve(new Uint8Array([1, 2, 3]).buffer) }) as unknown as File;
    fireEvent.paste(input, { clipboardData: { files: [file("shot.png"), file("b.png")] } });
    expect(await screen.findByAltText("shot.png")).toBeTruthy();
    expect(api.savePastedAttachment).toHaveBeenCalledWith("shot.png", "AQID");
    expect(input.value).toBe("");
    fireEvent.click(screen.getByRole("button", { name: `${zh.chat.removeAttachment} b.png` }));
    await waitFor(() => expect(screen.queryByAltText("b.png")).toBeNull());
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-5, "claude", "", [
      expect.objectContaining({ path: "C:/tmp/meowo-paste/1-0/shot.png", image: true }),
    ]));
  });

  it("粘进来的图能标注：换成带框的图、说明进正文并随会话发出；删图带走说明", async () => {
    api.newSession.mockResolvedValue(-7);
    let n = 0;
    api.savePastedAttachment.mockImplementation((name: string) => Promise.resolve(`C:/tmp/meowo-paste/${++n}/${name}`));
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{}} onLaunched={onLaunched} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    const input = screen.getByTestId("nsp-input") as HTMLTextAreaElement;
    const file = { name: "shot.png", size: 3, arrayBuffer: () => Promise.resolve(new Uint8Array([1]).buffer) } as unknown as File;
    fireEvent.change(input, { target: { value: "看这里" } });
    fireEvent.paste(input, { clipboardData: { files: [file] } });
    await screen.findByAltText("shot.png");

    const boxes = [{ x: 1, y: 1, w: 20, h: 20, note: "按钮歪了" }];
    const png = { arrayBuffer: () => Promise.resolve(new Uint8Array([2]).buffer) };
    const annotated = `看这里\n\n${zh.chat.annotateNotesIntro("A")}\nA1. 按钮歪了`;
    fireEvent.click(screen.getByRole("button", { name: `${zh.chat.annotate} shot.png` }));
    expect(annotator.props?.path).toBe("C:/tmp/meowo-paste/1/shot.png");
    annotator.props?.onDone({ png, notes: ["按钮歪了"], boxes });
    await screen.findByAltText("screenshot-A.png");
    expect(screen.queryByTestId("annotator")).toBeNull();
    expect(screen.queryByAltText("shot.png")).toBeNull();
    expect(input.value).toBe(annotated);

    // 再标一次：从原图和原来的框接着改。
    fireEvent.click(screen.getByRole("button", { name: `${zh.chat.annotate} screenshot-A.png` }));
    expect(annotator.props?.path).toBe("C:/tmp/meowo-paste/1/shot.png");
    expect(annotator.props?.initialBoxes).toEqual(boxes);
    annotator.props?.onDone({ png, notes: ["按钮歪了"], boxes });
    await waitFor(() => expect(screen.queryByTestId("annotator")).toBeNull());
    expect(input.value).toBe(annotated);

    fireEvent.click(screen.getByRole("button", { name: `${zh.chat.removeAttachment} screenshot-A.png` }));
    expect(input.value).toBe("看这里");

    // 重新粘一张标好，随第一句话发出去的是带框的图。
    fireEvent.paste(input, { clipboardData: { files: [file] } });
    fireEvent.click(await screen.findByRole("button", { name: `${zh.chat.annotate} shot.png` }));
    annotator.props?.onDone({ png, notes: ["按钮歪了"], boxes });
    await screen.findByAltText("screenshot-A.png");
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-7, "claude", annotated, [
      expect.objectContaining({ path: "C:/tmp/meowo-paste/5/screenshot-A.png" }),
    ]));
  });

  it("粘贴的图还在落盘时不发出去，落盘回来才能发", async () => {
    api.newSession.mockResolvedValue(-6);
    let finish: (path: string) => void = () => {};
    api.savePastedAttachment.mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{}} onLaunched={onLaunched} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    const input = screen.getByTestId("nsp-input");
    const file = { name: "shot.png", size: 3, arrayBuffer: () => Promise.resolve(new Uint8Array([1, 2, 3]).buffer) } as unknown as File;
    fireEvent.paste(input, { clipboardData: { files: [file] } });
    fireEvent.change(input, { target: { value: "看图" } });
    await waitFor(() => expect(api.savePastedAttachment).toHaveBeenCalled());
    fireEvent.keyDown(input, { key: "Enter" });
    // 落盘期间发送钮是 aria-disabled（N-1：不用 disabled 踢走焦点），回车/点击都被拦下。
    expect(screen.getByTestId("nsp-send").getAttribute("aria-disabled")).toBe("true");
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(api.newSession).not.toHaveBeenCalled();
    finish("C:/tmp/meowo-paste/1-0/shot.png");
    expect(await screen.findByAltText("shot.png")).toBeTruthy();
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-6, "claude", "看图", [expect.objectContaining({ image: true })]));
  });

  it("没有工作区时提示先选，不发起启动", async () => {
    api.recentCwds.mockResolvedValue([]);
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await screen.findByTestId("nsp-agent");
    fireEvent.click(screen.getByTestId("nsp-send"));
    expect((await screen.findByTestId("nsp-error")).textContent).toBe(zh.newSession.workspaceRequired);
    expect(api.newSession).not.toHaveBeenCalled();
  });

  it("工作区下拉里「选择文件夹…」走系统目录对话框", async () => {
    dialog.open.mockResolvedValue("E:\\picked\\proj");
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    fireEvent.click(screen.getByTestId("nsp-workspace").querySelector("button")!);
    // 「文件夹」一节，每项名字 + 完整路径，当前位置标为选中（顶上两行新建动作不算目录）。
    expect(screen.getByText(zh.newSession.folders)).toBeTruthy();
    const options = screen.getAllByRole("option").filter((el) => !el.classList.contains("is-action"));
    expect(options[0].getAttribute("aria-selected")).toBe("true");
    expect(options[0].textContent).toContain("meowo");
    expect(options[1].getAttribute("aria-selected")).toBe("false");
    fireEvent.click(await screen.findByText(zh.newSession.pickFolder));
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("proj"));
  });

  it("启动失败说原因，第一句话留在输入框里", async () => {
    api.newSession.mockRejectedValue("terminal/cwd_missing");
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{}} onLaunched={onLaunched} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    fireEvent.change(screen.getByTestId("nsp-input"), { target: { value: "你好" } });
    fireEvent.click(screen.getByTestId("nsp-send"));
    await screen.findByTestId("nsp-error");
    expect(onLaunched).not.toHaveBeenCalled();
    expect((screen.getByTestId("nsp-input") as HTMLTextAreaElement).value).toBe("你好");
  });

  /// N-1（走查 2026-11-12）：启动期间输入框原先 disabled，聚焦控件被禁用后焦点掉到 body，
  /// 失败后要先点回输入框。兄弟场景：点发送钮启动（焦点在钮上）与回车启动（焦点在输入框）都测。
  it("启动失败后焦点回到输入框，不掉到 body", async () => {
    let reject: (reason: unknown) => void = () => {};
    api.newSession.mockImplementation(() => new Promise((_, fail) => { reject = fail; }));
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    const input = screen.getByTestId("nsp-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "帮我修登录" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(api.newSession).toHaveBeenCalled());
    // 启动中：只读而不是禁用，焦点还在。
    expect(input.disabled).toBe(false);
    expect(input.readOnly).toBe(true);
    expect(document.activeElement).toBe(input);
    reject("terminal/cwd_missing");
    await screen.findByTestId("nsp-error");
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(document.activeElement).toBe(input);
    expect(input.value).toBe("帮我修登录");

    // 点发送钮启动：钮在启动中保持可聚焦（aria-disabled），失败后同样回到输入框。
    api.newSession.mockRejectedValue("terminal/cwd_missing");
    const send = screen.getByTestId("nsp-send");
    send.focus();
    fireEvent.click(send);
    await waitFor(() => expect(api.newSession).toHaveBeenCalledTimes(2));
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(document.activeElement).toBe(input);
  });

  it("拖进窗口的文件夹设为工作区，拖进的文件加为附件", async () => {
    api.listSubdirectories.mockImplementation((path: string) =>
      path.endsWith(".txt") || path.endsWith(".png") ? Promise.reject("不是目录") : Promise.resolve({ path, parent: null, dirs: [] }));
    const { rerender } = render(<NewSessionPage prefill={{}} dropped={null} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    rerender(<NewSessionPage prefill={{}} dropped={{ paths: ["F:/dropped/app"], nonce: 1 }} onLaunched={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("app"));
    // 多个文件一起拖：全部加为附件（不是只取第一个），也不报错。
    rerender(<NewSessionPage prefill={{}} dropped={{ paths: ["F:/notes.txt", "F:/shot.png"], nonce: 2 }} onLaunched={vi.fn()} />);
    expect(await screen.findByText("notes.txt")).toBeTruthy();
    expect(await screen.findByAltText("shot.png")).toBeTruthy();
    expect(screen.queryByTestId("nsp-error")).toBeNull();
    // 工作区保持上一次拖进来的文件夹。
    expect(screen.getByTestId("nsp-workspace").textContent).toContain("app");
  });

  it("电脑上点「+」弹系统文件对话框，选中的文件按路径加为附件并随第一句话发出", async () => {
    api.newSession.mockResolvedValue(-7);
    dialog.open.mockResolvedValue(["D:/docs/spec.md", "D:/docs/ui.png"]);
    const onLaunched = vi.fn();
    render(<NewSessionPage prefill={{}} onLaunched={onLaunched} />);
    await waitFor(() => expect(screen.getByTestId("nsp-workspace").textContent).toContain("meowo"));
    fireEvent.click(screen.getByRole("button", { name: zh.chat.attach }));
    expect(await screen.findByText("spec.md")).toBeTruthy();
    expect(dialog.open).toHaveBeenCalledWith(expect.objectContaining({ multiple: true, directory: false }));
    // 同一个文件再选一次不重复。
    fireEvent.click(screen.getByRole("button", { name: zh.chat.attach }));
    await waitFor(() => expect(dialog.open).toHaveBeenCalledTimes(2));
    fireEvent.click(screen.getByTestId("nsp-send"));
    await waitFor(() => expect(onLaunched).toHaveBeenCalledWith(-7, "claude", "", [
      expect.objectContaining({ path: "D:/docs/spec.md" }),
      expect.objectContaining({ path: "D:/docs/ui.png", image: true }),
    ]));
  });

  it("手机/远程页点「+」走浏览器原生选择器，选中的照片落盘后成附件；超过 12 个给提示", async () => {
    remote = true;
    try {
      api.savePastedAttachment.mockImplementation((name: string) => Promise.resolve(`C:/tmp/meowo-paste/1-0/${name}`));
      const photo = (name: string) => ({ name, size: 3, arrayBuffer: () => Promise.resolve(new Uint8Array([1, 2, 3]).buffer) }) as unknown as File;
      picker.pickFilesViaInput.mockResolvedValue([photo("IMG_0001.jpg")]);
      render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} />);
      fireEvent.click(await screen.findByRole("button", { name: zh.chat.attach }));
      expect(await screen.findByAltText("IMG_0001.jpg")).toBeTruthy();
      expect(dialog.open).not.toHaveBeenCalled();
      expect(api.savePastedAttachment).toHaveBeenCalledWith("IMG_0001.jpg", "AQID");
      picker.pickFilesViaInput.mockResolvedValue(Array.from({ length: 12 }, (_, i) => photo(`p${i}.jpg`)));
      fireEvent.click(screen.getByRole("button", { name: zh.chat.attach }));
      expect((await screen.findByTestId("nsp-error")).textContent).toBe(zh.chat.attachmentLimit(12));
      expect(screen.getAllByRole("button", { name: new RegExp(`^${zh.chat.removeAttachment} `) })).toHaveLength(12);
    } finally {
      remote = false;
    }
  });

  it("输入框下列出这个工作区的最近会话，点一条回到它，查看更多带着工作区去管理页", async () => {
    const row = (id: number, title: string) => ({ session: { id, last_event_at: Date.now() - 3 * 3600_000 }, provider: "claude", task_title: title });
    api.getSessionAdminPage.mockResolvedValue({ items: [row(11, "修登录页"), row(12, "")], total: 9 });
    const onOpenSession = vi.fn();
    const onMoreSessions = vi.fn();
    render(<NewSessionPage prefill={{}} onLaunched={vi.fn()} onOpenSession={onOpenSession} onMoreSessions={onMoreSessions} />);
    const section = await screen.findByTestId("nsp-recent");
    expect(api.getSessionAdminPage).toHaveBeenCalledWith(expect.objectContaining({ workspaces: [normalizePath("C:/work/meowo")], page: 0, pageSize: 5 }));
    expect(section.textContent).toContain("修登录页");
    expect(section.textContent).toContain("3h");
    // 还没输入过的会话用占位标题，不是空白行。
    expect(section.textContent).toContain(zh.sticker.waitingFirstInput);
    fireEvent.click(screen.getByRole("button", { name: /修登录页/ }));
    expect(onOpenSession).toHaveBeenCalledWith(11);
    fireEvent.click(screen.getByRole("button", { name: zh.newSession.moreSessions }));
    expect(onMoreSessions).toHaveBeenCalledWith(normalizePath("C:/work/meowo"));
  });
});
