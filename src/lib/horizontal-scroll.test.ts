import { describe, expect, it, vi } from "vitest";
import {
  HORIZONTAL_SCROLL_KEY_STEP,
  centeredScrollLeft,
  createHorizontalDragController,
  scrollHorizontallyByKey,
  scrollHorizontallyByWheel,
} from "./horizontal-scroll";

function fakeScroller(initialScrollLeft = 0): {
  el: HTMLElement;
  getScrollLeft: () => number;
  setOverflow: (clientWidth: number, scrollWidth: number) => void;
} {
  const el = document.createElement("div");
  let scrollLeft = initialScrollLeft;
  let clientWidth = 200;
  let scrollWidth = 600;
  Object.defineProperty(el, "clientWidth", {
    configurable: true,
    get: () => clientWidth,
  });
  Object.defineProperty(el, "scrollWidth", {
    configurable: true,
    get: () => scrollWidth,
  });
  Object.defineProperty(el, "scrollLeft", {
    configurable: true,
    get: () => scrollLeft,
    set: (value: number) => {
      const max = Math.max(0, scrollWidth - clientWidth);
      scrollLeft = Math.min(max, Math.max(0, value));
    },
  });
  return {
    el,
    getScrollLeft: () => scrollLeft,
    setOverflow: (nextClientWidth, nextScrollWidth) => {
      clientWidth = nextClientWidth;
      scrollWidth = nextScrollWidth;
    },
  };
}

describe("horizontal-scroll", () => {
  it("滚轮把竖直滚动转成横向滚动，无溢出时不拦截", () => {
    const scroller = fakeScroller();
    scroller.setOverflow(200, 200);
    const idle = new WheelEvent("wheel", { deltaY: 80, bubbles: true, cancelable: true });
    expect(scrollHorizontallyByWheel(scroller.el, idle)).toBe(false);
    expect(idle.defaultPrevented).toBe(false);

    scroller.setOverflow(200, 600);
    const vertical = new WheelEvent("wheel", { deltaY: 80, bubbles: true, cancelable: true });
    expect(scrollHorizontallyByWheel(scroller.el, vertical)).toBe(true);
    expect(vertical.defaultPrevented).toBe(true);
    expect(scroller.getScrollLeft()).toBe(80);

    const horizontal = new WheelEvent("wheel", {
      deltaX: -40,
      deltaY: 10,
      bubbles: true,
      cancelable: true,
    });
    expect(scrollHorizontallyByWheel(scroller.el, horizontal)).toBe(true);
    expect(scroller.getScrollLeft()).toBe(40);
  });

  it("左右方向键按固定步长横向滚动，其它键不处理", () => {
    const scroller = fakeScroller(200);
    const left = new KeyboardEvent("keydown", {
      key: "ArrowLeft",
      bubbles: true,
      cancelable: true,
    });
    expect(scrollHorizontallyByKey(scroller.el, left)).toBe(true);
    expect(left.defaultPrevented).toBe(true);
    expect(scroller.getScrollLeft()).toBe(200 - HORIZONTAL_SCROLL_KEY_STEP);

    const right = new KeyboardEvent("keydown", {
      key: "ArrowRight",
      bubbles: true,
      cancelable: true,
    });
    expect(scrollHorizontallyByKey(scroller.el, right)).toBe(true);
    expect(scroller.getScrollLeft()).toBe(200);

    const other = new KeyboardEvent("keydown", {
      key: "ArrowUp",
      bubbles: true,
      cancelable: true,
    });
    expect(scrollHorizontallyByKey(scroller.el, other)).toBe(false);
  });

  it("拖动越过阈值才捕获指针并横向滚动，拖动后的补发 click 会被拦下", () => {
    const scroller = fakeScroller();
    const setCapture = vi.fn();
    const releaseCapture = vi.fn();
    Object.defineProperty(scroller.el, "setPointerCapture", {
      configurable: true,
      value: setCapture,
    });
    Object.defineProperty(scroller.el, "releasePointerCapture", {
      configurable: true,
      value: releaseCapture,
    });
    const controller = createHorizontalDragController();
    const pointer = (type: string, clientX: number) => {
      const event = new MouseEvent(type, { clientX, button: 0, bubbles: true, cancelable: true });
      Object.defineProperty(event, "pointerId", { configurable: true, value: 1 });
      Object.defineProperty(event, "currentTarget", { configurable: true, value: scroller.el });
      return event as unknown as PointerEvent;
    };

    controller.start(pointer("pointerdown", 100));
    controller.move(pointer("pointermove", 102));
    expect(scroller.getScrollLeft()).toBe(0);
    expect(scroller.el.classList.contains("is-dragging")).toBe(false);
    expect(setCapture).not.toHaveBeenCalled();

    controller.move(pointer("pointermove", 60));
    expect(scroller.getScrollLeft()).toBe(40);
    expect(scroller.el.classList.contains("is-dragging")).toBe(true);
    expect(setCapture).toHaveBeenCalledTimes(1);

    controller.end(pointer("pointerup", 60));
    expect(scroller.el.classList.contains("is-dragging")).toBe(false);
    expect(releaseCapture).toHaveBeenCalledTimes(1);

    const click = new MouseEvent("click", { bubbles: true, cancelable: true });
    let reachedTarget = false;
    const parent = document.createElement("div");
    parent.addEventListener("click", () => {
      reachedTarget = true;
    });
    parent.appendChild(scroller.el);
    scroller.el.addEventListener("click", (event) => controller.clickCapture(event));
    scroller.el.dispatchEvent(click);
    expect(click.defaultPrevented).toBe(true);
    expect(reachedTarget).toBe(false);
  });

  it("选中卡片居中滚动并夹在可视范围边界内", () => {
    expect(centeredScrollLeft(300, 900, 640, 200)).toBe(590);
    expect(centeredScrollLeft(300, 900, 0, 200)).toBe(0);
    expect(centeredScrollLeft(300, 900, 900, 200)).toBe(600);
    expect(centeredScrollLeft(0, 900, 400, 200)).toBe(0);
  });
});
