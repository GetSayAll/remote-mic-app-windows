// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import MacrosPage from "./MacrosPage.vue";
import { clearMacroEditorSession } from "./macro-editor-session";
import { macrosViewSession } from "./macros-view-session";
import type { MacroDefinition, MacroLibraryDocument } from "../lib/bridge";
import { listPresetApps, resolvePresetTarget } from "../lib/bridge";

type CaptureHandler = (edge: { key: string; isPressed: boolean; source?: string }) => void;
let shortcutCaptureHandler: CaptureHandler | null = null;

const baseDefinition: MacroDefinition = {
  schemaVersion: "0.1",
  macroId: "macro.aaaaaaa1",
  version: "1.0.0",
  name: "打开记事本并聚焦",
  steps: [
    { stepId: "step.01", action: "open_application", parameters: { target: "notepad" } },
    { stepId: "step.02", action: "focus_input", parameters: { target: "notepad" } },
  ],
};

const initialLibrary: MacroLibraryDocument = {
  formatVersion: 1,
  definitions: [baseDefinition],
};

const saveMacroSpy = vi.hoisted(() => vi.fn());
const deleteMacroSpy = vi.hoisted(() => vi.fn());
const testMacroDefinitionSpy = vi.hoisted(() => vi.fn());
const testMacroStepSpy = vi.hoisted(() => vi.fn());
const testMacroSpy = vi.hoisted(() => vi.fn());
const getMacroRunStatusSpy = vi.hoisted(() => vi.fn());
const getScriptAuthorizationSnapshotSpy = vi.hoisted(() => vi.fn());
const setScriptsEnabledSpy = vi.hoisted(() => vi.fn());
const authorizeScriptStepSpy = vi.hoisted(() => vi.fn());
const pickScriptFileSpy = vi.hoisted(() => vi.fn());
const activateAppForLearningSpy = vi.hoisted(() => vi.fn());
const learnFocusTargetSpy = vi.hoisted(() => vi.fn());
const learnFocusPointSpy = vi.hoisted(() => vi.fn());
const getButtonMappingsSpy = vi.hoisted(() => vi.fn());
const pickCustomAppSpy = vi.hoisted(() => vi.fn());
const saveButtonMappingsSpy = vi.hoisted(() => vi.fn());
const startShortcutCaptureSpy = vi.hoisted(() => vi.fn());
const stopShortcutCaptureSpy = vi.hoisted(() => vi.fn());
const exportSpy = vi.hoisted(() => vi.fn());
const importSpy = vi.hoisted(() => vi.fn());
const getCombinedActionsSpy = vi.hoisted(() => vi.fn());
const macroReferencesSpy = vi.hoisted(() => vi.fn());

vi.mock("../lib/bridge", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/bridge")>();
  return {
    ...actual,
    getCombinedActions: getCombinedActionsSpy,
    macroReferences: macroReferencesSpy,
    saveMacro: saveMacroSpy,
    deleteMacro: deleteMacroSpy,
    exportCombinedActions: exportSpy,
    importCombinedActions: importSpy,
    testMacro: testMacroSpy,
    testMacroDefinition: testMacroDefinitionSpy,
    testMacroStep: testMacroStepSpy,
    getMacroRunStatus: getMacroRunStatusSpy,
    getScriptAuthorizationSnapshot: getScriptAuthorizationSnapshotSpy,
    setScriptsEnabled: setScriptsEnabledSpy,
    authorizeScriptStep: authorizeScriptStepSpy,
    pickScriptFile: pickScriptFileSpy,
    cancelMacro: vi.fn(async () => true),
    activateAppForLearning: activateAppForLearningSpy,
    learnFocusTarget: learnFocusTargetSpy,
    learnFocusPoint: learnFocusPointSpy,
    getButtonMappings: getButtonMappingsSpy,
    pickCustomApp: pickCustomAppSpy,
    scanRegisteredApps: vi.fn(async () => []),
    saveButtonMappings: saveButtonMappingsSpy,
    startShortcutCapture: startShortcutCaptureSpy,
    stopShortcutCapture: stopShortcutCaptureSpy,
    subscribeShortcutCaptureEdges: vi.fn(async (handler: CaptureHandler) => {
      shortcutCaptureHandler = handler;
      return () => {};
    }),
    resolvePresetTarget: vi.fn(async () => null),
    listPresetApps: vi.fn(async () => [
      { id: "sayall", name: "无线麦 SayAll", installed: true },
      { id: "wechat", name: "微信", installed: true },
      { id: "netease_music", name: "网易云音乐", installed: true },
      { id: "chrome", name: "Chrome 浏览器", installed: true },
      { id: "chatgpt", name: "ChatGPT", installed: true },
      { id: "workbuddy", name: "WorkBuddy", installed: true },
      { id: "dimagent", name: "DimAgent", installed: true },
      { id: "vokie", name: "Vokie", installed: true },
      { id: "notepad", name: "记事本", installed: true },
      { id: "qq", name: "QQ", installed: true },
    ]),
  };
});

async function mountPage(): Promise<VueWrapper<InstanceType<typeof MacrosPage>>> {
  const wrapper = mount(MacrosPage, {
    props: { runtime: null },
  });
  await flushPromises();
  return wrapper;
}

function findButton(wrapper: VueWrapper, text: string) {
  const button = wrapper.findAll("button").find((item) => item.text().includes(text));
  expect(button, `按钮「${text}」应存在`).toBeTruthy();
  return button!;
}

beforeEach(() => {
  shortcutCaptureHandler = null;
  // 编辑会话是模块级的（跨页面切换保留进度）；用例之间必须清空，否则上一条的草稿会在下一条挂载时恢复。
  clearMacroEditorSession();
  // 库首帧快照同样是模块级的；不重置会让后续用例从上一轮的列表开始。
  macrosViewSession.definitions = null;
  getCombinedActionsSpy.mockReset().mockResolvedValue(structuredClone(initialLibrary));
  saveMacroSpy.mockReset().mockImplementation(async (definition: MacroDefinition) => ({
    formatVersion: 1,
    definitions: [definition],
  }));
  deleteMacroSpy.mockReset().mockResolvedValue({
    library: { formatVersion: 1, definitions: [] },
    removedMacroIds: ["macro.aaaaaaa1"],
    rewrittenMacroIds: [],
  });
  macroReferencesSpy.mockReset().mockResolvedValue({ buttons: [], nestedIn: [] });
  testMacroDefinitionSpy.mockReset().mockResolvedValue("test.00000000000000000000000000000001");
  testMacroStepSpy.mockReset().mockResolvedValue("test.00000000000000000000000000000002");
  testMacroSpy.mockReset().mockResolvedValue(undefined);
  getMacroRunStatusSpy.mockReset().mockResolvedValue({ running: false, report: null });
  getScriptAuthorizationSnapshotSpy
    .mockReset()
    .mockResolvedValue({ enabled: false, steps: [] });
  setScriptsEnabledSpy.mockReset().mockResolvedValue(undefined);
  authorizeScriptStepSpy.mockReset().mockResolvedValue(undefined);
  pickScriptFileSpy.mockReset().mockResolvedValue(null);
  vi.mocked(resolvePresetTarget).mockResolvedValue(null);
  activateAppForLearningSpy.mockReset().mockResolvedValue(undefined);
  learnFocusTargetSpy.mockReset().mockResolvedValue({
    controlType: "Edit",
    automationId: "chat-input",
    className: "RichEdit",
  });
  learnFocusPointSpy.mockReset().mockResolvedValue({
    xRatio: 0.5,
    yRatio: 0.82,
    windowWidth: 1200,
    windowHeight: 800,
  });
  getButtonMappingsSpy.mockReset().mockResolvedValue({
    enabled: true,
    actions: {
      ok: {
        single: { type: "open_app", target: "notepad" },
        double: { type: "disabled" },
        long: { type: "disabled" },
      },
    },
  });
  pickCustomAppSpy.mockReset().mockResolvedValue(null);
  saveButtonMappingsSpy.mockReset().mockImplementation(async (mappings: unknown) => mappings);
  startShortcutCaptureSpy.mockReset().mockResolvedValue([]);
  stopShortcutCaptureSpy.mockReset().mockResolvedValue(null);
  exportSpy.mockReset().mockResolvedValue(true);
  importSpy.mockReset().mockResolvedValue(null);
});

afterEach(() => {
  vi.useRealTimers();
});

describe("组合动作页 · 库浏览", () => {
  it("加载后渲染动作列表与只读步骤（名称 + N 个步骤）", async () => {
    const wrapper = await mountPage();
    const items = wrapper.findAll(".macro-item");
    expect(items).toHaveLength(1);
    expect(items[0].text()).toContain("打开记事本并聚焦");
    expect(items[0].text()).toContain("2 个步骤");
    expect(wrapper.findAll(".step-item")).toHaveLength(2);
    expect(wrapper.text()).toContain("聚焦学习过的输入框");
  });

  it("数量显示在主标题右侧，不再显示「我的组合动作」小节标题", async () => {
    const wrapper = await mountPage();
    const heading = wrapper.find(".page-header .macros-heading-row");
    expect(heading.find("h1").text()).toBe("组合动作");
    expect(heading.find(".count-badge").text()).toBe("1");
    expect(wrapper.text()).not.toContain("我的组合动作");
    expect(wrapper.find(".library-pane .search-input").exists()).toBe(true);
    wrapper.unmount();
  });

  it("搜索清除按钮有独立的大点击区，点击后恢复完整列表", async () => {
    const wrapper = await mountPage();
    await wrapper.find(".search-input").setValue("786");
    const clear = wrapper.find(".search-clear");
    expect(clear.exists()).toBe(true);
    expect(clear.attributes("aria-label")).toBe("清除搜索");
    expect((clear.element as HTMLButtonElement).type).toBe("button");
    await clear.trigger("click");
    expect((wrapper.find(".search-input").element as HTMLInputElement).value).toBe("");
    expect(wrapper.find(".search-clear").exists()).toBe(false);
    wrapper.unmount();
  });

  it("状态提示显示 8 秒后自动关闭", async () => {
    const wrapper = await mountPage();
    vi.useFakeTimers();
    await findButton(wrapper, "导出").trigger("click");
    await flushPromises();
    expect(wrapper.find(".macros-inline-status").text()).toContain("组合动作已导出");

    vi.advanceTimersByTime(7_999);
    await flushPromises();
    expect(wrapper.find(".macros-inline-status").exists()).toBe(true);

    vi.advanceTimersByTime(1);
    await flushPromises();
    expect(wrapper.find(".macros-inline-status").exists()).toBe(false);
    wrapper.unmount();
  });

  it("切页重建时首帧直接渲染上次的库（不闪 0）", async () => {
    const first = await mountPage();
    expect(first.findAll(".macro-item")).toHaveLength(1);
    first.unmount();

    // 第二次挂载：库读取故意挂起，验证首帧用的是模块级快照而不是空列表。
    getCombinedActionsSpy.mockReset().mockImplementation(() => new Promise(() => undefined));
    const wrapper = mount(MacrosPage, { props: { runtime: null } });
    expect(wrapper.find(".count-badge").text()).toBe("1");
    expect(wrapper.findAll(".macro-item")[0]?.text()).toContain("打开记事本并聚焦");
    wrapper.unmount();
  });

  it("空库显示空态与创建引导（对齐 Mac 文案），且不显示数量徽标", async () => {
    getCombinedActionsSpy.mockResolvedValue({ formatVersion: 1, definitions: [] });
    const wrapper = await mountPage();
    expect(wrapper.find(".page-header .count-badge").exists()).toBe(false);
    expect(wrapper.text()).toContain("创建第一个组合动作");
    expect(wrapper.text()).toContain("把打开 App、按键或输入框聚焦组合起来，再设到遥控器按键上。");
  });

  it("同一条动作多版本只显示一条（2026-10-15 现场：编辑后变两个）", async () => {
    // 现场形态：编辑一次后文件里同时有 1.0.0 与 1.0.1 两个版本。
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        baseDefinition,
        { ...baseDefinition, version: "1.0.1", name: "改名后的动作" },
      ],
    });
    const wrapper = await mountPage();
    const items = wrapper.findAll(".macro-item");
    expect(items).toHaveLength(1);
    expect(items[0].text()).toContain("改名后的动作");
  });

  it("保存返回多版本时列表仍只显示一条（保存后不出现重复）", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "测试与保存").trigger("click");
    await flushPromises();
    // 后端按不可变版本语义把新版本追加在旧版本之后。
    saveMacroSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        baseDefinition,
        { ...baseDefinition, version: "1.0.1", name: "打开记事本并聚焦" },
      ],
    });
    await findButton(wrapper, "保存修改").trigger("click");
    await flushPromises();
    expect(wrapper.findAll(".macro-item")).toHaveLength(1);
  });

  it("删除确认列出受影响的按键与嵌套引用；确认后调 delete_macro", async () => {
    macroReferencesSpy.mockResolvedValue({
      buttons: [
        { button: "ok", trigger: "single" },
        { button: "home", trigger: "long" },
      ],
      nestedIn: ["父动作"],
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "删除").trigger("click");
    await flushPromises();
    expect(macroReferencesSpy).toHaveBeenCalledWith("macro.aaaaaaa1");
    // 按键会改成未设置、嵌套引用会显示不可用——两者都要在确认前说清楚。
    expect(wrapper.text()).toContain("这些按键会改为");
    expect(wrapper.text()).toContain("确定·单击、主页·长按");
    expect(wrapper.text()).toContain("这些组合动作嵌套引用了它");
    expect(wrapper.text()).toContain("父动作");
    const confirm = wrapper
      .findAll(".delete-confirm button")
      .find((item) => item.text() === "删除")!;
    await confirm.trigger("click");
    await flushPromises();
    expect(deleteMacroSpy).toHaveBeenCalledWith("macro.aaaaaaa1");
    expect(wrapper.text()).toContain("2 个引用它的按键已改为未设置");
  });

  it("没有引用时确认弹窗明说没有影响", async () => {
    macroReferencesSpy.mockResolvedValue({ buttons: [], nestedIn: [] });
    const wrapper = await mountPage();
    await findButton(wrapper, "删除").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("没有按键或组合动作引用它");
  });

  it("测试动作按最新版本执行并轮询终态文案", async () => {
    getMacroRunStatusSpy.mockResolvedValue({
      running: false,
      report: {
        macroId: "macro.aaaaaaa1",
        result: "completed_with_unknown_result",
        elapsedMs: 120,
        steps: [],
      },
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "测试动作").trigger("click");
    await flushPromises();
    expect(testMacroSpy).toHaveBeenCalledWith("macro.aaaaaaa1");
    // 轮询一次后状态行显示终态文案（不谎报成功）。
    await new Promise((resolve) => setTimeout(resolve, 500));
    await flushPromises();
    expect(wrapper.text()).toContain("组合动作已执行，但无法确认第三方 App 的结果");
  });
});

describe("组合动作页 · 编辑向导", () => {
  it("新建：名称 20 字硬截；基本设置里选动作是替换不是累加，且不越过名称门禁", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("新建组合动作");
    // 新建不再先报“已创建”（保存前不写库），也不显示已删除的长提示。
    expect(wrapper.text()).not.toContain("组合动作已创建");
    expect(wrapper.text()).not.toContain("只负责把光标");

    // 新建即带默认名称（对齐 Mac 的“先有名字再编辑”），不再卡在空名称。
    const nameInput = wrapper.get('.basic-body input[type="text"]');
    expect((nameInput.element as HTMLInputElement).value).toBe("组合动作 1");

    await nameInput.setValue("一二三四五六七八九十一二三四五六七八九十二十一");
    expect((nameInput.element as HTMLInputElement).value).toHaveLength(20);

    // 名称已填：选动作停留本步（不自动跳第②步，2026-10-15 门禁修复）。
    await findButton(wrapper, "打开应用").trigger("click");
    await flushPromises();
    expect(wrapper.find(".basic-body").exists()).toBe(true);
    expect(wrapper.text()).toContain("已有 1 个步骤");
    // 选中反馈：动作卡高亮并带勾，避免“点了像没反应”（2026-10-19 现场）。
    const selected = wrapper.find(".action-card.selected");
    expect(selected.exists()).toBe(true);
    expect(selected.text()).toContain("打开应用");
    expect(selected.text()).toContain("✓");

    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    expect(wrapper.find(".steps-body").exists()).toBe(true);
  });

  it("编排步骤的应用选择与按键页一致：chip 网格，点选立即写入步骤", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const body = wrapper.find(".step-card-body");
    expect(body.find("select").exists()).toBe(false);
    const chips = body.findAll(".preset-grid .chip");
    expect(chips.map((chip) => chip.text())).toContain("记事本");
    const sayallChip = chips.find((chip) => chip.text() === "无线麦 SayAll");
    expect(sayallChip, "已安装预设应用应出现在 chip 网格").toBeTruthy();
    await sayallChip!.trigger("click");
    await flushPromises();
    expect(body.find(".chip.selected").text()).toBe("无线麦 SayAll");
    expect(body.text()).toContain("当前：无线麦 SayAll");
  });

  it("名称为空时不给进入下一步（点按钮与点步骤都拦下，2026-10-15 现场）", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    // 新建默认带名称，这里手动清空以验证门禁。
    await wrapper.get('.basic-body input[type="text"]').setValue("");
    // 先选一个动作（此时名称为空）。
    await findButton(wrapper, "打开应用").trigger("click");
    await flushPromises();
    // 「下一步」禁用。
    const next = findButton(wrapper, "下一步");
    expect(next.attributes("disabled")).toBeDefined();
    // 点步骤 pill 也被拦下并给出原因。
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    expect(wrapper.find(".basic-body").exists()).toBe(true);
    expect(wrapper.text()).toContain("先填写组合动作名称");
  });

  it("测试启动失败显示中文原因而不是机器码（invalid:name_empty）", async () => {
    testMacroDefinitionSpy.mockRejectedValueOnce(new Error("invalid:name_empty"));
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "测试与保存").trigger("click");
    await flushPromises();
    await findButton(wrapper, "▶ 测试动作").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("测试失败：请先填写组合动作名称");
    expect(wrapper.text()).not.toContain("invalid:name_empty");
  });

  it("编辑已存动作：保存走新版本号（patch +1）", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    // 直接进入第③步保存。
    await findButton(wrapper, "测试与保存").trigger("click");
    await flushPromises();
    await findButton(wrapper, "保存修改").trigger("click");
    await flushPromises();
    expect(saveMacroSpy).toHaveBeenCalledTimes(1);
    const saved = saveMacroSpy.mock.calls[0][0] as MacroDefinition;
    expect(saved.version).toBe("1.0.1");
    expect(saved.macroId).toBe("macro.aaaaaaa1");
  });

  it("新建动作保存时版本从 1.0.0 起", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    await wrapper.get('.basic-body input[type="text"]').setValue("新动作");
    await findButton(wrapper, "打开应用").trigger("click");
    await flushPromises();
    // 基本设置 →（下一步）编排步骤 →（下一步）循环执行 →（下一步）测试与保存。
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    expect(wrapper.find(".loop-body").exists()).toBe(true);
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    await findButton(wrapper, "保存修改").trigger("click");
    await flushPromises();
    const saved = saveMacroSpy.mock.calls[0][0] as MacroDefinition;
    expect(saved.version).toBe("1.0.0");
    expect(saved.name).toBe("新动作");
    // 关闭循环保存时不写入 repeatCount 字段（对齐 Mac：旧格式保存）。
    expect(saved.repeatCount).toBeUndefined();
  });

  it("快捷键录入：边沿累积，全部松开后写入组合键并显示", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    // 编辑从第①步开始：先进入「编排步骤」。
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();

    await findButton(wrapper, "开始录入").trigger("click");
    await flushPromises();
    expect(startShortcutCaptureSpy).toHaveBeenCalled();

    shortcutCaptureHandler?.({ key: "left_control", isPressed: true });
    shortcutCaptureHandler?.({ key: "left_alt", isPressed: true });
    shortcutCaptureHandler?.({ key: "n", isPressed: true });
    shortcutCaptureHandler?.({ key: "n", isPressed: false });
    shortcutCaptureHandler?.({ key: "left_alt", isPressed: false });
    shortcutCaptureHandler?.({ key: "left_control", isPressed: false });
    await flushPromises();

    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("Ctrl + Alt + N");
    expect(wrapper.text()).toContain("快捷键录入成功");
  });

  it("可添加「切换深色模式」步骤并按原样保存", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const darkModeCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text() === "切换深色模式")!;
    expect(darkModeCard).toBeDefined();
    await darkModeCard.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("在 Windows 的浅色与深色模式之间切换。");
    const added = wrapper.findAll(".step-edit-item").at(-1)!;
    expect(added.text()).toContain("切换深色模式");
    expect(added.text()).toContain("Windows 系统外观");

    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    await findButton(wrapper, "保存修改").trigger("click");
    await flushPromises();
    const saved = saveMacroSpy.mock.calls[0][0] as MacroDefinition;
    const step = saved.steps.at(-1)!;
    expect(step.action).toBe("toggle_dark_mode");
    expect(step.parameters).toEqual({});
  });

  it("Esc 取消录入且不写入", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();
    await findButton(wrapper, "开始录入").trigger("click");
    await flushPromises();
    shortcutCaptureHandler?.({ key: "escape", isPressed: true });
    await flushPromises();
    expect(wrapper.text()).toContain("已取消录入");
    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("尚未录入按键");
  });

  it("录入按钮点击后立即显示录入态，再次点击可取消", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();

    await findButton(wrapper, "开始录入").trigger("click");
    await flushPromises();
    expect(wrapper.get('[data-testid="combo-capture-button"]').text()).toContain("录入中");
    expect(wrapper.get('[data-testid="combo-capture-hint"]').text()).toContain("请按一次单键或组合键");

    await wrapper.get('[data-testid="combo-capture-button"]').trigger("click");
    await flushPromises();
    expect(stopShortcutCaptureSpy).toHaveBeenCalled();
    expect(wrapper.text()).toContain("已取消录入");
    expect(wrapper.get('[data-testid="combo-capture-button"]').text()).toContain("开始录入");
  });

  it("支持录入 Ctrl+[ 并保存为组合动作的按键", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();

    await findButton(wrapper, "开始录入").trigger("click");
    await flushPromises();
    shortcutCaptureHandler?.({ key: "left_control", isPressed: true });
    shortcutCaptureHandler?.({ key: "oem4", isPressed: true });
    shortcutCaptureHandler?.({ key: "oem4", isPressed: false });
    shortcutCaptureHandler?.({ key: "left_control", isPressed: false });
    await flushPromises();

    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("Ctrl + [");
  });

  it("支持录入 Ctrl+] 并保存为组合动作的按键", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();

    await findButton(wrapper, "开始录入").trigger("click");
    await flushPromises();
    shortcutCaptureHandler?.({ key: "left_control", isPressed: true });
    shortcutCaptureHandler?.({ key: "oem6", isPressed: true });
    shortcutCaptureHandler?.({ key: "oem6", isPressed: false });
    shortcutCaptureHandler?.({ key: "left_control", isPressed: false });
    await flushPromises();

    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("Ctrl + ]");
  });

  it("支持录入 Ctrl+小键盘 + 并显示为小键盘按键", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();

    await findButton(wrapper, "开始录入").trigger("click");
    await flushPromises();
    shortcutCaptureHandler?.({ key: "left_control", isPressed: true });
    shortcutCaptureHandler?.({ key: "numpad_add", isPressed: true });
    shortcutCaptureHandler?.({ key: "numpad_add", isPressed: false });
    shortcutCaptureHandler?.({ key: "left_control", isPressed: false });
    await flushPromises();

    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("Ctrl + 小键盘 +");
  });

  it("只按修饰键时给出明确说明，而不是静默无反应", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();

    await findButton(wrapper, "开始录入").trigger("click");
    await flushPromises();
    shortcutCaptureHandler?.({ key: "left_alt", isPressed: true });
    shortcutCaptureHandler?.({ key: "left_alt", isPressed: false });
    await flushPromises();

    expect(wrapper.text()).toContain("仅按住 Alt 或 Ctrl 等修饰键暂不支持");
  });

  it("常用快捷键里的 Enter 显示为 Enter，而不是 Return", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();

    const enterChip = wrapper.findAll(".chip").find((item) => item.text() === "Enter")!;
    await enterChip.trigger("click");
    await flushPromises();
    const display = wrapper.get('[data-testid="chord-display"]').text();
    expect(display).toContain("Enter");
    expect(display).not.toMatch(/return/i);
  });

  it("系统与媒体预设显示动作名与固定快捷键提示，与按键页同步", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();

    const chips = wrapper.findAll(".preset-grid .chip.preset-chip");
    const chipByLabel = (label: string) => {
      const chip = chips.find((item) => item.find(".preset-chip-label").text() === label);
      expect(chip, `未找到预设芯片：${label}`).toBeDefined();
      return chip!;
    };
    expect(chipByLabel("关闭当前窗口").find(".preset-chip-hint").text()).toBe("Alt + F4");
    expect(chipByLabel("关闭当前窗口").attributes("aria-label")).toBe("关闭当前窗口 · Alt + F4");
    expect(chipByLabel("关闭窗口").find(".preset-chip-hint").text()).toBe("Ctrl + W");
    expect(chipByLabel("截图").find(".preset-chip-hint").text()).toBe("Win + Shift + S");
    for (const label of ["切换应用", "显示桌面", "退格", "静音"]) {
      expect(chipByLabel(label).find(".preset-chip-hint").exists(), label).toBe(false);
    }
    expect(chipByLabel("切换应用").attributes("title")).toBe(
      "切换应用：用左、右键选择，按“确定”确认，返回取消",
    );
    expect(chipByLabel("显示桌面").attributes("title")).toBe("显示桌面");
    expect(chipByLabel("关闭当前窗口").attributes("title")).toBe("关闭当前窗口");

    await chipByLabel("切换应用").trigger("click");
    await flushPromises();
    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("Alt + Tab");

    await chipByLabel("显示桌面").trigger("click");
    await flushPromises();
    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("Win + D");

    await chipByLabel("关闭当前窗口").trigger("click");
    await flushPromises();
    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("Alt + F4");
  });

  it("离开组合动作页时停止仍在进行的录入", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const shortcutCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("单键或快捷键"))!;
    await shortcutCard.trigger("click");
    await flushPromises();
    await findButton(wrapper, "开始录入").trigger("click");
    await flushPromises();

    wrapper.unmount();
    await flushPromises();
    expect(stopShortcutCaptureSpy).toHaveBeenCalled();
  });

  it("「执行已有组合动作」候选排除当前动作自身", async () => {
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        baseDefinition,
        { ...baseDefinition, macroId: "macro.bbbbbbb2", name: "另一个动作", steps: [baseDefinition.steps[0]] },
      ],
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const nestedCard = wrapper
      .findAll(".action-card")
      .find((item) => item.text().includes("执行已有组合动作"))!;
    await nestedCard.trigger("click");
    await flushPromises();
    const chips = wrapper.findAll(".step-card-body .chip").map((item) => item.text());
    expect(chips).toContain("另一个动作");
    expect(chips).not.toContain("打开记事本并聚焦");
    expect(wrapper.find(".step-card-body select").exists()).toBe(false);
  });

  it("聚焦步骤按按键页样式分组：预设、打开自定义 APP、目标 APP 与摘要", async () => {
    const target = "C:\\Apps\\Cursor.exe";
    getButtonMappingsSpy.mockResolvedValue({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [
        { name: "Cursor", path: target },
        { name: "Chrome 浏览器", path: "chrome" },
      ],
      focusProfiles: {
        [target]: {
          strategy: "recorded_element",
          recorded: { controlType: "Edit", automationId: "editor", className: "RichEdit" },
        },
      },
      scrollRegions: { [target]: { controlType: "Document", automationId: "RootWebArea" } },
    });
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        {
          ...baseDefinition,
          steps: [{ stepId: "step.01", action: "focus_input", parameters: { target } }],
        },
      ],
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    await wrapper
      .findAll(".step-edit-item")
      .find((item) => item.text().includes("聚焦学习过的输入框"))!
      .trigger("click");
    await flushPromises();

    const body = wrapper.find(".step-card-body");
    expect(body.find(".action-section-title").text()).toBe("打开 APP");
    const presetChips = body.findAll(".app-library .chip").map((chip) => chip.text());
    expect(presetChips).toContain("打开记事本");
    expect(presetChips).toContain("打开自定义 APP");
    expect(body.find(".custom-app-group .target-app-title").text()).toBe("目标 APP");
    expect(body.find(".custom-app-group").text()).toContain("打开 Cursor");
    expect(body.find(".focus-profile-summary").text()).toContain("打开后自动聚焦");
    expect(body.find(".focus-profile-summary").text()).toContain("翻页：已学习");
    expect(body.find(".focus-strategy-option").exists()).toBe(false);

    await body.find(".focus-profile-summary .link-button").trigger("click");
    expect(wrapper.emitted("navigate")?.at(-1)).toEqual([
      { page: "apps", params: { appTarget: target } },
    ]);

    // 目标 APP 组内选中预设目标时，组保持展开（2026-11-14 用户反馈）。
    const chromeChip = body
      .find(".custom-app-group")
      .findAll(".chip")
      .find((chip) => chip.text().includes("Chrome 浏览器"))!;
    await chromeChip.trigger("click");
    await flushPromises();
    expect(body.find(".custom-app-group").exists()).toBe(true);
  });

  it("预置微信显示已记录的点击位置并可去配置", async () => {
    getButtonMappingsSpy.mockResolvedValue({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target: "wechat" },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      focusProfiles: {
        wechat: {
          strategy: "recorded_point",
          point: {
            xRatio: 0.5,
            yRatio: 0.82,
            windowWidth: 1200,
            windowHeight: 800,
          },
        },
      },
    });
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        {
          ...baseDefinition,
          steps: [{ stepId: "step.01", action: "focus_input", parameters: { target: "wechat" } }],
        },
      ],
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    await wrapper
      .findAll(".step-edit-item")
      .find((item) => item.text().includes("聚焦学习过的输入框"))!
      .trigger("click");
    await flushPromises();

    const summary = wrapper.find(".focus-profile-summary");
    expect(summary.text()).toContain("记录点击位置");
    await summary.find(".link-button").trigger("click");
    expect(wrapper.emitted("navigate")?.at(-1)).toEqual([
      { page: "apps", params: { appTarget: "wechat" } },
    ]);
  });

  it("手动添加的预设使用预置能力并保留去配置入口", async () => {
    const target = "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe";
    vi.mocked(listPresetApps).mockResolvedValueOnce([
      { id: "chrome", name: "Chrome 浏览器", installed: true, path: target },
    ]);
    getButtonMappingsSpy.mockResolvedValue({
      enabled: true,
      actions: {
        home: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [{ name: "Chrome 浏览器", path: target }],
      focusProfiles: {},
    });
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        {
          ...baseDefinition,
          steps: [{ stepId: "step.01", action: "focus_input", parameters: { target } }],
        },
      ],
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    await wrapper
      .findAll(".step-edit-item")
      .find((item) => item.text().includes("聚焦学习过的输入框"))!
      .trigger("click");
    await flushPromises();

    const summary = wrapper.find(".focus-profile-summary");
    expect(summary.text()).toContain("使用 APP 快捷键聚焦");
    expect(summary.text()).toContain("翻页：预置可用");
    expect(summary.find(".link-button").text()).toBe("去配置");
    expect(wrapper.find(".focus-strategy-option").exists()).toBe(false);
  });

  it("AppsFolder 预设目标同步聚焦与翻页记录", async () => {
    const target = "shell:AppsFolder\\Chrome";
    vi.mocked(resolvePresetTarget).mockImplementation(async (value) =>
      value === target ? "chrome" : null,
    );
    vi.mocked(listPresetApps).mockResolvedValueOnce([
      {
        id: "chrome",
        name: "Chrome 浏览器",
        installed: true,
        path: "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
      },
    ]);
    getButtonMappingsSpy.mockResolvedValue({
      enabled: true,
      actions: {
        home: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [{ name: "Google Chrome", path: target }],
      focusProfiles: { chrome: { strategy: "auto_composer" } },
      scrollRegions: {
        chrome: {
          controlType: "Document",
          normalizedRect: { x: 0, y: 0.1, width: 1, height: 0.8 },
        },
      },
    });
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        {
          ...baseDefinition,
          steps: [{ stepId: "step.01", action: "focus_input", parameters: { target } }],
        },
      ],
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    await wrapper
      .findAll(".step-edit-item")
      .find((item) => item.text().includes("聚焦学习过的输入框"))!
      .trigger("click");
    await flushPromises();

    const summary = wrapper.find(".focus-profile-summary");
    expect(summary.text()).toContain("聚焦：自动选择输入框");
    expect(summary.text()).toContain("翻页：已学习");
    expect(summary.find(".link-button").text()).toBe("去配置");
  });

  it("按键页没有打开应用动作时，聚焦步骤仍列出预设并展开空目标组", async () => {
    getButtonMappingsSpy.mockResolvedValue({ enabled: true, actions: {} });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    await wrapper
      .findAll(".step-edit-item")
      .find((item) => item.text().includes("聚焦学习过的输入框"))!
      .trigger("click");
    await flushPromises();

    const body = wrapper.find(".step-card-body");
    const appChips = body.findAll(".app-library .chip").map((chip) => chip.text());
    expect(appChips).toContain("打开微信");
    expect(appChips).toContain("打开 QQ");
    expect(appChips).toContain("打开自定义 APP");
    expect(appChips).not.toContain("添加应用");
    expect(body.text()).not.toContain("按键页还没有「打开应用」动作");
    const summary = body.find(".focus-profile-summary");
    expect(summary.exists()).toBe(true);
    expect(summary.text()).toContain("自动选择输入框");

    await body
      .findAll("button")
      .find((button) => button.text() === "打开自定义 APP")!
      .trigger("click");
    await flushPromises();
    expect(body.find(".custom-app-group .target-app-title").text()).toBe("目标 APP");
    expect(body.find(".custom-app-group").text()).toContain("添加应用");
  });

  it("聚焦步骤只要求选择目标 App，未配置聚焦方式也能继续", async () => {
    const target = "C:\\Apps\\Plain.exe";
    getButtonMappingsSpy.mockResolvedValue({
      enabled: true,
      actions: {},
      applications: [{ name: "Plain", path: target }],
      focusProfiles: {},
    });
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        {
          ...baseDefinition,
          steps: [{ stepId: "step.01", action: "focus_input", parameters: { target } }],
        },
      ],
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    await wrapper
      .findAll(".step-edit-item")
      .find((item) => item.text().includes("聚焦学习过的输入框"))!
      .trigger("click");
    await flushPromises();

    const body = wrapper.find(".step-card-body");
    expect(body.find(".focus-profile-summary").text()).toContain("只打开 APP");
    expect(wrapper.text()).not.toContain("还没设置完");
    const next = findButton(wrapper, "下一步");
    expect(next.attributes("disabled")).toBeUndefined();
    await next.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("测试与保存");
  });

  it("聚焦步骤显示自定义 App 已记录的输入框方式", async () => {
    const target = "C:\\Apps\\Custom.exe";
    getButtonMappingsSpy.mockResolvedValue({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [{ name: "Custom", path: target }],
      focusProfiles: {
        [target]: {
          strategy: "recorded_element",
          recorded: { controlType: "Edit", automationId: "editor", className: "RichEdit" },
        },
      },
    });
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [
        {
          ...baseDefinition,
          steps: [{ stepId: "step.01", action: "focus_input", parameters: { target } }],
        },
      ],
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    await wrapper
      .findAll(".step-edit-item")
      .find((item) => item.text().includes("聚焦学习过的输入框"))!
      .trigger("click");
    await flushPromises();
    const body = wrapper.find(".step-card-body");
    expect(body.find(".focus-profile-summary").text()).toContain("打开后自动聚焦");
    expect(body.find(".focus-strategy-option").exists()).toBe(false);
  });

  it("保存失败显示错误状态且不关闭编辑器", async () => {
    saveMacroSpy.mockRejectedValue(new Error("immutable_version_conflict"));
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "测试与保存").trigger("click");
    await flushPromises();
    await findButton(wrapper, "保存修改").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("保存失败");
    expect(wrapper.find(".wizard").exists()).toBe(true);
  });

  it("导入取消时不改变现有列表", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "导入").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("已取消导入");
    expect(wrapper.findAll(".macro-item")).toHaveLength(1);
  });

  it("切到其他页面再回来保留编辑进度（草稿跨挂载恢复）", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await wrapper.get('.basic-body input[type="text"]').setValue("未保存的名字");
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    expect(wrapper.find(".steps-body").exists()).toBe(true);

    // 模拟切页：组件卸载后重新挂载。
    wrapper.unmount();
    const restored = await mountPage();
    expect(restored.find(".wizard").exists()).toBe(true);
    expect(restored.find(".steps-body").exists()).toBe(true);
    expect(restored.text()).toContain("未保存的名字");
  });

  it("右侧显示当前动作的使用位置（按键与嵌套引用）", async () => {
    macroReferencesSpy.mockResolvedValue({
      buttons: [{ button: "ok", trigger: "single" }],
      nestedIn: ["父动作"],
    });
    const wrapper = await mountPage();
    await flushPromises();
    expect(wrapper.text()).toContain("使用位置");
    expect(wrapper.text()).toContain("按键：确定 · 单击");
    expect(wrapper.text()).toContain("嵌套于：父动作");
  });

  it("步骤未配置完整时「下一步」禁用并说明原因", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    await findButton(wrapper, "单键或快捷键").trigger("click");
    await flushPromises();
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    expect(wrapper.find(".steps-body").exists()).toBe(true);
    const next = findButton(wrapper, "下一步");
    expect(next.attributes("disabled")).toBeDefined();
    expect(wrapper.text()).toContain("第 1 步还没设置完：还没有选择或录入按键");
    expect(wrapper.find(".steps-body").exists()).toBe(true);
  });

  it("「执行已有组合动作」用 chip 选择，不再使用下拉框", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    await findButton(wrapper, "执行已有组合动作").trigger("click");
    await flushPromises();
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    expect(wrapper.find(".step-card-body select").exists()).toBe(false);
    const chip = wrapper.findAll(".step-card-body .chip").find((item) => item.text() === "打开记事本并聚焦");
    expect(chip).toBeTruthy();
    await chip!.trigger("click");
    await flushPromises();
    expect(wrapper.find(".step-card-body .chip.selected").text()).toBe("打开记事本并聚焦");
  });

  it("「添加应用」在组合动作页打开应用选择弹窗", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const add = wrapper.findAll("button").find((item) => item.text() === "添加应用")!;
    await add.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("选择应用");
  });

  it("单键或快捷键列出已保存与常用的快捷键，点选即写入", async () => {
    getButtonMappingsSpy.mockResolvedValue({
      enabled: true,
      actions: {},
      focusProfiles: {
        notepad: { strategy: "app_shortcut", shortcut: { keys: ["control", "k"] } },
      },
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    await findButton(wrapper, "单键或快捷键").trigger("click");
    await flushPromises();
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("已保存的快捷键");
    expect(wrapper.text()).toContain("记事本 · Ctrl + K");
    const copy = wrapper
      .findAll(".chip.preset-chip")
      .find((chip) => chip.find(".preset-chip-label").text() === "复制")!;
    expect(copy.find(".preset-chip-hint").text()).toBe("Ctrl + C");
    expect(copy.attributes("title")).toBe("复制");
    expect(copy.attributes("aria-label")).toBe("复制 · Ctrl + C");
    await copy.trigger("click");
    await flushPromises();
    expect(wrapper.get('[data-testid="chord-display"]').text()).toContain("Ctrl + C");
  });

  it("「添加应用」的文件兜底写入共享自定义应用列表并选中", async () => {
    pickCustomAppSpy.mockResolvedValue({ name: "自定义App", path: "C:\\Apps\\Custom.exe" });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    const add = wrapper.findAll("button").find((item) => item.text() === "添加应用")!;
    await add.trigger("click");
    await flushPromises();
    await wrapper.get(".registered-apps-dialog .picker-program-pick").trigger("click");
    await flushPromises();
    await wrapper.get(".registered-apps-dialog .primary-button").trigger("click");
    await flushPromises();
    const saved = saveButtonMappingsSpy.mock.calls.at(-1)?.[0] as {
      applications?: Array<{ name: string; path: string }>;
    };
    expect(saved.applications).toEqual([{ name: "自定义App", path: "C:\\Apps\\Custom.exe" }]);
    expect(wrapper.find(".chip.selected").text()).toBe("自定义App");
  });
});

describe("组合动作页 · 循环执行", () => {
  it("向导第 3 步「循环执行」默认关闭执行 1 遍；开启后默认 2 遍，可增减且下限为 2", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    // 四步向导：循环执行位于编排步骤与测试与保存之间。
    const indicator = wrapper.find(".steps-indicator");
    expect(indicator.findAll(".step-pill").map((pill) => pill.text())).toEqual([
      "1基本设置",
      "2编排步骤",
      "3循环执行",
      "4测试与保存",
    ]);
    await findButton(wrapper, "循环执行").trigger("click");
    await flushPromises();
    expect(wrapper.find(".loop-body").exists()).toBe(true);
    expect(wrapper.text()).toContain("当前：执行 1 遍。这是默认设置。");
    expect(wrapper.find('[data-testid="loop-count"]').exists()).toBe(false);

    await wrapper.get('[data-testid="loop-toggle"]').setValue(true);
    await flushPromises();
    expect(wrapper.get('[data-testid="loop-count"]').text()).toBe("2");
    expect(wrapper.text()).toContain("全部 2 个步骤将按顺序重复执行 2 遍。");
    expect(wrapper.get('[data-testid="loop-decrease"]').attributes("disabled")).toBeDefined();

    await wrapper.get('[data-testid="loop-increase"]').trigger("click");
    expect(wrapper.get('[data-testid="loop-count"]').text()).toBe("3");
    expect(wrapper.text()).toContain("全部 2 个步骤将按顺序重复执行 3 遍。");
    await wrapper.get('[data-testid="loop-decrease"]').trigger("click");
    await wrapper.get('[data-testid="loop-decrease"]').trigger("click");
    expect(wrapper.get('[data-testid="loop-count"]').text()).toBe("2");

    await wrapper.get('[data-testid="loop-toggle"]').setValue(false);
    await flushPromises();
    expect(wrapper.text()).toContain("当前：执行 1 遍。这是默认设置。");
    wrapper.unmount();
  });

  it("开启循环保存时写入 repeatCount，关闭循环保存不写入该字段", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "循环执行").trigger("click");
    await flushPromises();
    await wrapper.get('[data-testid="loop-toggle"]').setValue(true);
    await wrapper.get('[data-testid="loop-increase"]').trigger("click");
    expect(wrapper.get('[data-testid="loop-count"]').text()).toBe("3");
    await findButton(wrapper, "测试与保存").trigger("click");
    await flushPromises();
    // 测试与保存页显示循环摘要。
    const summary = wrapper.get('[data-testid="loop-summary"]');
    expect(summary.text()).toContain("已开启");
    expect(summary.text()).toContain("重复 3 遍");
    await findButton(wrapper, "保存修改").trigger("click");
    await flushPromises();
    const saved = saveMacroSpy.mock.calls[0][0] as MacroDefinition;
    expect(saved.repeatCount).toBe(3);
    wrapper.unmount();
  });

  it("关闭循环（默认）保存时不带 repeatCount 字段", async () => {
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "测试与保存").trigger("click");
    await flushPromises();
    const summary = wrapper.get('[data-testid="loop-summary"]');
    expect(summary.text()).toContain("未开启");
    expect(summary.text()).toContain("执行 1 遍");
    await findButton(wrapper, "保存修改").trigger("click");
    await flushPromises();
    const saved = saveMacroSpy.mock.calls[0][0] as MacroDefinition;
    expect(saved.repeatCount).toBeUndefined();
    wrapper.unmount();
  });

  it("动作详情在「使用位置」上方显示只读循环配置；复制保留循环次数", async () => {
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [{ ...baseDefinition, repeatCount: 3 }],
    });
    const wrapper = await mountPage();
    const summary = wrapper.get('[data-testid="loop-summary"]');
    expect(summary.text()).toContain("循环执行");
    expect(summary.text()).toContain("已开启");
    expect(summary.text()).toContain("重复 3 遍");
    // 位于「使用位置」上方（DOM 顺序）。
    const detail = wrapper.find(".detail-pane").element as HTMLElement;
    const summaryEl = summary.element as HTMLElement;
    const referencesEl = detail.querySelector(".references") as HTMLElement;
    expect(
      summaryEl.compareDocumentPosition(referencesEl) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    await findButton(wrapper, "复制").trigger("click");
    await flushPromises();
    const copied = saveMacroSpy.mock.calls.at(-1)?.[0] as MacroDefinition;
    expect(copied.repeatCount).toBe(3);
    wrapper.unmount();
  });
});

describe("组合动作页 · 测试反馈", () => {
  function reportWith(overrides: Partial<{
    macroId: string;
    result: string;
    steps: Array<{
      index: number;
      stepId: string;
      action: string;
      outcome: string;
      elapsedMs: number;
      iteration: number;
    }>;
  }> = {}) {
    return {
      macroId: "macro.aaaaaaa1",
      result: "completed",
      elapsedMs: 50,
      steps: [
        {
          index: 0,
          stepId: "step.01",
          action: "open_application",
          outcome: "done",
          elapsedMs: 10,
          iteration: 1,
        },
        {
          index: 1,
          stepId: "step.02",
          action: "focus_input",
          outcome: "unknown",
          elapsedMs: 20,
          iteration: 1,
        },
      ],
      ...overrides,
    };
  }

  it("动作详情测试：运行中按钮显示测试中并出现取消；完成后显示步骤结果与最近测试时间", async () => {
    getMacroRunStatusSpy.mockResolvedValue({ running: false, report: reportWith() });
    const wrapper = await mountPage();
    vi.useFakeTimers();
    await findButton(wrapper, "测试动作").trigger("click");
    await flushPromises();
    expect(testMacroSpy).toHaveBeenCalledWith("macro.aaaaaaa1");

    const testing = wrapper.get('[data-testid="detail-test-button"]');
    expect(testing.attributes("disabled")).toBeDefined();
    expect(testing.text()).toContain("测试中…");
    expect(wrapper.findAll("button").some((button) => button.text() === "取消")).toBe(true);
    // 首次测试无旧结果：不显示空结果行。
    expect(wrapper.find('[data-testid="saved-test-meta"]').exists()).toBe(false);

    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();
    expect(wrapper.get('[data-testid="saved-test-meta"]').text()).toMatch(
      /^最近测试 \d{2}:\d{2}:\d{2}$/,
    );
    expect(wrapper.findAll(".step-item .step-outcome").map((item) => item.text())).toEqual([
      "步骤已完成",
      "请求已发送，请在目标 App 确认结果",
    ]);
    expect(wrapper.get('[data-testid="detail-test-button"]').text()).toContain("测试动作");
    expect(wrapper.get('[data-testid="detail-test-button"]').attributes("disabled")).toBeUndefined();
    wrapper.unmount();
  });

  it("重复测试保持旧结果不闪烁：运行中显示「更新中…」，完成后原地更新", async () => {
    getMacroRunStatusSpy.mockResolvedValue({ running: false, report: reportWith() });
    const wrapper = await mountPage();
    vi.useFakeTimers();
    await findButton(wrapper, "测试动作").trigger("click");
    await flushPromises();
    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();
    const firstMeta = wrapper.get('[data-testid="saved-test-meta"]').text();
    expect(firstMeta).toMatch(/^最近测试 \d{2}:\d{2}:\d{2}$/);
    // 推进 1 秒多，确保两次完成时间的「最近测试 HH:mm:ss」可见变化。
    await vi.advanceTimersByTimeAsync(1100);

    // 第二次测试：运行中保留旧结果与旧步骤状态。
    getMacroRunStatusSpy.mockResolvedValue({ running: true, report: null });
    await findButton(wrapper, "测试动作").trigger("click");
    await flushPromises();
    expect(wrapper.get('[data-testid="saved-test-meta"]').text()).toBe("更新中…");
    expect(wrapper.findAll(".step-item .step-outcome")).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(400);
    expect(wrapper.get('[data-testid="saved-test-meta"]').text()).toBe("更新中…");

    // 新结果落地：原地替换。
    getMacroRunStatusSpy.mockResolvedValue({
      running: false,
      report: reportWith({
        result: "step_failed",
        steps: [
          {
            index: 0,
            stepId: "step.01",
            action: "open_application",
            outcome: "done",
            elapsedMs: 10,
            iteration: 1,
          },
          {
            index: 1,
            stepId: "step.02",
            action: "focus_input",
            outcome: "failed",
            elapsedMs: 20,
            iteration: 1,
          },
        ],
      }),
    });
    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();
    expect(wrapper.get('[data-testid="saved-test-meta"]').text()).toMatch(
      /^最近测试 \d{2}:\d{2}:\d{2}$/,
    );
    expect(wrapper.get('[data-testid="saved-test-meta"]').text()).not.toBe(firstMeta);
    expect(wrapper.findAll(".step-item .step-outcome").map((item) => item.text())).toEqual([
      "步骤已完成",
      "执行失败，后续步骤已停止",
    ]);
    wrapper.unmount();
  });

  it("测试与保存页：测试动作显示测试中与取消，循环多遍取最后一遍记录", async () => {
    testMacroDefinitionSpy.mockResolvedValue("test.00000000000000000000000000000001");
    getMacroRunStatusSpy.mockResolvedValue({
      running: false,
      report: reportWith({
        macroId: "test.00000000000000000000000000000001",
        steps: [
          {
            index: 0,
            stepId: "step.01",
            action: "open_application",
            outcome: "done",
            elapsedMs: 10,
            iteration: 1,
          },
          {
            index: 1,
            stepId: "step.02",
            action: "focus_input",
            outcome: "unknown",
            elapsedMs: 20,
            iteration: 1,
          },
          {
            index: 0,
            stepId: "step.01",
            action: "open_application",
            outcome: "done",
            elapsedMs: 10,
            iteration: 2,
          },
          {
            index: 1,
            stepId: "step.02",
            action: "focus_input",
            outcome: "done",
            elapsedMs: 20,
            iteration: 2,
          },
        ],
      }),
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "测试与保存").trigger("click");
    await flushPromises();
    vi.useFakeTimers();

    const testButton = wrapper.get('[data-testid="draft-test-button"]');
    await testButton.trigger("click");
    await flushPromises();
    expect(testButton.attributes("disabled")).toBeDefined();
    expect(testButton.text()).toContain("测试中…");
    expect(wrapper.findAll("button").some((button) => button.text() === "取消")).toBe(true);

    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();
    expect(wrapper.get('[data-testid="draft-test-meta"]').text()).toMatch(
      /^最近测试 \d{2}:\d{2}:\d{2}$/,
    );
    // 同一步骤两遍：取最后一遍（第 2 遍 done），不显示第 1 遍的 unknown。
    expect(wrapper.findAll(".review-body .step-item .step-outcome").map((item) => item.text())).toEqual([
      "步骤已完成",
      "步骤已完成",
    ]);
    wrapper.unmount();
  });

  it("单步测试显示测试中、结果与最近测试；修改草稿后旧结果隐藏", async () => {
    testMacroStepSpy.mockResolvedValue("test.00000000000000000000000000000002");
    getMacroRunStatusSpy.mockResolvedValue({
      running: false,
      report: reportWith({
        macroId: "test.00000000000000000000000000000002",
        steps: [
          {
            index: 0,
            stepId: "step.01",
            action: "open_application",
            outcome: "done",
            elapsedMs: 10,
            iteration: 1,
          },
        ],
      }),
    });
    const wrapper = await mountPage();
    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "编排步骤").trigger("click");
    await flushPromises();
    vi.useFakeTimers();

    const stepButton = wrapper.get('[data-testid="step-test-button"]');
    await stepButton.trigger("click");
    await flushPromises();
    expect(testMacroStepSpy).toHaveBeenCalledWith(expect.anything(), "step.01");
    expect(stepButton.attributes("disabled")).toBeDefined();
    expect(stepButton.text()).toContain("测试中…");
    expect(wrapper.findAll("button").some((button) => button.text() === "取消")).toBe(true);
    expect(wrapper.find('[data-testid="step-test-row"]').exists()).toBe(false);

    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();
    const row = wrapper.get('[data-testid="step-test-row"]');
    expect(row.text()).toContain("步骤已完成");
    expect(row.text()).toMatch(/最近测试 \d{2}:\d{2}:\d{2}/);

    // 修改草稿后旧的单步测试结果失效隐藏。
    const otherApp = wrapper
      .findAll(".step-card-body .chip")
      .find((chip) => chip.text() === "微信")!;
    await otherApp.trigger("click");
    await flushPromises();
    expect(wrapper.find('[data-testid="step-test-row"]').exists()).toBe(false);
    wrapper.unmount();
  });
});

describe("组合动作页 · 本机脚本步骤", () => {
  const scriptDefinition: MacroDefinition = {
    schemaVersion: "0.1",
    macroId: "macro.script01",
    version: "1.0.0",
    name: "运行脚本",
    steps: [
      {
        stepId: "step.script1",
        action: "run_powershell_script",
        parameters: {
          scriptInterpreter: "powershell",
          scriptSource: "Write-Output 'hello'",
        },
      },
    ],
  };

  type TestStep = MacroDefinition["steps"][number];

  function scriptAuthKey(step: TestStep): string {
    return [
      step.stepId,
      step.action,
      step.parameters.scriptInterpreter ?? "",
      step.parameters.scriptSource ?? "",
    ].join("|");
  }

  /** 复刻后端授权语义：启用开关 + 精确内容指纹（源码/解释器/步骤任一变化即失效）。 */
  function installScriptAuthMock(options: { enabled?: boolean; approved?: string[] } = {}) {
    const state = {
      enabled: options.enabled ?? false,
      approved: new Set<string>(options.approved ?? []),
    };
    getScriptAuthorizationSnapshotSpy.mockImplementation(
      async (definition: MacroDefinition | null) => {
        const steps = (definition?.steps ?? [])
          .filter(
            (step) =>
              step.action === "run_powershell_script" || step.action === "run_batch_script",
          )
          .map((step) => ({
            stepId: step.stepId,
            requiresAuthorization: Boolean(step.parameters.scriptSource),
            authorized: state.enabled && state.approved.has(scriptAuthKey(step)),
          }));
        return { enabled: state.enabled, steps };
      },
    );
    setScriptsEnabledSpy.mockImplementation(async (enabled: boolean) => {
      state.enabled = enabled;
    });
    authorizeScriptStepSpy.mockImplementation(
      async (definition: MacroDefinition, stepId: string) => {
        const step = definition.steps.find((item) => item.stepId === stepId);
        if (step) state.approved.add(scriptAuthKey(step));
      },
    );
    return state;
  }

  it("「启用本机脚本」默认关闭：脚本步骤入口禁用，开启后可添加", async () => {
    installScriptAuthMock({ enabled: false });
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    const toggle = wrapper.get('[data-testid="scripts-enabled-toggle"]');
    expect((toggle.element as HTMLInputElement).checked).toBe(false);
    const scriptButton = wrapper
      .findAll(".script-gate .action-card")
      .find((item) => item.text().includes("PowerShell 脚本"))!;
    expect(scriptButton.attributes("disabled")).toBeDefined();

    await toggle.setValue(true);
    await flushPromises();
    expect(setScriptsEnabledSpy).toHaveBeenCalledWith(true);
    expect(
      wrapper
        .findAll(".script-gate .action-card")
        .find((item) => item.text().includes("PowerShell 脚本"))!
        .attributes("disabled"),
    ).toBeUndefined();
    wrapper.unmount();
  });

  it("脚本编辑器：未填内容不能下一步；填写后可授权并回显已授权；改源码后需重新授权", async () => {
    installScriptAuthMock({ enabled: true });
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    await findButton(wrapper, "PowerShell 脚本").trigger("click");
    await flushPromises();
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    expect(wrapper.find(".steps-body").exists()).toBe(true);
    expect(wrapper.text()).toContain("第 1 步还没设置完：请先填写脚本内容");
    expect(findButton(wrapper, "下一步").attributes("disabled")).toBeDefined();

    const textarea = wrapper.get('[data-testid="script-source-input"]');
    expect(wrapper.get('[data-testid="script-authorize"]').attributes("disabled")).toBeDefined();
    expect(wrapper.get('[data-testid="step-test-button"]').attributes("disabled")).toBeDefined();

    await textarea.setValue("Write-Output 'hello'");
    await flushPromises();
    const authorize = wrapper.get('[data-testid="script-authorize"]');
    expect(authorize.attributes("disabled")).toBeUndefined();
    expect(wrapper.find('[data-testid="script-guide-editor"]').exists()).toBe(true);
    await authorize.trigger("click");
    await flushPromises();
    expect(authorizeScriptStepSpy).toHaveBeenCalledTimes(1);
    expect(wrapper.get('[data-testid="script-authorized"]').text()).toContain("已授权当前内容");
    expect(wrapper.find('[data-testid="script-guide-editor"]').exists()).toBe(false);
    expect(
      wrapper.get('[data-testid="step-test-button"]').attributes("disabled"),
    ).toBeUndefined();

    // 修改源码：授权失效，指引重新出现。
    await textarea.setValue("Write-Output 'changed'");
    await flushPromises();
    expect(wrapper.find('[data-testid="script-authorized"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="script-guide-editor"]').exists()).toBe(true);
    expect(
      wrapper.get('[data-testid="step-test-button"]').attributes("disabled"),
    ).toBeDefined();
    wrapper.unmount();
  });

  it("「读取脚本文件」把文件内容写入脚本编辑器", async () => {
    installScriptAuthMock({ enabled: true });
    pickScriptFileSpy.mockResolvedValue({ name: "demo.ps1", source: "Write-Output 'file'" });
    const wrapper = await mountPage();
    await findButton(wrapper, "新建").trigger("click");
    await flushPromises();
    await findButton(wrapper, "PowerShell 脚本").trigger("click");
    await flushPromises();
    await findButton(wrapper, "下一步").trigger("click");
    await flushPromises();
    await wrapper.get('[data-testid="script-read-file"]').trigger("click");
    await flushPromises();
    expect((wrapper.get('[data-testid="script-source-input"]').element as HTMLTextAreaElement).value).toBe(
      "Write-Output 'file'",
    );
    wrapper.unmount();
  });

  it("未授权脚本步骤在动作详情与「测试与保存」显示授权指引（含三步说明）", async () => {
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [scriptDefinition],
    });
    installScriptAuthMock({ enabled: true });
    const wrapper = await mountPage();
    const detailGuide = wrapper.get('[data-testid="script-guide-detail"]');
    expect(detailGuide.text()).toContain("测试前需先授权脚本");
    expect(detailGuide.text()).toContain("1. 点「编辑」，选中脚本步骤。");
    expect(detailGuide.text()).toContain("2. 确认「启用本机脚本」已开启，点「授权此脚本」。");
    expect(detailGuide.text()).toContain("3. 确认出现「已授权当前内容」，保存后点「测试动作」。");

    await findButton(wrapper, "编辑").trigger("click");
    await flushPromises();
    await findButton(wrapper, "测试与保存").trigger("click");
    await flushPromises();
    const reviewGuide = wrapper.get('[data-testid="script-guide-review"]');
    expect(reviewGuide.text()).toContain("1. 点「上一步」，选中脚本步骤。");
    expect(reviewGuide.text()).toContain("3. 确认出现「已授权当前内容」，再点「测试动作」。");
    wrapper.unmount();
  });

  it("已授权脚本步骤不再显示授权指引", async () => {
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [scriptDefinition],
    });
    installScriptAuthMock({
      enabled: true,
      approved: [scriptAuthKey(scriptDefinition.steps[0])],
    });
    const wrapper = await mountPage();
    await flushPromises();
    expect(wrapper.find('[data-testid="script-guide-detail"]').exists()).toBe(false);
    wrapper.unmount();
  });

  function scriptReport(
    overrides: Partial<{
      result: string;
      detail: string;
      steps: Array<Record<string, unknown>>;
    }> = {},
  ) {
    return {
      macroId: "macro.script01",
      result: "completed",
      elapsedMs: 40,
      ...overrides,
      steps: overrides.steps ?? [
        {
          index: 0,
          stepId: "step.script1",
          action: "run_powershell_script",
          outcome: "done",
          elapsedMs: 30,
          iteration: 1,
          scriptResult: { exitCode: 0, output: "hello\nworld\n", outputTruncated: false },
        },
      ],
    };
  }

  it("脚本结果折叠行：折叠摘要、展开输出、重复测试保持展开并原地更新", async () => {
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [scriptDefinition],
    });
    installScriptAuthMock({
      enabled: true,
      approved: [scriptAuthKey(scriptDefinition.steps[0])],
    });
    getMacroRunStatusSpy.mockResolvedValue({ running: false, report: scriptReport() });
    const wrapper = await mountPage();
    await flushPromises();
    vi.useFakeTimers();
    await findButton(wrapper, "测试动作").trigger("click");
    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();

    const disclosure = wrapper.get('[data-testid="script-disclosure"]');
    expect(disclosure.text()).toContain("PowerShell 脚本结果 · 成功 · 退出码 0 · 输出 2 行");
    expect(wrapper.find('[data-testid="script-output"]').exists()).toBe(false);
    await disclosure.get(".script-disclosure-head").trigger("click");
    expect(wrapper.get('[data-testid="script-output"]').text()).toContain("hello");
    expect(wrapper.get('[data-testid="script-output"]').text()).toContain("world");

    // 重复测试：结果行保持展开并原地更新。
    getMacroRunStatusSpy.mockResolvedValue({
      running: false,
      report: scriptReport({
        steps: [
          {
            index: 0,
            stepId: "step.script1",
            action: "run_powershell_script",
            outcome: "done",
            elapsedMs: 20,
            iteration: 1,
            scriptResult: { exitCode: 0, output: "second line\n", outputTruncated: false },
          },
        ],
      }),
    });
    await findButton(wrapper, "测试动作").trigger("click");
    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();
    expect(wrapper.get('[data-testid="script-disclosure"]').text()).toContain("输出 1 行");
    expect(wrapper.get('[data-testid="script-output"]').text()).toContain("second line");
    wrapper.unmount();
  });

  it("脚本多遍循环逐遍展示；截断提示可见", async () => {
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [scriptDefinition],
    });
    installScriptAuthMock({
      enabled: true,
      approved: [scriptAuthKey(scriptDefinition.steps[0])],
    });
    getMacroRunStatusSpy.mockResolvedValue({
      running: false,
      report: scriptReport({
        result: "step_failed",
        detail: "script_exit_nonzero",
        steps: [
          {
            index: 0,
            stepId: "step.script1",
            action: "run_powershell_script",
            outcome: "done",
            elapsedMs: 25,
            iteration: 1,
            scriptResult: { exitCode: 0, output: "first\n", outputTruncated: false },
          },
          {
            index: 0,
            stepId: "step.script1",
            action: "run_powershell_script",
            outcome: "failed",
            elapsedMs: 15,
            iteration: 2,
            scriptResult: { exitCode: 7, output: "bad\n", outputTruncated: true },
          },
        ],
      }),
    });
    const wrapper = await mountPage();
    await flushPromises();
    vi.useFakeTimers();
    await findButton(wrapper, "测试动作").trigger("click");
    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();

    const summary = wrapper.get('[data-testid="script-disclosure"]').text();
    expect(summary).toContain("第 2 遍失败");
    expect(summary).toContain("退出码 7");
    expect(summary).toContain("输出 2 行");
    // 中文状态栏显示原因码文案（不显示脚本退出码非 0 的机器标识）。
    expect(wrapper.find(".macros-inline-status").text()).toContain("脚本退出码非 0");
    await wrapper.get(".script-disclosure-head").trigger("click");
    expect(wrapper.get(".script-disclosure-body").text()).toContain("第 1 遍 · 退出码 0");
    expect(wrapper.get(".script-disclosure-body").text()).toContain("第 2 遍 · 退出码 7");
    expect(wrapper.get(".script-disclosure-body").text()).toContain("输出已截断，仅显示前 64 KB");
    wrapper.unmount();
  });

  it("脚本未授权与超时：不显示空结果行并给出对应状态文案", async () => {
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [scriptDefinition],
    });
    installScriptAuthMock({ enabled: true });
    getMacroRunStatusSpy.mockResolvedValue({
      running: false,
      report: scriptReport({
        result: "permission_denied",
        detail: "script_not_authorized",
        steps: [
          {
            index: 0,
            stepId: "step.script1",
            action: "run_powershell_script",
            outcome: "permission_denied",
            elapsedMs: 5,
            iteration: 1,
          },
        ],
      }),
    });
    const wrapper = await mountPage();
    await flushPromises();
    vi.useFakeTimers();
    await findButton(wrapper, "测试动作").trigger("click");
    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();
    expect(wrapper.find('[data-testid="script-disclosure"]').exists()).toBe(false);
    expect(wrapper.find(".macros-inline-status").text()).toContain("脚本未授权");
    expect(wrapper.findAll(".detail-pane .step-item .step-outcome").map((item) => item.text())).toEqual([
      "权限未授权",
    ]);
    wrapper.unmount();
  });

  it("脚本超时显示已超时摘要与「脚本执行超时」状态", async () => {
    getCombinedActionsSpy.mockResolvedValue({
      formatVersion: 1,
      definitions: [scriptDefinition],
    });
    installScriptAuthMock({
      enabled: true,
      approved: [scriptAuthKey(scriptDefinition.steps[0])],
    });
    getMacroRunStatusSpy.mockResolvedValue({
      running: false,
      report: scriptReport({
        result: "timed_out",
        detail: "script_timed_out",
        steps: [
          {
            index: 0,
            stepId: "step.script1",
            action: "run_powershell_script",
            outcome: "failed",
            elapsedMs: 60000,
            iteration: 1,
          },
        ],
      }),
    });
    const wrapper = await mountPage();
    await flushPromises();
    vi.useFakeTimers();
    await findButton(wrapper, "测试动作").trigger("click");
    await vi.advanceTimersByTimeAsync(400);
    await flushPromises();
    expect(wrapper.get('[data-testid="script-disclosure"]').text()).toContain("已超时");
    expect(wrapper.find(".macros-inline-status").text()).toContain("脚本执行超时");
    await wrapper.get(".script-disclosure-head").trigger("click");
    expect(wrapper.get(".script-disclosure-body").text()).toContain("无输出");
    wrapper.unmount();
  });
});
