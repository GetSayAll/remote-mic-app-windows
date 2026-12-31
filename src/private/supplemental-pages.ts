// 私有扩展页面（侧栏未读红点、私有通用设置行、诊断支持设置行与宿主状态同步）的**公开空壳**。
//
// 正式实现位于私有仓库 `sayall-private-platform/packages/windows-membership/host/frontend/`，
// 构建期由组合脚本覆盖本文件（`src/private/supplemental-pages.ts`）。未注入时：
// - `pageBadges()` 恒返回 `{}` → 侧栏不显示任何红点；
// - `syncSupplementalHostState()` 为空操作 → 不访问任何服务；
// - `generalSettingsRows()` 返回 `[]` → 设置页「通用」卡不出现私有设置行；
// - `feedbackSettingsRows()` 返回 `[]` → 「诊断与日志」卡不出现私有支持行。
//
// 公开侧不得复制私有实现补齐空缺。契约见
// `docs/architecture/private-component-boundary.md`。
import type { Component } from "vue";

/** 空壳标识：注入脚本与发布校验用它区分「公开空壳」与「私有实现」。 */
export const SUPPLEMENTAL_PAGES_MARKER = "supplemental-pages/stub";

/** 宿主状态：当前可见页面与有效语言（`zh-Hans` / `en`）。 */
export interface SupplementalHostState {
  activePage: string;
  language: "zh-Hans" | "en";
}

/**
 * 侧栏通用未读红点：`pageId` → 无障碍说明文案（已本地化）。
 * 无红点返回 `{}`；侧栏按页面 id 取用，公开构建恒为空。
 */
export function pageBadges(): Record<string, string> {
  return {};
}

/** 宿主活动页/语言变化（含首次挂载）时通知私有扩展；公开构建为空操作。 */
export function syncSupplementalHostState(_state: SupplementalHostState): void {}

/** 挂载到设置页「通用」卡内的私有设置行；公开构建没有。 */
export function generalSettingsRows(): Component[] {
  return [];
}

/** 挂载到设置页「诊断与日志」卡内「问题反馈」之上的私有支持行（对齐 Mac feedbackSettingsRows）；公开构建没有。 */
export function feedbackSettingsRows(): Component[] {
  return [];
}
