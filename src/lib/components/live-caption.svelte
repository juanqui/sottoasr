<script lang="ts" module>
  /** One word of the caption, with the punctuation and the space after it. */
  interface Word { key: string; text: string; space: string; stable: boolean; }

  /** Words in the DOM. They fill more than the visible lines; older words are dropped. */
  const RENDERED_WORDS = 80;
  const LINE_HEIGHT = 18;
  const VISIBLE_LINES = 3;
  /** Duration of the line slide. `.lines` uses the same values for its height. */
  const SLIDE_MS = 220;
  const SLIDE_EASING = 'cubic-bezier(0.2, 0, 0, 1)';

  // Also finds the words of languages that do not put spaces between words.
  const segmenter = new Intl.Segmenter(undefined, { granularity: 'word' });

  /** Adds the words of `text` to `words`. A space before the first word goes to the last word of `words`. */
  function append(words: Word[], text: string, stable: boolean) {
    for (const { segment, isWordLike } of segmenter.segment(text)) {
      const last = words.at(-1);
      if (!segment.trim()) { if (last) last.space += segment; }
      else if (last && !last.space && !isWordLike && last.stable === stable) last.text += segment;
      else words.push({ key: '', text: segment, space: '', stable });
    }
  }

  /**
   * How many of the old stable words, from `from`, are the new words from `at`.
   * The last old word can be the start of a longer new word.
   * 0 when the two do not agree up to the end of one of them.
   */
  function shared(previous: string[], from: number, next: Word[], at: number, stableCount: number): number {
    let count = 0;
    while (from + count < previous.length && at + count < stableCount) {
      const old = previous[from + count];
      const word = next[at + count].text;
      if (from + count === previous.length - 1 ? !word.startsWith(old) : word !== old) break;
      count++;
    }
    return from + count === previous.length || at + count === stableCount ? count : 0;
  }

  /**
   * The number of words cut from the start of the stable text since the last event.
   * It is negative when words came back at the start: the text is cut to a
   * length, so a shorter end shows more of the start.
   * When the old words are not found, all words count as new.
   */
  function cutWords(previous: string[], next: Word[], stableCount: number): number {
    // Without stable words nothing was cut: the words keep their positions.
    if (stableCount === 0) return 0;
    let cut = previous.length;
    let most = 0;
    for (let shift = 0; shift < previous.length; shift++) {
      const count = shared(previous, shift, next, 0, stableCount);
      if (count > most) { most = count; cut = shift; }
    }
    for (let shift = 1; shift < stableCount; shift++) {
      const count = shared(previous, 0, next, shift, stableCount);
      if (count > most) { most = count; cut = -shift; }
    }
    return cut;
  }
</script>

<script lang="ts">
  import { MediaQuery } from 'svelte/reactivity';

  interface Props {
    /** Text that no longer changes. It can begin mid-sentence. */
    stable: string;
    /** Text that the next update can rewrite. */
    volatile: string;
    /** A recording is in progress. */
    listening: boolean;
    onmousedown: (event: MouseEvent) => void;
  }
  let { stable, volatile, listening, onmousedown }: Props = $props();
  const reducedMotion = new MediaQuery('(prefers-reduced-motion: reduce)');

  // Each word has a key from its position in the whole dictation and its text.
  // A word that stays has the same key and keeps its element. Only a new or
  // changed word gets a new element, and only that element fades in.
  let first = 0;
  let previousStable: string[] = [];
  const words = $derived.by(() => {
    const all: Word[] = [];
    append(all, stable, true);
    const stableCount = all.length;
    append(all, volatile, false);
    first += cutWords(previousStable, all, stableCount);
    previousStable = all.slice(0, stableCount).map((word) => word.text);
    const tail = all.slice(-RENDERED_WORDS);
    const offset = first + all.length - tail.length;
    tail.forEach((word, index) => { word.key = `${offset + index}:${word.text}`; });
    if (tail.length) tail[tail.length - 1].space = '';
    return tail;
  });

  let text = $state<HTMLParagraphElement>();
  let textHeight = $state(0);
  const lines = $derived(Math.min(VISIBLE_LINES, Math.max(1, Math.round(textHeight / LINE_HEIGHT))));
  const clipped = $derived(textHeight > VISIBLE_LINES * LINE_HEIGHT + 1);
  let slide: Animation | null = null;

  // When the text gets a line or loses one, it slides from its old place to
  // the new one. The newest line is at the bottom, older lines leave at the top.
  function move(element: HTMLElement, shift: number) {
    const from = slide ? new DOMMatrixReadOnly(getComputedStyle(element).transform).m42 : 0;
    slide?.cancel();
    const current = element.animate([{ transform: `translateY(${from + shift}px)` }, { transform: 'none' }], { duration: SLIDE_MS, easing: SLIDE_EASING });
    current.onfinish = () => { if (slide === current) slide = null; };
    slide = current;
  }

  $effect(() => {
    const element = text;
    if (!element) return;
    const observer = new ResizeObserver(() => {
      const height = element.offsetHeight;
      if (textHeight > 0 && height !== textHeight && !reducedMotion.current) move(element, height - textHeight);
      textHeight = height;
    });
    observer.observe(element);
    return () => { observer.disconnect(); slide?.cancel(); slide = null; textHeight = 0; };
  });
</script>

{#if words.length}
  <!-- The card does not take focus. A mousedown on it moves the window, as on the pill. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="live-caption" {onmousedown}>
    <div class="lines" class:clipped style:height="{lines * LINE_HEIGHT}px">
      <p class="text" dir="auto" bind:this={text}>{#each words as word (word.key)}<span class="word" class:volatile={!word.stable}>{word.text}</span>{word.space}{/each}{#if listening}<span class="listening" aria-hidden="true">•</span>{/if}</p>
    </div>
  </div>
{/if}

<style>
  .live-caption {
    width: 300px;
    padding: 8px 14px;
    border-radius: 16px;
    background: rgba(20, 20, 22, 0.95);
    border: 1px solid rgba(255, 255, 255, 0.1);
    box-sizing: border-box;
    user-select: none;
    cursor: grab;
    animation: caption-in 160ms ease-out both;
  }

  .live-caption:active {
    cursor: grabbing;
  }

  @keyframes caption-in {
    from { opacity: 0; transform: translateY(4px); }
  }

  /* The style height is the height of the visible lines. The 4 px above
     them are in the padding of the card, so that accents on capitals of the
     first line are not cut. */
  .lines {
    position: relative;
    box-sizing: content-box;
    margin-top: -4px;
    padding-top: 4px;
    overflow: hidden;
    transition: height 220ms cubic-bezier(0.2, 0, 0, 1);
  }

  /* Text is hidden above the first visible line. The mask also hides the
     descenders of that text in the 4 px above the first line. */
  .lines.clipped {
    -webkit-mask-image: linear-gradient(to bottom, transparent 3px, #000 13px);
    mask-image: linear-gradient(to bottom, transparent 3px, #000 13px);
  }

  .text {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    margin: 0;
    font-family: -apple-system, BlinkMacSystemFont, 'SF Pro Text', system-ui, sans-serif;
    font-size: 13px;
    line-height: 18px;
    font-weight: 400;
    color: rgba(255, 255, 255, 0.92);
    text-align: start;
    overflow-wrap: break-word;
  }

  .word {
    animation: word-in 180ms ease-out both;
    transition: color 180ms ease-out;
  }

  .word.volatile {
    color: rgba(255, 255, 255, 0.5);
  }

  @keyframes word-in {
    from { opacity: 0; }
  }

  .listening {
    margin-inline-start: 4px;
    color: rgba(255, 255, 255, 0.6);
    animation: listening 1.4s ease-in-out infinite;
  }

  @keyframes listening {
    50% { opacity: 0.25; }
  }
</style>
