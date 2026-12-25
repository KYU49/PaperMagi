// 1つの論文の書誌情報、ラベル、メモ。一覧の右の欄と、PDFの右側の両方で使う。

import { useState } from "preact/hooks";
import type { Author, Paper } from "./api";
import { tr } from "./i18n";
import { Marks } from "./list";
import { Memo } from "./memo";
import {
  active,
  activeFiles,
  change,
  detail,
  labels,
  menu,
  modal,
  openPaper,
} from "./state";
import { FieldTitle, IconButton, TextField } from "./ui";

const authorName = (a: Author) => a.literal ?? [a.family, a.given].filter(Boolean).join(" ");

export const fileName = (path: string) => path.split("/").pop() ?? path;

/** 「雑誌 巻(号), ページ」。 */
function journalLine({ biblio: b }: Paper): string {
  let s = b.container_title ?? "";
  if (b.volume) s += ` ${b.volume}`;
  if (b.issue) s += `(${b.issue})`;
  if (b.page) s += `, ${b.page}`;
  return s;
}

function issuedOn({ biblio: { issued } }: Paper): string {
  if (!issued) return "";
  const two = (v: number) => String(v).padStart(2, "0");
  const rest = [issued.month, issued.day].filter((v) => v !== undefined && v !== null);
  return [issued.year, ...rest.map((v) => two(v!))].join("-");
}

const Link = ({ name, value, base }: { name: string; value?: string; base: string }) =>
  value ? (
    <div class="truncate">
      <a href={base + encodeURI(value)} target="_blank" rel="noreferrer">
        {name} {value}
      </a>
    </div>
  ) : null;

export function Detail() {
  const d = detail.value;
  const [label, setLabel] = useState("");
  if (!d) return <div class="detail" />;
  const { paper } = d;
  const { id, biblio: b } = paper;
  const files = activeFiles(paper);
  // 補足資料がなければ、本文であることは書かなくても分かる
  const named = files.some((f) => f.role === "supporting");
  // PDFを開いている間は、注釈はページの横に出ている
  const notes = active.value
    ? []
    : d.notes
        .filter((a) => !a.deleted_at && a.note?.trim() && files.some((f) => f.id === a.file_id))
        .sort((x, y) => x.page - y.page || x.created_at.localeCompare(y.created_at));
  return (
    <div class="detail" key={id}>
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
      <div>{b.authors.map(authorName).join(", ")}</div>
      <div class="muted">{journalLine(paper)}</div>
      <div class="muted">{issuedOn(paper)}</div>
      <Link name="DOI" value={b.doi} base="https://doi.org/" />
      <Link name="PMID" value={b.pmid} base="https://pubmed.ncbi.nlm.nih.gov/" />

      <FieldTitle>{tr("label.title")}</FieldTitle>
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
                onClick={() => (modal.value = { type: "remove_label", paper: id, label: found })}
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

      <Memo key={id} id={id} text={paper.memo?.text ?? ""} />

      {notes.length > 0 && <FieldTitle>{tr("reader.notes")}</FieldTitle>}
      {notes.map((a) => (
        <div key={a.id} class="note-line">
          <span style={{ background: a.color }} />
          <div>{a.note}</div>
        </div>
      ))}

      <FieldTitle>{tr("paper.files")}</FieldTitle>
      {files.length === 0 && <div class="muted">{tr("paper.no_pdf")}</div>}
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

      {b.abstract && (
        <>
          <FieldTitle>{tr("paper.abstract")}</FieldTitle>
          <div>{b.abstract}</div>
        </>
      )}
      {b.keywords && (
        <>
          <FieldTitle>{tr("paper.keywords")}</FieldTitle>
          <div>{b.keywords.join(", ")}</div>
        </>
      )}
    </div>
  );
}
