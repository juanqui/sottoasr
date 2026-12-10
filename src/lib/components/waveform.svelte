<script lang="ts">
  import { onMount } from 'svelte';
  import { MediaQuery } from 'svelte/reactivity';

  interface Props { level?: number; sampleId?: number; active?: boolean; }
  let { level = 0, sampleId = 0, active = false }: Props = $props();
  const reducedMotion = new MediaQuery('(prefers-reduced-motion: reduce)');

  /** Levels kept: the bars, and the 5 s window that sets the height scale. */
  const BUFFER_SIZE = 150;
  // Bar and gap in CSS pixels. Each becomes a whole number of device pixels,
  // so every bar has the same width and the same distance to the next one.
  const BAR_WIDTH = 2;
  const BAR_GAP = 1;
  const MIN_BAR_HEIGHT = 2;
  /** The quietest level that fills a bar. */
  const QUIETEST_PEAK = 0.005;
  /** How far a level falls toward a quieter one that follows it. */
  const RELEASE = 0.5;
  // Levels arrive in uneven steps. The drawn position trails the newest level
  // by about this long and moves on every frame, so the motion is steady.
  const FOLLOW_SECONDS = 0.08;
  /** How fast the height scale follows the loudest recent level. */
  const SCALE_SECONDS = 0.6;
  /** A frame after a pause moves no further than this many seconds. */
  const LONGEST_STEP_SECONDS = 0.1;

  let area: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let frame: number | null = null;
  let lastFrame: number | null = null;
  let width = 0;
  let height = 0;
  let mounted = false;
  const levels = new Float32Array(BUFFER_SIZE);
  /** Levels received in this recording. The newest has index `received - 1`. */
  let received = 0;
  let envelope = 0;
  /** The level index drawn at the right edge. It can be between two levels. */
  let playhead = -1;
  let peak = QUIETEST_PEAK;
  /** The level drawn at full height. It follows `peak`. */
  let ceiling = QUIETEST_PEAK;

  function stopFrames() {
    if (frame !== null) { cancelAnimationFrame(frame); frame = null; }
    lastFrame = null;
  }

  export function reset() {
    levels.fill(0);
    received = 0;
    envelope = 0;
    playhead = -1;
    peak = QUIETEST_PEAK;
    ceiling = QUIETEST_PEAK;
    stopFrames();
    canvas?.getContext('2d')?.clearRect(0, 0, canvas.width, canvas.height);
  }

  function requestFrame() {
    if (mounted && active && frame === null) frame = requestAnimationFrame(render);
  }

  function push(value: number) {
    const input = Number.isFinite(value) ? Math.max(0, value) : 0;
    envelope = input >= envelope ? input : envelope + (input - envelope) * RELEASE;
    levels[received % BUFFER_SIZE] = envelope;
    received += 1;
    peak = QUIETEST_PEAK;
    for (const stored of levels) if (stored > peak) peak = stored;
  }

  $effect(() => {
    if (!active) { stopFrames(); return; }
    // Keep a steady waveform baseline under Reduce Motion. This branch does
    // not read sampleId/level, so incoming audio cannot schedule more frames.
    if (reducedMotion.current) { reset(); requestFrame(); return; }
    if (sampleId === 0) { reset(); requestFrame(); return; }
    push(level);
    requestFrame();
  });

  function levelAt(index: number) {
    return index < 0 || index >= received ? 0 : levels[index % BUFFER_SIZE];
  }

  /** Moves the drawn position and the height scale. Returns whether either still moves. */
  function advance(seconds: number) {
    const newest = received - 1;
    playhead += (newest - playhead) * (1 - Math.exp(-seconds / FOLLOW_SECONDS));
    if (newest - playhead < 0.002) playhead = newest;
    ceiling += (peak - ceiling) * (1 - Math.exp(-seconds / SCALE_SECONDS));
    if (Math.abs(peak - ceiling) < peak * 0.002) ceiling = peak;
    return playhead !== newest || ceiling !== peak;
  }

  function render(now: number) {
    frame = null;
    if (!active || !mounted || width <= 0 || height <= 0) { lastFrame = null; return; }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const seconds = lastFrame === null ? 0 : Math.min(LONGEST_STEP_SECONDS, Math.max(0, (now - lastFrame) / 1000));
    const moving = advance(seconds);
    draw(ctx);
    lastFrame = moving ? now : null;
    if (moving) frame = requestAnimationFrame(render);
  }

  // The bars do not move. Each bar shows the level at its own distance behind
  // the drawn position, so the levels pass through the bars from right to left.
  // Between two levels a bar has a height between their two heights.
  function draw(ctx: CanvasRenderingContext2D) {
    const dpr = window.devicePixelRatio || 1;
    const pixelWidth = Math.max(1, Math.floor(width * dpr));
    const pixelHeight = Math.max(1, Math.round(height * dpr));
    if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) {
      canvas.width = pixelWidth;
      canvas.height = pixelHeight;
      // The element covers its own pixels exactly, so the browser does not resample it.
      canvas.style.width = `${pixelWidth / dpr}px`;
      canvas.style.height = `${pixelHeight / dpr}px`;
    }
    ctx.clearRect(0, 0, pixelWidth, pixelHeight);
    const barWidth = Math.max(1, Math.round(BAR_WIDTH * dpr));
    const gap = Math.max(1, Math.round(BAR_GAP * dpr));
    const pitch = barWidth + gap;
    const count = Math.min(BUFFER_SIZE - 2, Math.max(1, Math.floor((pixelWidth + gap) / pitch)));
    const left = Math.max(0, Math.floor((pixelWidth - (count * pitch - gap)) / 2));
    const minHeight = Math.max(1, Math.round(MIN_BAR_HEIGHT * dpr));
    const maxHeight = Math.max(minHeight, pixelHeight - 2 * Math.round(dpr));
    const radius = barWidth / 2;
    ctx.fillStyle = '#fff';
    const whole = Math.floor(playhead);
    const fraction = playhead - whole;
    let newer = Math.sqrt(Math.min(1, levelAt(whole + 1) / ceiling));
    for (let bar = count - 1; bar >= 0; bar--) {
      const older = Math.sqrt(Math.min(1, levelAt(whole - (count - 1 - bar)) / ceiling));
      const scaled = older + (newer - older) * fraction;
      const barHeight = Math.max(minHeight, scaled * maxHeight);
      ctx.globalAlpha = 0.3 + scaled * 0.7;
      ctx.beginPath();
      ctx.roundRect(left + bar * pitch, (pixelHeight - barHeight) / 2, barWidth, barHeight, radius);
      ctx.fill();
      newer = older;
    }
    ctx.globalAlpha = 1;
  }

  onMount(() => {
    mounted = true;
    const resize = (nextWidth: number, nextHeight: number) => { width = nextWidth; height = nextHeight; requestFrame(); };
    // The content box has the exact layout size. It can be a fraction of a pixel wide.
    const observer = new ResizeObserver((entries) => {
      const box = entries[entries.length - 1].contentRect;
      resize(box.width, box.height);
    });
    observer.observe(area);
    resize(area.clientWidth, area.clientHeight);
    return () => { mounted = false; observer.disconnect(); stopFrames(); };
  });
</script>
<div bind:this={area} class="waveform" aria-hidden="true"><canvas bind:this={canvas}></canvas></div>
<style>
  .waveform { width:100%; height:28px; }
  /* Until the first frame sets the size in whole device pixels. */
  canvas { display:block; width:100%; height:100%; }
</style>
