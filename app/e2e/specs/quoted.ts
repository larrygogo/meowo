// 浏览器工具把页面脚本的返回值交给 Agent 时，前面加一行「[Meowo: … follows …]」标签，再用反引号围栏包住
// （meowo-protocol 的 fence_material）。测试要的是围栏里的原值：有标签就剥掉标签和围栏，没有就原样返回。
export function unfenced(text: string): string {
  if (!text.startsWith("[Meowo:")) return text;
  const lines = text.split("\n");
  const open = lines.findIndex((line) => /^`{3,}text$/.test(line));
  if (open < 0) return text;
  const fence = lines[open].slice(0, -"text".length);
  const close = lines.lastIndexOf(fence);
  if (close <= open) return text;
  return lines.slice(open + 1, close).join("\n");
}

/** 浏览器工具返回的 JSON 值（剥掉参考资料标签后再解析）。 */
export function parseToolJson<T>(text: string): T {
  return JSON.parse(unfenced(text)) as T;
}
