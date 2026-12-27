// 1つの論文の書誌情報、ラベル、メモ。一覧の右の欄と、PDFの右側の両方で使う。

import { useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Annotation, Author, Biblio, Paper, PartialDate } from "./api";
import { tr } from "./i18n";
import { Marks } from "./list";
import { Memo } from "./memo";
import {
  abstractOriginal,
  active,
  activeAttachments,
  activeFiles,
  attempt,
  attachWaiting,
  change,
  chooseAttachments,
  chosenWidth,
  detail,
  DETAIL_RANGE,
  detailWidth,
  downloadAttachment,
  findPdfs,
  labels,
  loadDetail,
  menu,
  modal,
  openPaper,
} from "./state";
import { canTranslate, isEnglish, saveAbstract, translateText } from "./translate";
import { Button, FieldTitle, Icon, IconButton, Splitter, TextField } from "./ui";

const authorName = (a: Author) => a.literal ?? [a.family, a.given].filter(Boolean).join(" ");

export const authorNames = (b: Biblio) => b.authors.map(authorName).join(", ");

export const fileName = (path: string) => path.split("/").pop() ?? path;

/** 「雑誌 巻(号), ページ」。 */
export function journalLine(b: Biblio): string {
  let s = b.container_title ?? "";
  if (b.volume) s += ` ${b.volume}`;
  if (b.issue) s += `(${b.issue})`;
  if (b.page) s += `, ${b.page}`;
  return s;
}

/** 右の欄の境目。 */
export const DetailEdge = () => (
  <Splitter
    side="right"
    size={detailWidth.value}
    min={DETAIL_RANGE[0]}
    max={DETAIL_RANGE[1]}
    onSize={(w) => (chosenWidth.value = w)}
  />
);

/** 抄録の見出し。訳文があれば原文と切り替え、なければ翻訳するボタンを付ける。 */
export function AbstractTitle(props: {
  source: string;
  translated: string | null;
  /** 訳し終わったとき。 */
  onText: (text: string) => Promise<unknown>;
}) {
  const { source, translated, onText } = props;
  const [working, setWorking] = useState(false);
  const translate = async () => {
    setWorking(true);
    abstractOriginal.value = false;
    await attempt(async () => onText(await translateText(source)));
    setWorking(false);
  };
  const button = translated ? (
    <IconButton
      icon="translate"
      on={!abstractOriginal.value}
      tip={abstractOriginal.value ? tr("translate.show") : tr("translate.original")}
      onClick={() => (abstractOriginal.value = !abstractOriginal.value)}
    />
  ) : (
    canTranslate.value &&
    isEnglish(source) && (
      <IconButton icon="translate" tip={tr("translate.run")} onClick={() => void translate()} />
    )
  );
  return (
    <FieldTitle
      action={working ? <span class="working">{tr("translate.working")}</span> : button}
    >
      {tr("paper.abstract")}
    </FieldTitle>
  );
}

/** 著者名。2行に収まらなければ、続きを畳んでおく。 */
function Authors({ names }: { names: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [long, setLong] = useState(false);
  useLayoutEffect(() => {
    // 全て出している間は、測っても分からない
    if (open) return;
    const el = ref.current!;
    const measure = () => setLong(el.scrollHeight > el.clientHeight + 1);
    measure();
    const resized = new ResizeObserver(measure);
    resized.observe(el);
    return () => resized.disconnect();
  }, [names, open]);
  return (
    <div class="authors">
      <div ref={ref} class={open ? "" : "two-lines"}>
        {names}
      </div>
      {long && (
        <IconButton small aria-expanded={open} onClick={() => setOpen(!open)}>
          <Icon small name={open ? "chevronDown" : "chevronRight"} />
        </IconButton>
      )}
    </div>
  );
}

function dateText(date: PartialDate | undefined): string {
  if (!date) return "";
  const two = (v: number) => String(v).padStart(2, "0");
  const rest = [date.month, date.day].filter((v) => v !== undefined && v !== null);
  return [date.year, ...rest.map((v) => two(v!))].join("-");
}

function Retraction({ biblio: { retraction: r } }: Paper) {
  if (!r) return null;
  const text = r.date
    ? tr("retraction.note_date", { date: dateText(r.date) })
    : tr("retraction.note");
  return (
    <div class="retraction danger">
      {r.doi ? (
        <a href={`https://doi.org/${encodeURI(r.doi)}`} target="_blank" rel="noreferrer">
          {text}
        </a>
      ) : (
        text
      )}
    </div>
  );
}

const Link = ({ name, value, base }: { name: string; value?: string; base: string }) =>
  value ? (
    <div class="truncate">
      <a href={base + encodeURI(value)} target="_blank" rel="noreferrer">
        {name} {value}
      </a>
    </div>
  ) : null;

const byPlace = (x: Annotation, y: Annotation) =>
  x.page - y.page || x.created_at.localeCompare(y.created_at);

export function Detail() {
  const d = detail.value;
  const [label, setLabel] = useState("");
  if (!d) return <div class="detail" />;
  const { paper, title_ja, abstract_ja } = d;
  const { id, biblio: b } = paper;
  const files = activeFiles(paper);
  // 補足資料がなければ、本文であることは書かなくても分かる
  const named = files.some((f) => f.role === "supporting");
  // PDFを開いている間は、注釈はページの横に出ている
  const notes = active.value
    ? []
    : d.notes
        .filter((a) => !a.deleted_at && a.note?.trim() && files.some((f) => f.id === a.file_id))
        .sort(byPlace);
  const waiting = d.notes.filter((a) => !a.deleted_at && a.waiting_for).sort(byPlace);
  return (
    <div class="detail" key={id}>
      <section class="card">
        <div class="detail-actions">
          <IconButton
            class="mark-button"
            tip={tr("mark.change")}
            onClick={(e) =>
              (menu.value = { type: "marks", ids: [id], x: e.clientX, y: e.clientY })
            }
          >
            <Marks ids={paper.mark_ids ?? []} later={paper.is_read_later} />
          </IconButton>
          <div class="grow" />
          <IconButton
            icon="quote"
            tip={tr("cite.title")}
            onClick={() => (modal.value = { type: "cite", ids: [id] })}
          />
          <IconButton
            icon="pencil"
            tip={tr("paper.edit")}
            onClick={() => (modal.value = { type: "edit", id })}
          />
        </div>
        <h1>{b.title}</h1>
        {title_ja && <div class="title-ja">{title_ja}</div>}
        <Retraction {...paper} />
        <Authors names={authorNames(b)} />
        <div class="muted">{journalLine(b)}</div>
        <div class="muted">{dateText(b.issued)}</div>
        <Link name="DOI" value={b.doi} base="https://doi.org/" />
        <Link name="PMID" value={b.pmid} base="https://pubmed.ncbi.nlm.nih.gov/" />

        <FieldTitle sub>{tr("label.title")}</FieldTitle>
        {paper.label_ids.map((l) => {
          const found = labels.value.find((x) => x.id === l);
          return (
            found && (
              <div key={l} class="label-line">
                <span class="grow truncate">{found.path.replaceAll("/", " / ")}</span>
                <IconButton
                  icon="x"
                  small
                  tip={tr("label.remove")}
                  onClick={() => (modal.value = { type: "remove_label", papers: [id], label: found })}
                />
              </div>
            )
          );
        })}
        <TextField
          value={label}
          placeholder={tr("label.placeholder")}
          onText={setLabel}
          onEnter={() => {
            if (!label.trim()) return;
            setLabel("");
            void change("add_label", { ids: [id], path: label.trim() });
          }}
        />
      </section>

      <section class="card">
        <Memo key={id} id={id} text={paper.memo?.text ?? ""} />

        {notes.length > 0 && <FieldTitle sub>{tr("reader.notes")}</FieldTitle>}
        {notes.map((a) => (
          <div key={a.id} class="note-line">
            <span style={{ background: a.color }} />
            <div>{a.note}</div>
          </div>
        ))}

        {waiting.length > 0 && (
          <FieldTitle
            sub
            action={
              files.some((f) => f.role === "main") && (
                <Button onClick={() => void attachWaiting(id)}>{tr("note.place")}</Button>
              )
            }
          >
            {tr("note.waiting")}
          </FieldTitle>
        )}
        {waiting.map((a) => (
          <div key={a.id} class="note-line">
            <span style={{ background: a.color }} />
            <div class="muted nowrap">p. {a.page}</div>
            <div class={a.note?.trim() ? "grow" : "grow muted"}>
              {a.note?.trim() ? a.note : tr("note.highlight")}
            </div>
            <IconButton
              icon="x"
              small
              tip={tr("note.delete")}
              onClick={() => (modal.value = { type: "delete_waiting", paper: id, note: a.id })}
            />
          </div>
        ))}
      </section>

      <section class="card">
        <FieldTitle
          action={
            <IconButton
              icon="plus"
              tip={tr("paper.add_file")}
              onClick={() => chooseAttachments(id)}
            />
          }
        >
          {tr("paper.files")}
        </FieldTitle>
        {files.length === 0 && (
          <div class="no-pdf">
            <span class="muted">{tr("paper.no_pdf")}</span>
            {b.doi && <Button onClick={() => void findPdfs([id])}>{tr("pdf.find")}</Button>}
          </div>
        )}
        {files.map((f) => (
          <div key={f.id} class="file-line">
            {named && (
              <span class="muted nowrap">
                {f.role === "main" ? tr("paper.main") : tr("paper.supporting")}
              </span>
            )}
            <button
              type="button"
              class="file"
              onClick={() => void openPaper(id, f.id)}
              onContextMenu={(e) => {
                e.preventDefault();
                menu.value = { type: "file", paper: id, file: f, x: e.clientX, y: e.clientY };
              }}
            >
              {fileName(f.path)}
            </button>
          </div>
        ))}
        {activeAttachments(paper).map((f) => (
          <div key={f.id} class="file-line">
            <button
              type="button"
              class="file"
              onClick={() => void downloadAttachment(id, f)}
              onContextMenu={(e) => {
                e.preventDefault();
                menu.value = { type: "attachment", paper: id, file: f, x: e.clientX, y: e.clientY };
              }}
            >
              {fileName(f.path)}
            </button>
          </div>
        ))}
      </section>

      {(b.abstract || b.keywords) && (
        <section class="card">
          {b.abstract && (
            <>
              <AbstractTitle
                source={b.abstract}
                translated={abstract_ja}
                onText={async (text) => {
                  await saveAbstract(id, b.abstract!, text);
                  await loadDetail();
                }}
              />
              <div>{(!abstractOriginal.value && abstract_ja) || b.abstract}</div>
            </>
          )}
          {b.keywords && (
            <>
              <FieldTitle sub={!!b.abstract}>{tr("paper.keywords")}</FieldTitle>
              <div>{b.keywords.join(", ")}</div>
            </>
          )}
        </section>
      )}
    </div>
  );
}
