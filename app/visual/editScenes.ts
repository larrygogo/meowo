// 文件修改卡的截图场景（flow-edits）：一次对话里把编辑卡的几种样子都摆出来——带行号的长 diff、
// 写入、一次补丁改四个文件（修改/新建/删除/改名）、改失败。终端会话那套 ChatItem 形状，桌面和手机共用。
type Lang = "zh" | "en";

const ROOT = "C:/dev/web-app";

function longEditLines(): string[] {
  const out: string[] = [" import { z } from \"zod\";", " "];
  out.push("-export function validateLogin(form: LoginForm) {");
  out.push("-  const errors: Record<string, string> = {};");
  out.push("-  if (!form.email) errors.email = \"required\";");
  out.push("-  if (!/^[^@]+@[^@]+$/.test(form.email)) errors.email = \"invalid\";");
  out.push("-  if (form.password.length < 8) errors.password = \"too short\";");
  out.push("-  return errors;");
  out.push("-}");
  out.push("+export const loginSchema = z.object({");
  out.push("+  email: z.string().min(1, \"required\").email(\"invalid\"),");
  out.push("+  password: z.string().min(8, \"too short\"),");
  out.push("+  remember: z.boolean().default(false),");
  out.push("+});");
  out.push("+");
  out.push("+export type LoginInput = z.infer<typeof loginSchema>;");
  out.push("+");
  for (let i = 0; i < 18; i += 1) out.push(`+export const rule${i + 1} = loginSchema.shape.email.describe("rule ${i + 1}");`);
  out.push(" ");
  out.push(" export default loginSchema;");
  return out;
}

export function editSceneItems(lang: Lang, ts: string): unknown[] {
  const zh = lang === "zh";
  const at = (n: number) => new Date(Date.parse(ts) + n * 1000).toISOString();
  const lines = longEditLines();
  const writeBody = Array.from({ length: 24 }, (_, i) => (i === 0 ? "import { describe, expect, it } from \"vitest\";" : `  it("case ${i}", () => expect(loginSchema.safeParse(sample${i}).success).toBe(true));`)).join("\n");
  return [
    { type: "user_text", id: "e-u", timestamp: at(0), text: zh ? "把登录校验收进 zod schema，顺便补测试、清掉旧文件。" : "Move login validation into a zod schema, add tests, and remove the old files." },
    // Claude Edit：回执带真实行号的 diff，40 多行，看展开后的高度上限。
    { type: "tool_use", id: "e-1", timestamp: at(2), name: "Edit", kind: "edit", summary: `${ROOT}/src/schemas/login.ts`,
      detail: { kind: "edit", path: `${ROOT}/src/schemas/login.ts`, old: "", new: "", replace_all: false, truncated: false } },
    { type: "tool_result", id: "e-1r", timestamp: at(4), tool_use_id: "e-1", text: "ok", is_error: false,
      patch: [{ old_start: 1, new_start: 1, lines }] },
    // Write：新写一个测试文件。
    { type: "tool_use", id: "e-2", timestamp: at(6), name: "Write", kind: "write", summary: `${ROOT}/src/schemas/login.test.ts`,
      detail: { kind: "write", path: `${ROOT}/src/schemas/login.test.ts`, content: writeBody, lines: 24, truncated: false } },
    { type: "tool_result", id: "e-2r", timestamp: at(7), tool_use_id: "e-2", text: "File created successfully", is_error: false },
    // 一次补丁改四个文件：修改、新建、删除、改名。
    { type: "tool_use", id: "e-3", timestamp: at(9), name: "apply_patch", kind: "edit", summary: "",
      detail: { kind: "patch", files: [
        { path: `${ROOT}/src/components/LoginForm.tsx`, op: "update", hunks: [{ old_start: 12, new_start: 12, lines: [
          "   const [form, setForm] = useState<LoginInput>(initial);",
          "-  const errors = validateLogin(form);",
          "+  const parsed = loginSchema.safeParse(form);",
          "+  const errors = parsed.success ? {} : parsed.error.flatten().fieldErrors;",
          "   return (",
        ] }], added: 2, removed: 1, truncated: false },
        { path: `${ROOT}/src/schemas/index.ts`, op: "add", hunks: [{ old_start: 0, new_start: 1, lines: ["+export * from \"./login\";"] }], added: 1, removed: 0, truncated: false },
        { path: `${ROOT}/src/utils/validate.ts`, op: "delete", hunks: [], added: 0, removed: 38, truncated: false },
        { path: `${ROOT}/src/utils/form.ts`, op: "update", move_to: `${ROOT}/src/lib/form.ts`, hunks: [], added: 0, removed: 0, truncated: false },
      ] } },
    { type: "tool_result", id: "e-3r", timestamp: at(11), tool_use_id: "e-3", text: "Success. Updated the following files", is_error: false },
    // 改失败：要替换的原文没找到。
    { type: "tool_use", id: "e-4", timestamp: at(13), name: "Edit", kind: "edit", summary: `${ROOT}/src/pages/Login.tsx`,
      detail: { kind: "edit", path: `${ROOT}/src/pages/Login.tsx`, old: "validateLogin(form)", new: "loginSchema.parse(form)", replace_all: false, truncated: false } },
    { type: "tool_result", id: "e-4r", timestamp: at(14), tool_use_id: "e-4", text: "String to replace not found in file.", is_error: true },
    { type: "assistant_text", id: "e-a", timestamp: at(16), text: zh ? "校验已收进 `loginSchema`，旧的 `validate.ts` 删掉了；`Login.tsx` 那处没改上，我再看一下。" : "Validation now lives in `loginSchema` and the old `validate.ts` is gone; the edit to `Login.tsx` did not apply, checking it next." },
  ];
}
