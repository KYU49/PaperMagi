// PDFを開いているときの画面。操作の帯、ページ、右側の注釈か書誌情報。

import { useComputed, useSignal } from "@preact/signals";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Annotation, Box, Reference } from "../api";
import { Detail, DetailEdge } from "../detail";
import { shortDate, tr } from "../i18n";
import { COLORS, HIGHLIGHTS, type IconName } from "../icons";
import { Memo } from "../memo";
import { copy, detail, detailWidth, side, spread, toggleSpread } from "../state";
import {
  Choice,
  composing,
  cx,
  IconButton,
  Swatch,
  Switch,
  TextField,
  useDismiss,
} from "../ui";
import { canTranslate } from "../translate";
import { anchorOf, boxesOf, GAP, rectToView } from "./geometry";
import { CitedPopup } from "./cited";
import {
  Reader,
  sameColor,
  searchHistory,
  searchOptions,
  type Tool,
} from "./reader";
import { Translation } from "./translation";

/** マウスのツール。 */
export const tools = (): [Tool, IconName, string][] => [
  ["hand", "hand", tr("reader.tool_hand")],
  ["text", "pointer", tr("reader.tool_text")],
  ["area", "area", tr("reader.tool_area")],
  ["pin", "note", tr("reader.tool_note")],
];

const place = ([x, y, w, h]: Box, scale: number) => ({
  left: x * scale,
  top: y * scale,
  width: w * scale,
  height: h * scale,
});

export function ReaderView({ reader }: { reader: Reader }) {
  return (
    <div class="reader">
      <Toolbar reader={reader} />
      <SearchBar reader={reader} />
      <div class="reader-body">
        {reader.showOutline.value && <Outline reader={reader} />}
        <Pages key={reader.paper} reader={reader} />
        <DetailEdge />
        <div class="side-pane" style={{ width: detailWidth.value }}>
          {side.value === "info" ? <Detail /> : <Notes key={reader.paper} reader={reader} />}
        </div>
      </div>
    </div>
  );
}

/** Ctrl+Fで入力欄に移るため、IDで指定できるようにしておく。 */
export const PDF_SEARCH = "pdf-search";

function Toolbar({ reader }: { reader: Reader }) {
  const count = reader.pdf.value?.pages.length ?? 0;
  const zoom = reader.zoom.value;
  let supporting = 0;
  const translated = reader.shownTranslation.value;
  const showing = reader.showTranslation.value;
  const working = reader.translating.value;
  return (
    <div class="toolbar">
      {tools().map(([tool, icon, tip]) => (
        <IconButton
          key={tool}
          icon={icon}
          tip={tip}
          on={reader.tool.value === tool}
          onClick={() => reader.setTool(tool)}
        />
      ))}
      <div class="space" />
      {count > 0 && (
        <Switch
          label={tr("reader.outline")}
          on={reader.showOutline.value}
          onClick={() => reader.toggleOutline()}
        />
      )}
      {reader.files.value.length > 1 &&
        reader.files.value.map((f, i) => (
          <Switch
            key={f.id}
            label={
              f.role === "main" ? tr("paper.main") : `${tr("paper.supporting")}${++supporting}`
            }
            on={i === reader.file.value}
            onClick={() => void reader.selectFile(i)}
          />
        ))}
      <div class="grow" />
      <span class="muted page-number">
        {Math.min(reader.page.value, count)} / {count}
      </span>
      <IconButton
        icon="minus"
        tip={tr("reader.zoom_out")}
        onClick={() => reader.setZoom(zoom / 1.2)}
      />
      <span class="muted zoom">{Math.round(zoom * 100)}%</span>
      <IconButton
        icon="plus"
        tip={tr("reader.zoom_in")}
        onClick={() => reader.setZoom(zoom * 1.2)}
      />
      <IconButton icon="fit" tip={tr("reader.fit")} onClick={() => reader.fitWidth()} />
      <IconButton
        icon="bookOpen"
        tip={tr("reader.spread")}
        on={spread.value}
        onClick={toggleSpread}
      />
      {working !== null ? (
        <IconButton
          class="percent"
          tip={tr("translate.stop")}
          onClick={() => reader.stopTranslating()}
        >
          {working}%
        </IconButton>
      ) : translated ? (
        <IconButton
          icon="translate"
          tip={showing ? tr("translate.original") : tr("translate.show")}
          on={showing}
          onClick={() => reader.toggleTranslation()}
        />
      ) : (
        canTranslate.value &&
        reader.translatable && (
          <IconButton
            icon="translate"
            tip={tr("translate.run")}
            onClick={() => void reader.translate()}
          />
        )
      )}
      <div class="pdf-search">
        <TextField
          id={PDF_SEARCH}
          value={reader.query.value}
          placeholder={tr("reader.search")}
          clearable
          onText={(t) => reader.setQuery(t)}
          onEnter={(e) => reader.stepSearch(!e.shiftKey)}
        />
      </div>
      <Switch
        label={tr("reader.notes")}
        on={side.value === "notes"}
        onClick={() => (side.value = "notes")}
      />
      <Switch
        label={tr("reader.info")}
        on={side.value === "info"}
        onClick={() => (side.value = "info")}
      />
    </div>
  );
}

/** PDF内検索の結果と条件。検索しているときだけ出す。 */
function SearchBar({ reader }: { reader: Reader }) {
  const history = useSignal(false);
  if (!reader.query.value.trim()) return null;
  const total = reader.hits.value.length;
  const error = reader.searchError.value;
  const options = searchOptions.value;
  const set = (change: Partial<typeof options>) => {
    searchOptions.value = { ...options, ...change };
    void reader.runSearch();
  };
  return (
    <div class="search-bar">
      {error ? (
        <span class="danger">{error}</span>
      ) : (
        <span>
          {total ? reader.hit.value + 1 : 0} / {total}
          {reader.searching.value && "…"}
        </span>
      )}
      <IconButton
        icon="chevronUp"
        tip={tr("reader.previous")}
        onClick={() => reader.stepSearch(false)}
      />
      <IconButton
        icon="chevronDown"
        tip={tr("reader.next")}
        onClick={() => reader.stepSearch(true)}
      />
      <IconButton
        icon="caseSensitive"
        tip={tr("reader.case")}
        on={options.caseSensitive}
        onClick={() => set({ caseSensitive: !options.caseSensitive })}
      />
      <IconButton
        icon="regex"
        tip={tr("reader.regex")}
        on={options.regex}
        onClick={() => set({ regex: !options.regex })}
      />
      <IconButton
        icon="history"
        tip={tr("reader.history")}
        onClick={() => (history.value = true)}
      />
      {history.value && searchHistory.value.length > 0 && (
        <History
          pick={(q) => {
            history.value = false;
            reader.setQuery(q);
          }}
          close={() => (history.value = false)}
        />
      )}
    </div>
  );
}

function History({ pick, close }: { pick: (q: string) => void; close: () => void }) {
  const ref = useDismiss(close);
  return (
    <div ref={ref} class="popup history">
      {searchHistory.value.map((q) => (
        <Choice key={q} onClick={() => pick(q)}>
          <span class="truncate">{q}</span>
        </Choice>
      ))}
    </div>
  );
}

/** 目次と引用文献。 */
function Outline({ reader }: { reader: Reader }) {
  const items = reader.outline.value;
  const contents = reader.contents.value;
  const found = reader.references.value;
  const opened = useSignal<{ r: Reference; x: number; y: number } | null>(null);
  const list = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    list.current!.scrollTop = reader.contentsTop[contents];
  }, [reader, contents, found]);
  const tab = (name: typeof contents, label: string) => (
    <Switch label={label} on={contents === name} onClick={() => reader.showContents(name)} />
  );
  return (
    <div class="outline">
      <div class="outline-tabs">
        {items.length > 0 && tab("outline", tr("reader.outline"))}
        {tab("references", tr("reader.references"))}
      </div>
      <div
        class="outline-list"
        key={contents}
        ref={list}
        onScroll={(e) => (reader.contentsTop[contents] = e.currentTarget.scrollTop)}
      >
        {contents === "outline" &&
          items.map((item, i) => (
            <Choice
              key={i}
              style={{ paddingLeft: 8 + 14 * Math.min(item.depth, 6) }}
              title={item.title}
              onClick={() => void reader.goToHeading(item)}
            >
              <span class="truncate">{item.title}</span>
            </Choice>
          ))}
        {contents === "references" &&
          found?.map((r, i) => (
            <Choice
              key={i}
              class="reference"
              on={opened.value?.r === r}
              onClick={(e) => {
                const { right, top } = e.currentTarget.getBoundingClientRect();
                opened.value = { r, x: right + 22, y: top - 14 };
              }}
            >
              {r.label && <span class="muted number">{r.label}</span>}
              <span class="three-lines">{r.text}</span>
            </Choice>
          ))}
        {contents === "references" && !found?.length && (
          <div class="muted empty">{tr(found ? "reader.no_references" : "reader.loading")}</div>
        )}
      </div>
      {opened.value && (
        <CitedPopup
          key={opened.value.r}
          reader={reader}
          reference={opened.value.r}
          x={opened.value.x}
          y={opened.value.y}
          close={() => (opened.value = null)}
        />
      )}
    </div>
  );
}

function Pages({ reader }: { reader: Reader }) {
  const ref = useRef<HTMLDivElement>(null);
  const layout = reader.layout.value;
  const ready = reader.pdf.value !== null;

  useLayoutEffect(() => {
    if (!ready) return;
    const el = ref.current!;
    reader.attach(el);
    const wheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      reader.setZoom(reader.zoom.value * Math.exp(-e.deltaY / 500));
    };
    el.addEventListener("wheel", wheel, { passive: false });
    const resized = new ResizeObserver(() => reader.updateNear());
    resized.observe(el);
    // ページの外でボタンを離したときも、操作を終える
    const move = (e: MouseEvent) => reader.mouseMove(e);
    const up = (e: MouseEvent) => {
      if (e.button === 0 && el.contains(e.target as Node)) void reader.mouseUp(e);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
    return () => {
      reader.attach(null);
      el.removeEventListener("wheel", wheel);
      resized.disconnect();
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
  }, [reader, ready]);

  // 倍率や並べ方が変わったら、読んでいた位置に戻す
  useLayoutEffect(() => {
    reader.restore();
    reader.updateNear();
  }, [layout]);

  if (reader.error.value) return <div class="pages message">{reader.error.value}</div>;
  if (!ready) return <div class="pages message">{tr("reader.loading")}</div>;
  return (
    <div
      ref={ref}
      class="pages"
      tabIndex={0}
      style={{ cursor: reader.cursor.value }}
      onScroll={() => reader.scrolled()}
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        // 印を選ぶなど、ブラウザの動きを止める。キー操作だけは受け取れるようにする
        const bar = e.offsetX > e.currentTarget.clientWidth && e.target === e.currentTarget;
        if (bar) return;
        e.preventDefault();
        reader.finishEdit();
        e.currentTarget.focus({ preventScroll: true });
        void reader.mouseDown(e);
      }}
    >
      <div
        class="content"
        style={{ minWidth: layout.width, height: `max(${layout.height}px, 100%)` }}
      >
        <div class="sheets" style={{ width: layout.width }}>
          {layout.pages.map((_, i) => (
            <Page key={i} reader={reader} index={i} />
          ))}
          <ParagraphMenu reader={reader} />
          <NoteMenu reader={reader} />
        </div>
      </div>
    </div>
  );
}

function Page({ reader, index }: { reader: Reader; index: number }) {
  const { left, top, width, height } = reader.layout.value.pages[index];
  const near = useComputed(() => {
    const { first, last } = reader.near.value;
    return index >= first && index <= last;
  });
  return (
    <div class="page" style={{ left, top, width, height }}>
      {near.value && <PageBody reader={reader} index={index} />}
    </div>
  );
}

function PageBody({ reader, index }: { reader: Reader; index: number }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const image = useComputed(() => reader.images.value.get(index)).value;
  const { scale } = reader.layout.value;
  const size = reader.pdf.value!.pages[index];

  useLayoutEffect(() => {
    const el = canvas.current;
    if (!el || !image) return;
    [el.width, el.height] = [image.bitmap.width, image.bitmap.height];
    el.getContext("2d")!.drawImage(image.bitmap, 0, 0);
  }, [image]);

  const selection = reader.selection.value;
  const area = reader.area.value;
  const flash = reader.flash.value;
  const picked = reader.current.value.find((a) => a.id === reader.picked.value);
  // PDFに書き込んであるものは、画像に含まれている
  const notes = reader.current.value.filter(
    (a) => a.page === index + 1 && !sameColor(a.color, image?.drawn[a.id]),
  );
  return (
    <>
      {image ? <canvas ref={canvas} /> : <div class="page-index">{index + 1}</div>}
      {notes.map((a) =>
        boxesOf(size, a.kind).map((box, i) => (
          <div
            key={`${a.id}-${i}`}
            class={a.kind.type}
            style={{ ...place(box, scale), "--color": a.color, "--scale": `${scale}px` }}
          />
        )),
      )}
      {picked?.page === index + 1 &&
        boxesOf(size, picked.kind).map((box, i) => (
          <div key={`picked-${i}`} class="picked" style={place(box, scale)} />
        ))}
      <Translation reader={reader} index={index} />
      {flash?.page === index &&
        flash.boxes.map((box, i) => (
          <div key={`flash-${flash.id}-${i}`} class="flash" style={place(box, scale)} />
        ))}
      {selection?.page === index &&
        selection.selected.rects.map((r, i) => (
          <div key={i} class="selected-text" style={place(r, scale)} />
        ))}
      {area?.from.page === index && (
        <div
          class="selected-area"
          style={place(
            [
              Math.min(area.from.x, area.to.x),
              Math.min(area.from.y, area.to.y),
              Math.abs(area.from.x - area.to.x),
              Math.abs(area.from.y - area.to.y),
            ],
            scale,
          )}
        />
      )}
      {reader.hits.value.map(
        (hit, i) =>
          hit.page === index &&
          hit.boxes.map((b, n) => (
            <div
              key={`${i}-${n}`}
              class={cx("hit", i === reader.hit.value && "current")}
              style={place(b, scale)}
            />
          )),
      )}
    </>
  );
}

// ---- 右側の注釈 ----

/**
 * 注釈を上から順に全部並べる。印が見えているものは、細い線でつなぐ。
 *
 * ページを動かしても、欄は動かさない。離れたところのコメントも、続けて読めるようにするため。
 */
function Notes({ reader }: { reader: Reader }) {
  const list = useRef<HTMLDivElement>(null);
  const lines = useRef<SVGSVGElement>(null);
  const layout = reader.layout.value;
  const sizes = reader.pdf.value?.pages ?? [];
  const editing = reader.editing.value;
  const picked = reader.picked.value;

  // メモのないハイライトは、本文の色だけで分かるので並べない
  const listed = reader.current.value
    .filter((a) => (a.note?.trim() || a.id === editing) && layout.pages[a.page - 1])
    .map((a) => {
      const page = layout.pages[a.page - 1];
      const row = Math.floor((a.page - 1) / layout.columns) * layout.columns;
      const end = layout.pages[Math.min(row + layout.columns, layout.pages.length) - 1];
      return {
        a,
        y: page.top + anchorOf(sizes[a.page - 1], a) * layout.scale,
        right: page.left + page.width,
        // 線は、本文に重ならないように、ページ（見開きなら右のページ）の右端から始める
        edge: end.left + end.width,
      };
    })
    .sort((p, q) => p.y - q.y);

  /** 今の位置に合わせて、線を引き直す。 */
  const draw = () => {
    const view = reader.viewport();
    const [svg, pane] = [lines.current, list.current?.getBoundingClientRect()];
    if (!svg || !pane) return;
    const base = svg.getBoundingClientRect();
    // 見えないところにあるものは、そちらの端の外へ線を出す
    const within = (y: number, top: number, bottom: number) =>
      Math.min(Math.max(y, top - 9), bottom + 9);
    listed.forEach(({ a, y: at, right, edge }, i) => {
      const [path, tab] = svg.children[i].children;
      const note = list.current!.querySelector(`[data-id="${CSS.escape(a.id)}"]`);
      if (!view || !note) return svg.children[i].setAttribute("visibility", "hidden");
      const text = note.getBoundingClientRect().top + 11;
      const y = view.y + at;
      const [from, to] = [within(y, view.top, view.bottom), within(text, pane.top, pane.bottom)];
      const seen = from === y;
      const shown = a.id === picked || (seen && to === text);
      // ページの端が隠れているときは、見えている端から出す
      const x0 = Math.min(view.x + edge, view.right - GAP) + 5 - base.left;
      const x1 = pane.left + 18 - base.left;
      const x = (x0 + x1) / 2;
      const [y0, y1] = [from - base.top, to - base.top];
      svg.children[i].setAttribute("visibility", "visible");
      path.setAttribute("d", shown ? `M${x0} ${y0}C${x} ${y0} ${x} ${y1} ${x1} ${y1}` : "");
      tab.setAttribute("x", `${Math.min(view.x + right, view.right - 5) - base.left}`);
      tab.setAttribute("y", `${y0 - 7}`);
      tab.setAttribute("visibility", seen ? "inherit" : "hidden");
    });
  };
  const latest = useRef(draw);
  latest.current = draw;
  // 押した注釈が、欄の見えるところに来るようにする
  useLayoutEffect(() => {
    const note = picked && list.current?.querySelector(`[data-id="${CSS.escape(picked)}"]`);
    if (note) note.scrollIntoView({ block: "nearest" });
  }, [picked]);
  useLayoutEffect(draw);
  useEffect(() => {
    const body = lines.current!.closest(".reader-body")!;
    const again = () => latest.current();
    body.addEventListener("scroll", again, { capture: true, passive: true });
    const resized = new ResizeObserver(again);
    resized.observe(body);
    resized.observe(list.current!);
    return () => {
      body.removeEventListener("scroll", again, { capture: true });
      resized.disconnect();
    };
  }, []);

  const paper = detail.value?.paper.id === reader.paper ? detail.value.paper : null;
  return (
    <>
      <div
        ref={list}
        class="notes-side"
        onInput={draw}
        onMouseDown={(e) => {
          if (e.target === e.currentTarget) reader.clearSelection();
        }}
      >
        {/* 一番上は、論文全体へのコメント */}
        {paper && (
          <div key="memo" class="paper-memo">
            <Memo id={paper.id} text={paper.memo?.text ?? ""} />
          </div>
        )}
        {listed.map(({ a }) => (
          <div key={a.id} data-id={a.id}>
            {a.id === editing ? (
              <NoteEditor reader={reader} note={a} />
            ) : (
              <div class={cx("note-text", a.id === picked && "on")} onClick={() => reader.edit(a.id)}>
                <div>{a.note}</div>
                <div class="muted small">{shortDate(a.updated_at)}</div>
              </div>
            )}
          </div>
        ))}
      </div>
      <svg ref={lines} class="leaders">
        {listed.map(({ a }) => (
          <g key={a.id}>
            <path class={cx("leader", a.id === picked && "on")} />
            <rect width={5} height={14} fill={a.color} />
          </g>
        ))}
      </svg>
    </>
  );
}

function NoteEditor({ reader, note }: { reader: Reader; note: Annotation }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    reader.draft = note.note ?? "";
    const el = ref.current!;
    el.value = reader.draft;
    el.focus();
    el.setSelectionRange(el.value.length, el.value.length);
  }, [reader, note.id]);
  return (
    <div class="note-editor">
      <textarea
        ref={ref}
        rows={2}
        placeholder={tr("note.placeholder")}
        onInput={(e) => (reader.draft = e.currentTarget.value)}
        onBlur={() => reader.finishEdit()}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (composing(e)) return;
          if (e.key === "Escape" || (e.key === "Enter" && (e.ctrlKey || e.metaKey))) {
            reader.finishEdit();
          }
        }}
      />
      {/* 入力欄からフォーカスが外れて閉じる前に、押したことを受け取る */}
      <div class="row" onMouseDown={(e) => e.preventDefault()}>
        <div class="grow" />
        <IconButton icon="arrowLeft" tip={tr("note.go")} onClick={() => reader.showPlace(note.id)} />
        <IconButton
          icon="trash"
          tip={tr("note.delete")}
          onClick={() => reader.askDelete(note.id, reader.draft)}
        />
      </div>
    </div>
  );
}

/** 選んだ文字か、押した注釈のすぐ下に出すメニュー。 */
function NoteMenu({ reader }: { reader: Reader }) {
  const id = reader.noteMenu.value;
  const a = id ? reader.note(id) : undefined;
  const s = reader.selection.value;
  const [dragging, setDragging] = useState(false);
  // 選んでいる途中では出さない
  useEffect(() => {
    const set = (e: MouseEvent) => setDragging((e.buttons & 1) === 1);
    window.addEventListener("mousedown", set);
    window.addEventListener("mouseup", set);
    return () => {
      window.removeEventListener("mousedown", set);
      window.removeEventListener("mouseup", set);
    };
  }, []);
  if (dragging && !a) return null;
  const page = a ? a.page - 1 : s?.page;
  if (page === undefined) return null;
  const { pages, scale } = reader.layout.value;
  const size = reader.pdf.value!.pages[page];
  const box = a ? boxesOf(size, a.kind).at(-1) : s?.selected.rects.at(-1);
  if (!box || !pages[page]) return null;
  const [x, y, , h] = box;
  const at = { left: pages[page].left + x * scale, top: pages[page].top + (y + h) * scale + 6 };
  return (
    <div class="popup note-menu" style={at} onMouseDown={(e) => e.stopPropagation()}>
      {a ? (
        <>
          {(a.kind.type === "area" ? COLORS.slice(0, 5) : HIGHLIGHTS).map((c) => (
            <Swatch
              key={c}
              color={c}
              tip={tr("note.color")}
              on={sameColor(a.color, c)}
              onClick={() => {
                reader.noteMenu.value = null;
                reader.change(a.id, () => ({ color: c }));
              }}
            />
          ))}
          <IconButton
            icon="noteText"
            dark
            tip={tr("note.write")}
            onClick={() => reader.edit(a.id)}
          />
          <IconButton
            icon="trash"
            dark
            tip={tr("note.delete")}
            onClick={() => reader.askDelete(a.id)}
          />
        </>
      ) : (
        <>
          {HIGHLIGHTS.map((c) => (
            <Swatch
              key={c}
              color={c}
              tip={tr("note.highlight")}
              onClick={() => reader.highlight(c, false)}
            />
          ))}
          <IconButton
            icon="notePlus"
            dark
            tip={tr("note.highlight_and_write")}
            onClick={() => reader.highlight(null, true)}
          />
          <IconButton
            icon="copy"
            dark
            tip={tr("note.copy")}
            onClick={() => {
              reader.copySelection();
              reader.clearSelection();
            }}
          />
        </>
      )}
    </div>
  );
}

/** マウスを乗せている段落の右上に出すボタン。 */
function ParagraphMenu({ reader }: { reader: Reader }) {
  /** ボタンの高さ。 */
  const HEIGHT = 30;
  const at = reader.hover.value;
  const t = reader.shownTranslation.value;
  const tool = reader.tool.value;
  const reading =
    (tool === "hand" || tool === "text") && !reader.selection.value && !reader.noteMenu.value;
  const paragraph = at && t?.paragraphs[at.paragraph];
  const part = at && paragraph?.parts[at.part];
  if (!reading || !at || !paragraph || !part) return null;
  const { pages, scale } = reader.layout.value;
  const page = pages[part.page - 1];
  const [x, y, w] = rectToView(reader.pdf.value!.pages[part.page - 1], part.rect);
  const shown = reader.translates(at.paragraph);
  // 段落から離すと、ボタンに移る途中で別の段落に乗ったことになる
  const position = {
    left: page.left + (x + w) * scale - 58,
    top: page.top + y * scale - HEIGHT + 1,
    height: HEIGHT,
  };
  return (
    <div
      class="popup paragraph-menu"
      style={position}
      onMouseDown={(e) => e.stopPropagation()}
      onMouseMove={(e) => e.stopPropagation()}
    >
      <IconButton
        icon="translate"
        dark
        tip={shown ? tr("translate.original") : tr("translate.show")}
        onClick={() => reader.flip(at.paragraph)}
      />
      <IconButton
        icon="copy"
        dark
        tip={tr("note.copy")}
        onClick={() => void copy(shown ? paragraph.text : paragraph.source)}
      />
    </div>
  );
}
