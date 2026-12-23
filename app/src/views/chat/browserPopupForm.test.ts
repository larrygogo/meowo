import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";

const init = readFileSync(resolve(__dirname, "../../../src-tauri/src/browser_pane/popup_form.js"), "utf8");

describe("面板浏览器新窗口表单", () => {
  const submitted: string[] = [];
  const original = HTMLFormElement.prototype.submit;
  beforeAll(() => {
    HTMLFormElement.prototype.submit = vi.fn(function (this: HTMLFormElement) {
      submitted.push(this.getAttribute("target") ?? "");
    });
    window.eval(init);
  });
  afterAll(() => { HTMLFormElement.prototype.submit = original; });

  it("原生提交时把 POST 留在当前页，保留表单字段、原目标和已有 iframe", () => {
    try {
      const form = document.createElement("form");
      form.innerHTML = '<input name="order" value="fake-order">';
      form.method = "post";
      form.target = "payWin";
      document.body.append(form);
      form.submit();
      expect(form.target).toBe("payWin");
      expect(new FormData(form).get("order")).toBe("fake-order");
      const frame = document.createElement("iframe");
      frame.name = "payWin";
      document.body.append(frame);
      form.submit();
      form.target = "_blank";
      form.submit();
      form.method = "get";
      form.submit();
      expect(submitted).toEqual(["_self", "payWin", "_self", "_blank"]);
    } finally {
      document.body.replaceChildren();
    }
  });

  it("按钮覆盖表单的目标和方法时按按钮提交，取消后恢复原目标", async () => {
    const form = document.createElement("form");
    const button = document.createElement("button");
    button.setAttribute("formmethod", "post");
    button.setAttribute("formtarget", "_blank");
    form.append(button);
    document.body.append(form);
    let target: string | null = null;
    form.addEventListener("submit", (event) => {
      target = button.getAttribute("formtarget");
      event.preventDefault();
    });
    button.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    form.remove();
    expect(target).toBe("_self");
    expect(button.getAttribute("formtarget")).toBe("_blank");
  });
});
