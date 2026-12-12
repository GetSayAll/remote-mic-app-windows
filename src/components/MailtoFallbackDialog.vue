<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { t } from "../lib/i18n";

/**
 * 推荐页「商务合作」的邮件兜底弹窗（Windows 专属）。
 *
 * 系统 mailto 可能被浏览器或失效的默认应用占用，直接打开会出现
 * “Chrome 打开了但什么都没发生”。这里先让用户看到邮箱和修复路径，
 * 再选择打开邮件应用或去设置。
 */
const props = defineProps<{ email: string; subject?: string | null }>();
const emit = defineEmits<{
  close: [];
  open: [];
  "open-settings": [];
}>();

const copied = ref(false);
let copiedTimer: ReturnType<typeof setTimeout> | undefined;

async function copyEmail(): Promise<void> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(props.email);
    } else {
      const textarea = document.createElement("textarea");
      textarea.value = props.email;
      textarea.setAttribute("readonly", "");
      textarea.style.position = "fixed";
      textarea.style.opacity = "0";
      document.body.appendChild(textarea);
      textarea.select();
      const ok = document.execCommand("copy");
      textarea.remove();
      if (!ok) return;
    }
    copied.value = true;
    if (copiedTimer) clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => {
      copied.value = false;
    }, 2_000);
  } catch {
    // 复制失败不打断主要动作；用户仍能看到邮箱地址。
  }
}

onBeforeUnmount(() => {
  if (copiedTimer) clearTimeout(copiedTimer);
});
</script>

<template>
  <div class="mailto-backdrop" @click.self="emit('close')">
    <section
      class="mailto-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="mailto-dialog-title"
      @keydown.esc.stop="emit('close')"
    >
      <button
        class="mailto-close"
        type="button"
        :aria-label="t('关闭')"
        @click="emit('close')"
      >
        <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <path d="M6 6l12 12M18 6L6 18" stroke="currentColor" stroke-width="2" stroke-linecap="round" />
        </svg>
      </button>

      <div class="mailto-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none">
          <rect x="3.5" y="5.5" width="17" height="13" rx="2.5" stroke="currentColor" stroke-width="1.7" />
          <path d="M4.5 7l7.5 6 7.5-6" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </div>

      <h2 id="mailto-dialog-title">{{ t("商务合作") }}</h2>
      <p class="mailto-sub">{{ t("发邮件联系 SayAll 团队，说明你的合作意向。") }}</p>

      <div class="mailto-email-row">
        <span class="mailto-email">{{ email }}</span>
        <button class="mailto-copy" type="button" @click="copyEmail">
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <rect x="8.5" y="8.5" width="11" height="11" rx="2" stroke="currentColor" stroke-width="1.7" />
            <path d="M15.5 8.5V6.8A2.3 2.3 0 0 0 13.2 4.5H6.8A2.3 2.3 0 0 0 4.5 6.8v6.4a2.3 2.3 0 0 0 2.3 2.3h1.7" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
          </svg>
          {{ copied ? t("已复制") : t("复制邮箱") }}
        </button>
      </div>

      <div class="mailto-hint">
        <strong>{{ t("如果邮件应用没有打开") }}</strong>
        <p>
          {{ t("请打开") }}<strong class="mailto-path">{{ t("设置 → 应用 → 默认应用 → Outlook") }}</strong>{{ t("，把「邮件 / MAILTO」设为 Outlook；也可以复制上面的邮箱，手动发送。") }}
        </p>
      </div>

      <div class="mailto-actions">
        <button class="primary-button mailto-open" type="button" @click="emit('open')">
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <rect x="3.5" y="5.5" width="17" height="13" rx="2.5" stroke="currentColor" stroke-width="1.7" />
            <path d="M4.5 7l7.5 6 7.5-6" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          {{ t("打开邮件应用") }}
        </button>
        <button class="secondary-button" type="button" @click="emit('open-settings')">
          {{ t("打开默认应用设置") }}
        </button>
        <button class="mailto-cancel" type="button" @click="emit('close')">
          {{ t("取消") }}
        </button>
      </div>
    </section>
  </div>
</template>

<style scoped>
.mailto-backdrop {
  position: fixed;
  inset: 0;
  z-index: 80;
  display: grid;
  place-items: center;
  padding: 24px;
  background: rgba(18, 22, 30, 0.36);
  backdrop-filter: blur(1px);
}

.mailto-dialog {
  position: relative;
  width: min(468px, calc(100vw - 48px));
  padding: 24px 26px 22px;
  border-radius: 18px;
  background: var(--card);
  box-shadow: 0 30px 90px rgba(15, 20, 30, 0.35);
}

.mailto-close {
  position: absolute;
  top: 16px;
  right: 16px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  padding: 0;
  border: 0;
  border-radius: 50%;
  color: var(--muted);
  background: color-mix(in srgb, var(--text-primary) 7%, transparent);
  cursor: pointer;
}

.mailto-close svg {
  width: 12px;
  height: 12px;
  display: block;
}

.mailto-close:hover {
  background: color-mix(in srgb, var(--text-primary) 11%, transparent);
}

.mailto-icon {
  display: grid;
  place-items: center;
  width: 48px;
  height: 48px;
  margin-bottom: 14px;
  border-radius: 14px;
  color: var(--accent-text);
  background: var(--accent-surface);
}

.mailto-icon svg {
  width: 24px;
  height: 24px;
}

.mailto-dialog h2 {
  margin: 0;
  font-size: 20px;
  letter-spacing: -0.3px;
}

.mailto-sub {
  margin: 6px 0 18px;
  color: var(--muted);
  font-size: 13px;
  line-height: 1.55;
}

.mailto-email-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 12px;
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  background: color-mix(in srgb, var(--card) 60%, var(--surface-canvas));
}

.mailto-email {
  font-size: 15px;
  font-weight: 600;
  letter-spacing: 0.1px;
}

.mailto-copy {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 30px;
  padding: 0 11px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  color: var(--text-control);
  background: var(--surface-control);
  font-size: 12.5px;
  cursor: pointer;
}

.mailto-copy svg {
  width: 14px;
  height: 14px;
}

.mailto-hint {
  margin-top: 14px;
  padding: 12px 14px;
  border-radius: 10px;
  color: var(--text-secondary);
  background: var(--accent-surface);
  font-size: 12.5px;
  line-height: 1.65;
}

.mailto-hint strong {
  display: block;
  color: var(--text-primary);
  font-size: 13px;
  margin-bottom: 3px;
}

.mailto-hint p {
  margin: 0;
}

.mailto-hint .mailto-path {
  display: inline;
  color: var(--accent-text);
}

.mailto-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-top: 20px;
}

.mailto-open {
  display: inline-flex;
  align-items: center;
  gap: 7px;
}

.mailto-open svg {
  width: 15px;
  height: 15px;
}

.mailto-cancel {
  margin-left: auto;
  padding: 0;
  border: 0;
  color: var(--muted);
  background: transparent;
  font-size: 13px;
  cursor: pointer;
}
</style>
