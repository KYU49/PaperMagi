// 画面の組み立てと、全体のキー操作。

import "./pixels";
import "./styles.css";
import { effect, signal } from "@preact/signals";
import { render } from "preact";
import { inArtifact } from "./artifact";
import { Languages, Modals } from "./dialogs";
import { save, stored } from "./config";
import { finishLogin } from "./drive";
import { tr } from "./i18n";
import { PaperList } from "./list";
import { Menus } from "./menus";
import { focusSearch, Palette } from "./palette";
import type { Reader } from "./reader/reader";
import { ReaderView } from "./reader/view";
import { renameLabel, Sidebar } from "./sidebar";
import {
  activate,
  active,
  chooseFolder,
  closeTab,
  copyReferences,
  folder,
  labels,
  libraryName,
  modal,
  openFolder,
  openLibrary,
  opening,
  progress,
  palette,
  previous,
  ready,
  scope,
  signedOut,
  signInAgain,
  start,
  status,
  supported,
  tabs,
} from "./state";
import { preparing, titlesProgress, watchTitles } from "./translate";
import { Button, composing, Icon, IconButton, Splitter, Switch } from "./ui";

const sidebarWidth = signal(stored.sidebarWidth ?? 212);
effect(() => save({ sidebarWidth: sidebarWidth.value }));

const welcome = () => {
  if (inArtifact) return tr("artifact.about");
  return supported ? tr("folder.welcome") : tr("web.unsupported");
};

function Welcome() {
  const last = previous.value;
  if (!ready.value) return <div class="welcome" />;
  return (
    <div
      class="welcome"
      onDragOver={(e) => e.preventDefault()}
      onDrop={async (e) => {
        // フォルダをここに落としても開ける
        e.preventDefault();
        const handle = await e.dataTransfer?.items[0]?.getAsFileSystemHandle?.();
        if (handle?.kind === "directory") await openFolder(handle as FileSystemDirectoryHandle);
      }}
    >
      <div class="logo">PaperMagi</div>
      <div class="welcome-text">{welcome()}</div>
      {last && (
        <Button kind="primary" onClick={() => void openLibrary(last)}>
          {tr("web.reopen", { name: libraryName(last) })}
        </Button>
      )}
      {supported && (
        <Button kind={last ? "quiet" : "primary"} onClick={() => void chooseFolder()}>
          {tr("folder.choose")}
        </Button>
      )}
      {!inArtifact && (
        <Button
          kind={last || supported ? "quiet" : "primary"}
          onClick={() => (modal.value = { type: "drive" })}
        >
          {tr("drive.connect")}
        </Button>
      )}
      <Languages />
    </div>
  );
}

const Tabs = () => (
  <div class="tabs">
    <Switch label={tr("list.title")} on={!active.value} onClick={() => activate(null)} />
    {tabs.value.length > 0 && <div class="tab-line" />}
    {tabs.value.map((t) => (
      <div
        key={t.paper}
        class="tab"
        title={t.title.value}
        onMouseDown={(e) => e.button === 1 && e.preventDefault()}
        onAuxClick={(e) => e.button === 1 && void closeTab(t)}
      >
        <Switch label={t.title.value} on={active.value === t} onClick={() => activate(t)} />
        <IconButton icon="x" small tip={tr("reader.close")} onClick={() => void closeTab(t)} />
      </div>
    ))}
  </div>
);

/** 裏で進んでいること。 */
function runningText(): string | null {
  if (preparing.value !== null) {
    return tr("translate.preparing", { percent: Math.floor(preparing.value * 100) });
  }
  if (titlesProgress.value) return tr("translate.titles_running", { ...titlesProgress.value });
  const p = progress.value;
  if (!p) return null;
  return p.all ? tr("folder.reading", { ...p }) : tr("folder.opening");
}

function Status() {
  const now = status.value;
  const s = now?.reader && now.reader !== active.value ? null : now;
  if (signedOut.value && folder.value?.type === "drive" && !modal.value) {
    return (
      <div class="status">
        <div class="popup" role="status">
          <Icon name="circleAlert" />
          <span>{tr("drive_error.expired")}</span>
          <Button kind="primary" onClick={() => void signInAgain()}>
            {tr("drive.sign_in")}
          </Button>
        </div>
      </div>
    );
  }
  const running = opening.value ? null : runningText();
  if (!s && running) {
    return (
      <div class="status">
        <div class="popup" role="status">
          <span>{running}</span>
        </div>
      </div>
    );
  }
  if (!s) return null;
  return (
    <div class="status">
      <div class={s.error ? "popup error" : "popup"} role="status">
        {s.error && <Icon name="circleAlert" />}
        <span>{s.text}</span>
        {s.problems && (
          <Button
            kind="outlined"
            onClick={() => (modal.value = { type: "problems", list: s.problems! })}
          >
            {tr("import.problems")}
          </Button>
        )}
        <IconButton icon="x" tip={tr("reader.close")} onClick={() => (status.value = null)} />
      </div>
    </div>
  );
}

function App() {
  const reader = active.value;
  return (
    <>
      {opening.value ? (
        <div class="welcome muted">{tr("folder.opening")}</div>
      ) : folder.value ? (
        <div class="workspace">
          <Sidebar width={sidebarWidth.value} />
          <Splitter
            side="left"
            size={sidebarWidth.value}
            min={160}
            max={400}
            onSize={(w) => (sidebarWidth.value = w)}
          />
          <main>
            <Tabs />
            {reader ? <ReaderView key={reader.paper} reader={reader} /> : <PaperList />}
          </main>
        </div>
      ) : (
        <Welcome />
      )}
      <Menus />
      <Modals />
      {palette.value && <Palette />}
      <Status />
    </>
  );
}

/** 開いているラベル。論文を読んでいる間は、キーで名前を変えたり消したりしない。 */
function shownLabel() {
  const s = scope.value;
  if (active.value || s.type !== "label") return undefined;
  return labels.value.find((l) => l.id === s.value);
}

/** 読んでいるPDFでの操作。ボタンを押した直後など、フォーカスがページの外にあっても効かせる。 */
function readerKey(reader: Reader, e: KeyboardEvent, key: string): boolean {
  if (e.key === "Escape") {
    reader.clearSelection();
    return true;
  }
  if (!(e.ctrlKey || e.metaKey) || e.shiftKey) return false;
  if (key === "z") {
    reader.undo();
    return true;
  }
  // 書誌情報などで選んだ文字があれば、ブラウザのコピーに任せる
  return key === "c" && !getSelection()?.toString() && reader.copySelection();
}

document.addEventListener("keydown", (e) => {
  if (!folder.value || modal.value || composing(e)) return;
  const key = e.key.toLowerCase();
  const typing = e.target instanceof Element && e.target.closest("input, textarea");
  if (!typing && active.value && readerKey(active.value, e, key)) return e.preventDefault();
  if (e.ctrlKey || e.metaKey) {
    const command = {
      f: focusSearch,
      k: () => (palette.value = true),
      C: copyReferences,
    }[e.shiftKey ? key.toUpperCase() : key];
    if (!command) return;
    e.preventDefault();
    void command();
  } else if (!typing && key === "f2") {
    const label = shownLabel();
    if (label) renameLabel(label.id);
  } else if (!typing && (key === "delete" || (e.metaKey && key === "backspace"))) {
    const label = shownLabel();
    if (label) modal.value = { type: "delete_label", label };
  }
});

// 落とす場所を外したときに、ブラウザがPDFを開いてしまわないようにする
for (const type of ["dragover", "drop"] as const) {
  window.addEventListener(type, (e) => {
    if (e.dataTransfer?.types.includes("Files")) e.preventDefault();
  });
}

window.addEventListener("beforeunload", (e) => {
  if (tabs.value.some((t) => t.unsaved)) e.preventDefault();
});

const root = document.getElementById("app")!;
if (finishLogin()) {
  // ログインの窓。ふつうはすぐに閉じる
  render(<div class="welcome muted">{tr("drive.finished")}</div>, root);
} else {
  render(<App />, root);
  watchTitles();
  void start();
}
