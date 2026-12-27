// 画面の共通部品。同じ役割のものを画面ごとに作らず、ここにあるものを使うか広げる。

import type { ComponentChildren, JSX, TargetedKeyboardEvent } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { icons, markShapes, type IconName } from "./icons";
import { tr } from "./i18n";

export const cx = (...names: (string | false | null | undefined)[]) =>
  names.filter(Boolean).join(" ");

/** 日本語入力の変換中のキーは、操作として扱わない。 */
export const composing = (e: KeyboardEvent) => e.isComposing || e.keyCode === 229;

const svg = (html: string) => ({ dangerouslySetInnerHTML: { __html: html } });

export const Icon = ({ name, small }: { name: IconName; small?: boolean }) => (
  <span class={cx("icon", small && "small")} {...svg(icons[name])} />
);

/** マークの印。`mark` がなければ、マークが付いていないことを示す薄い丸。 */
export function MarkIcon({ mark }: { mark?: { shape: string; color: string } }) {
  // 新しい版で増えた形は丸で代用する
  const shape = mark ? (markShapes[mark.shape] ?? markShapes.circle) : markShapes.none;
  return <span class="mark" style={{ color: mark?.color ?? "var(--faint)" }} {...svg(shape)} />;
}

type ButtonProps = Omit<JSX.IntrinsicElements["button"], "title" | "icon">;

/** 入力欄に移り、中身を全て選ぶ（`select()` だけでは、フォーカスが移らない）。 */
export function focusAll(el: HTMLInputElement | null) {
  el?.focus();
  el?.select();
}

/** アイコンだけのボタン。`on` は、選んでいる間だけ背景に色が付くもの。 */
export function IconButton({
  icon,
  tip,
  on,
  small,
  dark,
  children,
  class: extra,
  ...rest
}: ButtonProps & {
  icon?: IconName;
  tip?: string;
  on?: boolean;
  small?: boolean;
  dark?: boolean;
}) {
  return (
    <button
      type="button"
      class={cx("icon-button", on && "on", small && "small", dark && "dark", extra as string)}
      title={tip}
      aria-label={tip}
      aria-pressed={on}
      {...rest}
    >
      {icon && <Icon name={icon} />}
      {children}
    </button>
  );
}

/** 文字のボタン。 */
export const Button = ({
  kind = "quiet",
  class: extra,
  ...rest
}: ButtonProps & { kind?: "quiet" | "outlined" | "primary" | "danger" }) => (
  <button type="button" class={cx("button", kind, extra as string)} {...rest} />
);

/** 表示を切り替える文字（タブ、本文と補足、注釈と書誌情報）。 */
export const Switch = ({
  label,
  on,
  class: extra,
  ...rest
}: ButtonProps & { label: string; on: boolean }) => (
  <button type="button" class={cx("switch", on && "on", extra as string)} aria-pressed={on} {...rest}>
    {/* 太字にしたときに幅が変わらないように、いつも太字の幅を取っておく */}
    <span class="switch-label" data-text={label}>
      <span>{label}</span>
    </span>
  </button>
);

/** 色の見本。選んでいるものは枠で示す。 */
export const Swatch = ({
  color,
  tip,
  on,
  ...rest
}: ButtonProps & { color: string; tip: string; on?: boolean }) => (
  <IconButton tip={tip} class={cx("swatch", on && "picked")} {...rest}>
    <span style={{ background: color }} />
  </IconButton>
);

/** 押して選ぶ行（左の分類、メニュー、候補）。 */
export const Choice = ({
  on,
  class: extra,
  ...rest
}: JSX.IntrinsicElements["div"] & { on?: boolean }) => (
  <div class={cx("choice", on && "on", extra as string)} role="button" {...rest} />
);

/** 選んでいるものにチェックが付く、メニューの項目。 */
export const CheckItem = ({
  symbol,
  name,
  on,
  onClick,
}: {
  symbol?: ComponentChildren;
  name: string;
  on: boolean;
  onClick: () => void;
}) => (
  <Choice class="check-item" onClick={onClick}>
    {symbol}
    <span class="grow">{name}</span>
    {on && <Icon small name="check" />}
  </Choice>
);

/** `sub` は、まとまりの中の小さな見出し。`action` は、見出しの右端に置く操作。 */
export const FieldTitle = ({
  children,
  sub,
  action,
}: {
  children: ComponentChildren;
  sub?: boolean;
  action?: ComponentChildren;
}) => (
  <div class={sub ? "field-title sub" : "field-title"}>
    {children}
    {action}
  </div>
);

/** 外側を押すかEscで閉じる。 */
export function useDismiss(close: () => void) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const press = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) close();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || composing(e)) return;
      e.stopPropagation();
      close();
    };
    document.addEventListener("mousedown", press, true);
    document.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("mousedown", press, true);
      document.removeEventListener("keydown", key, true);
    };
  }, [close]);
  return ref;
}

/** 押した位置のすぐ下に開くメニュー。画面からはみ出さないように寄せる。 */
export function MenuAt({
  x,
  y,
  close,
  class: extra,
  children,
}: {
  x: number;
  y: number;
  close: () => void;
  class?: string;
  children: ComponentChildren;
}) {
  const ref = useDismiss(close);
  const [at, setAt] = useState({ left: x - 10, top: y + 14 });
  useLayoutEffect(() => {
    const el = ref.current!;
    const fit = () =>
      setAt({
        left: Math.max(Math.min(x - 10, innerWidth - el.offsetWidth - 8), 8),
        top: Math.max(Math.min(y + 14, innerHeight - el.offsetHeight - 8), 8),
      });
    fit();
    // 開いた後に中身が増えることがある
    const resized = new ResizeObserver(fit);
    resized.observe(el);
    return () => resized.disconnect();
  }, [x, y]);
  return (
    <div ref={ref} class={cx("popup menu", extra)} style={at} onContextMenu={(e) => e.preventDefault()}>
      {children}
    </div>
  );
}

/** 1行の入力欄。`clearable` なら、中身を消すボタンを出す。 */
export function TextField({
  value,
  onText,
  onEnter,
  clearable,
  suffix,
  inputRef,
  hidden,
  ...rest
}: {
  id?: string;
  /** 入力した文字を隠す。 */
  hidden?: boolean;
  placeholder?: string;
  value: string;
  onText: (text: string) => void;
  onEnter?: (e: TargetedKeyboardEvent<HTMLInputElement>) => void;
  clearable?: boolean;
  suffix?: ComponentChildren;
  inputRef?: { current: HTMLInputElement | null };
}) {
  const type = hidden ? ({ type: "password" } as const) : ({ type: "text" } as const);
  return (
    <div class="input">
      <input
        {...type}
        spellcheck={false}
        autocomplete="off"
        {...rest}
        ref={inputRef}
        value={value}
        onInput={(e) => onText(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (composing(e)) return;
          if (e.key === "Enter") onEnter?.(e);
          if (e.key === "Escape") e.currentTarget.blur();
        }}
      />
      {clearable && value && (
        <IconButton icon="x" small tabIndex={-1} onClick={() => onText("")} />
      )}
      {suffix}
    </div>
  );
}

/**
 * 画面の中央に出すダイアログ。`close` を渡すと、右上に閉じるボタンを出す。
 *
 * 外側を押すと `cancel` でやめる。入力や選択の途中のものは、消えると困るので `close` だけにする。
 */
export function Dialog({
  title,
  width = 560,
  close,
  cancel,
  children,
}: {
  title: string;
  width?: number;
  close?: () => void;
  /** Escか、外側を押したとき。 */
  cancel?: () => void;
  children?: ComponentChildren;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const escape = close ?? cancel;
  const outside = useRef(false);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    if (!ref.current?.contains(document.activeElement)) ref.current?.focus();
    return () => before?.focus();
  }, []);
  return (
    <div
      class="overlay"
      // 中で押して外で離したときは、閉じない
      onMouseDown={(e) => (outside.current = e.target === e.currentTarget)}
      onClick={(e) => {
        if (outside.current && e.target === e.currentTarget) cancel?.();
      }}
    >
      <div
        ref={ref}
        class="dialog"
        role="dialog"
        aria-label={title}
        tabIndex={-1}
        style={{ width }}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Escape" && !composing(e)) escape?.();
        }}
      >
        <div class="dialog-title">
          <h2>{title}</h2>
          {close && <IconButton icon="x" tip={tr("reader.close")} onClick={close} />}
        </div>
        {children}
      </div>
    </div>
  );
}

/** 実行する前の確認。 */
/** 題名の前などに付ける、注意の札（「撤回」など）。 */
export const Tag = ({ children }: { children: ComponentChildren }) => (
  <span class="tag">{children}</span>
);

export function Confirm({
  title,
  body,
  ok,
  danger,
  close,
  run,
}: {
  title: string;
  body?: ComponentChildren;
  ok: string;
  danger?: boolean;
  close: () => void;
  run: () => void;
}) {
  return (
    <Dialog title={title} cancel={close}>
      {body && <div>{body}</div>}
      <div class="buttons">
        <Button onClick={close}>{tr("common.cancel")}</Button>
        <Button
          kind={danger ? "danger" : "primary"}
          onClick={() => {
            close();
            run();
          }}
        >
          {ok}
        </Button>
      </div>
    </Dialog>
  );
}

/** 横に動かして幅を変える境目。`onMove` には、押した位置から動いた量を渡す。 */
export function Grip({
  onStart,
  onMove,
  ...rest
}: {
  class: string;
  onStart: () => void;
  onMove: (moved: number) => void;
}) {
  const x = useRef<number | null>(null);
  return (
    <div
      {...rest}
      onPointerDown={(e) => {
        x.current = e.clientX;
        onStart();
        e.currentTarget.setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => x.current !== null && onMove(e.clientX - x.current)}
      onPointerUp={() => (x.current = null)}
      onPointerCancel={() => (x.current = null)}
      onClick={(e) => e.stopPropagation()}
    />
  );
}

/** 幅を変えられる欄の境目。`side` は、欄が境目のどちらにあるか。 */
export function Splitter({
  side,
  size,
  min,
  max,
  onSize,
}: {
  side: "left" | "right";
  size: number;
  min: number;
  max: number;
  onSize: (size: number) => void;
}) {
  const start = useRef(size);
  return (
    <Grip
      class="splitter"
      onStart={() => (start.current = size)}
      onMove={(moved) => {
        const to = start.current + (side === "left" ? moved : -moved);
        onSize(Math.min(Math.max(to, min), max));
      }}
    />
  );
}

// ---- ドラッグ ----

/** 今ドラッグしているもの。受け取れるかを、落とす前に決めるのに使う。 */
export type Dragged = { type: "papers"; ids: string[] } | { type: "label"; id: string };
let dragged: Dragged | null = null;

/** ラベルとラベルの間にも落とせるようにする。 */
const markDragging = (on: boolean) => document.body.classList.toggle("dragging-label", on);

function endDrag() {
  dragged = null;
  markDragging(false);
}

/** ドラッグを始められるようにする。`text` は、マウスに付いてくる札。 */
export const dragSource = (what: () => Dragged, text: () => string) => ({
  draggable: true,
  onDragStart: (e: DragEvent) => {
    e.stopPropagation();
    dragged = what();
    // 始めた直後に要素を変えると、ドラッグが取り消される
    if (dragged.type === "label") setTimeout(() => markDragging(true));
    e.dataTransfer!.effectAllowed = "copyMove";
    e.dataTransfer!.setData("text/x-papermagi", dragged.type);
    const tag = document.createElement("div");
    tag.className = "drag-tag";
    tag.textContent = text();
    document.body.append(tag);
    e.dataTransfer!.setDragImage(tag, -12, -8);
    setTimeout(() => tag.remove());
  },
  onDragEnd: endDrag,
});

/** 落とせる場所。`accept` が `true` を返すものだけを受け取り、上にある間は `over` を付ける。 */
export function dropTarget(accept: (d: Dragged) => boolean, drop: (d: Dragged) => void) {
  const off = (e: DragEvent) => (e.currentTarget as HTMLElement).classList.remove("over");
  return {
    onDragOver: (e: DragEvent) => {
      if (!dragged || !accept(dragged)) return;
      e.preventDefault();
      e.stopPropagation();
      (e.currentTarget as HTMLElement).classList.add("over");
    },
    onDragLeave: off,
    onDrop: (e: DragEvent) => {
      off(e);
      if (!dragged || !accept(dragged)) return;
      e.preventDefault();
      e.stopPropagation();
      drop(dragged);
      endDrag();
    },
  };
}
