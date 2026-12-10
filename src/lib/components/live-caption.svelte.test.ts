import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { flushSync, mount, unmount } from 'svelte';
import LiveCaption from './live-caption.svelte';
let component:ReturnType<typeof mount>|undefined;
let target:HTMLDivElement;
let reduce:{matches:boolean};
let resized:(()=>void)|undefined;
beforeEach(() => {
  reduce=Object.assign(new EventTarget(),{matches:false});
  vi.stubGlobal('matchMedia',()=>reduce);
  vi.stubGlobal('ResizeObserver',class { constructor(callback:()=>void) { resized=callback; } observe() {} disconnect() {} });
});
afterEach(async () => { if(component) await unmount(component); component=undefined; target?.remove(); resized=undefined; vi.unstubAllGlobals(); });
function render(initial:{stable:string;volatile:string;listening?:boolean}) {
  const props=$state({listening:true,onmousedown:vi.fn(),...initial});
  target=document.createElement('div'); document.body.append(target); component=mount(LiveCaption,{target,props}); flushSync();
  return props;
}
const words=()=>Array.from(target.querySelectorAll<HTMLSpanElement>('.word'));
const texts=()=>words().map((word)=>word.textContent);

it('shows stable words brighter than volatile words, and a listening mark only while recording', () => {
  const props=render({stable:'Hello there, ',volatile:'gen eral'});
  expect(texts()).toEqual(['Hello','there,','gen','eral']);
  expect(words().map((word)=>word.classList.contains('volatile'))).toEqual([false,false,true,true]);
  expect(target.querySelector('.text')?.getAttribute('dir')).toBe('auto');
  expect(target.querySelector('.listening')).not.toBeNull();
  props.listening=false; flushSync();
  expect(target.querySelector('.listening')).toBeNull();
  expect(target.querySelector('.text')?.textContent).toBe('Hello there, gen eral');
});

it('renders nothing while both texts are empty', () => {
  const props=render({stable:'',volatile:''});
  expect(target.querySelector('.live-caption')).toBeNull();
  expect(target.textContent).toBe('');
  props.volatile='Hi'; flushSync();
  expect(target.querySelector('.live-caption')).not.toBeNull();
});

it('keeps the element of each word that stays, also when the start of the stable text is cut', () => {
  const props=render({stable:'One two ',volatile:'thre'});
  const [one,two,partial]=words();
  props.stable='One two three '; props.volatile='four'; flushSync();
  const [oneAgain,twoAgain,three,four]=words();
  expect(texts()).toEqual(['One','two','three','four']);
  expect(oneAgain).toBe(one); expect(twoAgain).toBe(two);
  expect(three).not.toBe(partial);
  // Only the recent tail arrives; "One" is cut and "four" becomes stable.
  props.stable='two three four five '; props.volatile=''; flushSync();
  expect(texts()).toEqual(['two','three','four','five']);
  const [twoNow,threeNow,fourNow]=words();
  expect(twoNow).toBe(two); expect(threeNow).toBe(three); expect(fourNow).toBe(four);
  expect(four.classList.contains('volatile')).toBe(false);
});

it('keeps the element of each word that stays when words come back at the start', () => {
  // The backend cuts the text to a length. A shorter end then shows more of the start.
  const props=render({stable:'three four five ',volatile:'six seven'});
  const [three,four,five]=words();
  props.stable='one two three four five '; props.volatile='six'; flushSync();
  expect(texts()).toEqual(['one','two','three','four','five','six']);
  expect(words().slice(2,5)).toEqual([three,four,five]);
  // The same words again: nothing is new.
  const before=words();
  props.volatile='six seven'; flushSync();
  expect(words().slice(0,6)).toEqual(before);
  // The stable text gets shorter, as after the model changed its mind about the end.
  props.stable='one two three '; props.volatile='fore'; flushSync();
  expect(words().slice(0,3)).toEqual(before.slice(0,3));
});

it('renders only the recent tail of a long dictation', () => {
  render({stable:Array.from({length:200},(_,index)=>`w${index}`).join(' ')+' ',volatile:'last'});
  expect(words()).toHaveLength(80);
  expect(texts().at(-1)).toBe('last');
  expect(texts()[0]).toBe('w121');
});

it('slides the text when a line is added, and does not move it under Reduce Motion', () => {
  // jsdom has no Web Animations; the slide is the only caller.
  const slide={cancel:vi.fn(),onfinish:null as (()=>void)|null};
  const animate=vi.fn(()=>slide);
  Object.defineProperty(HTMLElement.prototype,'animate',{configurable:true,value:animate});
  try {
    render({stable:'Some words ',volatile:''});
    const text=target.querySelector<HTMLElement>('.text')!;
    const lines=target.querySelector<HTMLElement>('.lines')!;
    let height=18;
    Object.defineProperty(text,'offsetHeight',{configurable:true,get:()=>height});
    const grow=(value:number)=>{ height=value; resized!(); flushSync(); };
    grow(18); expect(animate).not.toHaveBeenCalled(); expect(lines.style.height).toBe('18px');
    grow(36);
    expect(animate).toHaveBeenCalledWith([{transform:'translateY(18px)'},{transform:'none'}],expect.objectContaining({duration:220}));
    expect(lines.style.height).toBe('36px');
    slide.onfinish?.();
    reduce.matches=true;
    grow(54); expect(animate).toHaveBeenCalledOnce(); expect(lines.style.height).toBe('54px');
    expect(lines.classList.contains('clipped')).toBe(false);
    grow(72); expect(lines.style.height).toBe('54px'); expect(lines.classList.contains('clipped')).toBe(true);
  } finally {
    Reflect.deleteProperty(HTMLElement.prototype,'animate');
  }
});
