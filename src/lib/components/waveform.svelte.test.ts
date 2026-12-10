import { afterEach, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import Waveform from './waveform.svelte';

let component: ReturnType<typeof mount> | undefined;
let target: HTMLDivElement;
afterEach(async () => {
  if (component) await unmount(component);
  component = undefined;
  target?.remove();
  vi.unstubAllGlobals();
});

interface Bar { x: number; y: number; barWidth: number; barHeight: number; }

function render({ reduceMotion = false, width = 200, height = 28, dpr = 1 } = {}) {
  const frames = new Map<number, FrameRequestCallback>();
  let id = 0;
  const raf = vi.fn((callback: FrameRequestCallback) => { frames.set(++id, callback); return id; });
  const cancel = vi.fn((frame: number) => frames.delete(frame));
  vi.stubGlobal('requestAnimationFrame', raf);
  vi.stubGlobal('cancelAnimationFrame', cancel);
  vi.stubGlobal('devicePixelRatio', dpr);
  let resized: ResizeObserverCallback = () => {};
  vi.stubGlobal('ResizeObserver', class { constructor(callback: ResizeObserverCallback) { resized = callback; } observe() {} disconnect() {} });
  const media = Object.assign(new EventTarget(), { matches: reduceMotion });
  const removeMediaListener = vi.spyOn(media, 'removeEventListener');
  vi.stubGlobal('matchMedia', vi.fn(() => media));
  const roundRect = vi.fn<(x: number, y: number, barWidth: number, barHeight: number, radius: number) => void>();
  const ctx = { clearRect: vi.fn(), beginPath: vi.fn(), roundRect, fill: vi.fn(), fillStyle: '', globalAlpha: 1 };
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(ctx as unknown as CanvasRenderingContext2D);
  const props = $state({ active: false, level: 0, sampleId: 0 });
  target = document.createElement('div'); document.body.append(target);
  component = mount(Waveform, { target, props }); flushSync();
  // The layout size, as the browser reports it. It can be a fraction of a pixel.
  resized([{ contentRect: { width, height } } as ResizeObserverEntry], {} as ResizeObserver);
  let now = 0;
  /** Runs the waiting frame, 1/60 s after the frame before it. Returns the bars from left to right. */
  const draw = (): Bar[] => {
    const next = frames.entries().next().value!;
    frames.delete(next[0]);
    roundRect.mockClear();
    next[1](now);
    now += 1000 / 60;
    return roundRect.mock.calls.map(([x, y, barWidth, barHeight]) => ({ x, y, barWidth, barHeight })).sort((a, b) => a.x - b.x);
  };
  const canvas = target.querySelector('canvas')!;
  return { props, frames, raf, cancel, media, removeMediaListener, draw, canvas };
}

it('requests frames only while it is active and a level still moves', () => {
  const { props, frames, raf, cancel, draw } = render();
  expect(raf).not.toHaveBeenCalled();
  props.active = true; props.level = .01; props.sampleId = 1; flushSync(); expect(frames.size).toBe(1);
  let drawn = 0;
  while (frames.size > 0 && drawn < 1000) { draw(); drawn++; }
  // The level moved in over many frames, then the animation stopped by itself.
  expect(drawn).toBeGreaterThan(10); expect(drawn).toBeLessThan(1000);
  props.level = .02; props.sampleId = 2; flushSync(); expect(frames.size).toBe(1);
  props.active = false; flushSync(); expect(frames.size).toBe(0); expect(cancel).toHaveBeenCalled();
});

it.each([
  { dpr: 1, width: 157.4, pixels: 157, bar: 2, pitch: 3 },
  { dpr: 2, width: 157.4, pixels: 314, bar: 4, pitch: 6 },
])('draws equal bars at equal distances on whole device pixels at $dpr×', ({ dpr, width, pixels, bar, pitch }) => {
  const { props, draw, canvas } = render({ width, dpr });
  props.active = true; props.level = .01; props.sampleId = 1; flushSync();
  const bars = draw();
  // The canvas covers a whole number of device pixels, and the element has that same size.
  expect(canvas.width).toBe(pixels); expect(canvas.height).toBe(28 * dpr);
  expect(canvas.style.width).toBe(`${pixels / dpr}px`); expect(canvas.style.height).toBe('28px');
  expect(bars.length).toBe(Math.floor((pixels + pitch - bar) / pitch));
  bars.forEach(({ x, barWidth }, index) => {
    expect(Number.isInteger(x)).toBe(true);
    expect(barWidth).toBe(bar);
    expect(x).toBe(bars[0].x + index * pitch);
  });
  // The row of bars is in the middle and does not leave the canvas.
  const last = bars[bars.length - 1];
  expect(bars[0].x).toBeGreaterThanOrEqual(0);
  expect(last.x + bar).toBeLessThanOrEqual(pixels);
  expect(Math.abs(bars[0].x - (pixels - last.x - bar))).toBeLessThanOrEqual(1);
});

it('moves each level through the bars in small steps, not one bar at a time', () => {
  const { props, frames, draw } = render();
  const settle = () => { let bars: Bar[] = []; for (let drawn = 0; frames.size > 0 && drawn < 1000; drawn++) bars = draw(); return bars; };
  props.active = true; props.level = .01; props.sampleId = 1; flushSync();
  // The newest bar grows over several frames. It never jumps to its full height.
  const heights: number[] = [];
  for (let step = 0; step < 7; step++) heights.push(draw().at(-1)!.barHeight);
  expect(heights[0]).toBe(2);
  for (let step = 1; step < heights.length; step++) {
    expect(heights[step]).toBeGreaterThan(heights[step - 1]);
    expect(heights[step] - heights[step - 1]).toBeLessThan(6);
  }
  let bars = settle();
  expect(bars.at(-1)!.barHeight).toBe(26); expect(bars.at(-2)!.barHeight).toBe(2);
  // The next level pushes the first one to the bar on its left, again over several frames.
  props.level = 0; props.sampleId = 2; flushSync();
  const moved: number[] = [];
  for (let step = 0; step < 3; step++) moved.push(draw().at(-2)!.barHeight);
  expect(moved[0]).toBe(2); expect(moved[1]).toBeGreaterThan(moved[0]); expect(moved[2]).toBeGreaterThan(moved[1]); expect(moved[2]).toBeLessThan(26);
  bars = settle();
  expect(bars.at(-2)!.barHeight).toBe(26); expect(bars.at(-1)!.barHeight).toBeLessThan(26);
});

it('keeps a steady baseline under Reduce Motion and resumes live levels when the preference changes', async () => {
  const { props, frames, media, removeMediaListener, draw } = render({ reduceMotion: true });
  props.active = true; flushSync();
  const baseline = draw();
  expect(baseline.length).toBe(67); expect(baseline.every(({ barHeight }) => barHeight === 2)).toBe(true);
  for (let sample = 1; sample <= 30; sample++) {
    props.level = sample / 100; props.sampleId = sample; flushSync();
  }
  expect(frames.size).toBe(0);
  media.matches = false; media.dispatchEvent(new Event('change')); flushSync();
  expect(frames.size).toBe(1); draw();
  props.sampleId++; flushSync(); expect(frames.size).toBe(1);
  media.matches = true; media.dispatchEvent(new Event('change')); flushSync(); draw();
  expect(frames.size).toBe(0);
  props.sampleId++; flushSync(); expect(frames.size).toBe(0);
  await unmount(component!); component = undefined;
  await vi.waitFor(() => expect(removeMediaListener.mock.calls[0]?.slice(0, 2)).toEqual(['change', expect.any(Function)]));
});
