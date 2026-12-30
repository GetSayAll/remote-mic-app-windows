export const HORIZONTAL_SCROLL_KEY_STEP = 160;

/** 让横向容器内的某一项尽量居中（选中卡片可见，对齐 Mac revealSelectedRemoteCard）。 */
export function centeredScrollLeft(
  containerWidth: number,
  scrollWidth: number,
  itemLeft: number,
  itemWidth: number,
): number {
  if (containerWidth <= 0) return 0;
  const max = Math.max(0, scrollWidth - containerWidth);
  return Math.min(max, Math.max(0, itemLeft - (containerWidth - itemWidth) / 2));
}

export function scrollHorizontallyByWheel(el: HTMLElement | null, event: WheelEvent): boolean {
  if (!el || el.scrollWidth <= el.clientWidth) return false;
  const delta =
    Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? event.deltaY : event.deltaX;
  if (delta === 0) return false;
  const before = el.scrollLeft;
  el.scrollLeft += delta;
  if (el.scrollLeft === before) return false;
  event.preventDefault();
  return true;
}

export function scrollHorizontallyByKey(el: HTMLElement | null, event: KeyboardEvent): boolean {
  if (!el || el.scrollWidth <= el.clientWidth) return false;
  const delta =
    event.key === "ArrowLeft"
      ? -HORIZONTAL_SCROLL_KEY_STEP
      : event.key === "ArrowRight"
        ? HORIZONTAL_SCROLL_KEY_STEP
        : 0;
  if (delta === 0) return false;
  const before = el.scrollLeft;
  el.scrollLeft += delta;
  if (el.scrollLeft === before) return false;
  event.preventDefault();
  return true;
}

const DRAG_THRESHOLD = 4;

export interface HorizontalDragController {
  start(event: PointerEvent): void;
  move(event: PointerEvent): void;
  end(event: PointerEvent): void;
  clickCapture(event: MouseEvent): void;
}

export function createHorizontalDragController(): HorizontalDragController {
  let drag: {
    pointerId: number;
    startX: number;
    startScrollLeft: number;
    moved: boolean;
  } | null = null;
  let suppressClick = false;
  let suppressClickTimer: number | undefined;

  function clearSuppressClick(): void {
    suppressClick = false;
    if (suppressClickTimer !== undefined) {
      window.clearTimeout(suppressClickTimer);
      suppressClickTimer = undefined;
    }
  }

  return {
    start(event: PointerEvent): void {
      const el = event.currentTarget as HTMLElement | null;
      if (!el || el.scrollWidth <= el.clientWidth) return;
      if (event.pointerType === "mouse" && event.button !== 0) return;
      drag = {
        pointerId: event.pointerId,
        startX: event.clientX,
        startScrollLeft: el.scrollLeft,
        moved: false,
      };
      suppressClick = false;
    },
    move(event: PointerEvent): void {
      const state = drag;
      if (!state) return;
      const el = event.currentTarget as HTMLElement | null;
      if (!el) return;
      const deltaX = event.clientX - state.startX;
      if (!state.moved) {
        if (Math.abs(deltaX) < DRAG_THRESHOLD) return;
        state.moved = true;
        el.classList.add("is-dragging");
        // 越过阈值确认在拖动后才捕获指针，避免普通点击被重定向到容器而选不中条目。
        try {
          el.setPointerCapture?.(state.pointerId);
        } catch {
          // 指针已释放（例如合成事件）时忽略捕获失败，仍按元素内拖动处理。
        }
      }
      el.scrollLeft = state.startScrollLeft - deltaX;
      event.preventDefault();
    },
    end(event: PointerEvent): void {
      const state = drag;
      if (!state) return;
      drag = null;
      const el = event.currentTarget as HTMLElement | null;
      if (el) {
        el.classList.remove("is-dragging");
        if (state.moved) {
          try {
            el.releasePointerCapture?.(state.pointerId);
          } catch {
            // 指针已释放时忽略。
          }
        }
      }
      if (!state.moved) return;
      suppressClick = true;
      if (suppressClickTimer !== undefined) {
        window.clearTimeout(suppressClickTimer);
      }
      suppressClickTimer = window.setTimeout(() => {
        suppressClick = false;
        suppressClickTimer = undefined;
      }, 0);
    },
    clickCapture(event: MouseEvent): void {
      if (!suppressClick) return;
      clearSuppressClick();
      event.preventDefault();
      event.stopPropagation();
    },
  };
}
