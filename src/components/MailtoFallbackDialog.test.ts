// @vitest-environment jsdom

import { mount } from "@vue/test-utils";
import { describe, expect, it, vi } from "vitest";
import MailtoFallbackDialog from "./MailtoFallbackDialog.vue";

describe("mailto fallback dialog", () => {
  it("shows the email, copies it, and emits the three actions", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    const wrapper = mount(MailtoFallbackDialog, {
      props: { email: "support@sayall.app" },
    });

    expect(wrapper.text()).toContain("support@sayall.app");
    expect(wrapper.text()).toContain("设置 → 应用 → 默认应用 → Outlook");

    await wrapper.find(".mailto-copy").trigger("click");
    await Promise.resolve();
    expect(writeText).toHaveBeenCalledWith("support@sayall.app");
    expect(wrapper.find(".mailto-copy").text()).toContain("已复制");

    await wrapper.find(".mailto-open").trigger("click");
    expect(wrapper.emitted("open")).toHaveLength(1);

    await wrapper.find(".mailto-actions .secondary-button").trigger("click");
    expect(wrapper.emitted("open-settings")).toHaveLength(1);

    await wrapper.find(".mailto-cancel").trigger("click");
    expect(wrapper.emitted("close")).toHaveLength(1);
  });
});
