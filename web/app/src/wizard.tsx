// Google Driveに接続するための、設定の手順とログイン。

import { signal } from "@preact/signals";
import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { api } from "./api";
import { save, stored, type DriveDraft, type DriveFolder, type DriveSettings } from "./config";
import { HERE } from "./drive";
import { tr } from "./i18n";
import { copy, load, modal, reason, saveText, signInDrive, signingIn } from "./state";
import { Button, Choice, Dialog, FieldTitle, IconButton, Switch, TextField } from "./ui";

const CONSOLE = "https://console.cloud.google.com";
/** 新しく作るフォルダの名前。coreの `FOLDER_NAME` と同じ。 */
const FOLDER_NAME = "PaperLibrary";

/** 手順の途中。秘密の値は入れない。 */
const draft = signal<DriveDraft>(
  stored.driveDraft ?? {
    step: 0,
    client_id: stored.drive?.settings.client_id ?? "",
    done: [],
  },
);

function edit(change: Partial<DriveDraft>) {
  draft.value = { ...draft.value, ...change };
  save({ driveDraft: draft.value });
}

const close = () => {
  signingIn.value?.();
  modal.value = null;
};

function Check(props: { on: boolean; onToggle: () => void; children: ComponentChildren }) {
  return (
    <label class="task">
      <input type="checkbox" checked={props.on} onChange={props.onToggle} />
      <span>{props.children}</span>
    </label>
  );
}

/** 終わったら印を付ける項目。 */
function Task({ id, children }: { id: string; children: ComponentChildren }) {
  const { done } = draft.value;
  const on = done.includes(id);
  return (
    <Check
      on={on}
      onToggle={() => edit({ done: on ? done.filter((d) => d !== id) : [...done, id] })}
    >
      {children}
    </Check>
  );
}

const Open = ({ url, children }: { url: string; children: ComponentChildren }) => (
  <a class="link" href={url} target="_blank" rel="noreferrer">
    {children}
  </a>
);

function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(timer);
  }, [copied]);
  return (
    <IconButton
      icon={copied ? "check" : "copy"}
      tip={tr("drive.copy")}
      onClick={() => void copy(text).then(() => setCopied(true))}
    />
  );
}

const CopyField = ({ text }: { text: string }) => (
  <TextField value={text} onText={() => {}} suffix={<CopyButton text={text} />} />
);

const Project = () => (
  <>
    <Open url={`${CONSOLE}/projectcreate`}>{tr("drive.project_open")}</Open>
    <Task id="project">{tr("drive.project_make")}</Task>
    <Open url={`${CONSOLE}/apis/library/drive.googleapis.com`}>{tr("drive.api_open")}</Open>
    <Task id="api">{tr("drive.api_enable")}</Task>
  </>
);

const Consent = () => (
  <>
    <Open url={`${CONSOLE}/auth/overview`}>{tr("drive.consent_open")}</Open>
    <Task id="external">{tr("drive.consent_external")}</Task>
    <Task id="publish">{tr("drive.consent_publish")}</Task>
    <div class="notice">{tr("drive.consent_note")}</div>
  </>
);

const Client = () => (
  <>
    <Open url={`${CONSOLE}/auth/clients/create`}>{tr("drive.client_open")}</Open>
    <Task id="web">{tr("drive.client_web")}</Task>
    <Task id="origin">{tr("drive.client_origin")}</Task>
    <CopyField text={location.origin} />
    <Task id="redirect">{tr("drive.client_redirect")}</Task>
    <CopyField text={HERE} />
    <Task id="keep">{tr("drive.client_keep")}</Task>
  </>
);

/** クライアントシークレットを保存してあるか。 */
function useSaved(clientId: string) {
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    let current = true;
    void api.hasSecret(clientId.trim()).then((s) => current && setSaved(s));
    return () => {
      current = false;
    };
  }, [clientId]);
  return saved;
}

const STEPS = ["project", "consent", "client", "login"] as const;

export function DriveWizard() {
  const { client_id } = draft.value;
  // 手順の数が違う、前の版の途中から始めたとき
  const step = Math.min(draft.value.step, STEPS.length - 1);
  // シークレットは、`draft` に入れない（保存されるため）
  const [secret, setSecret] = useState("");
  const [settings, setSettings] = useState<DriveSettings>({ client_id });
  const saved = useSaved(client_id);
  const [stay, setStay] = useState(!stored.signInEachTime);
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [folders, setFolders] = useState<DriveFolder[] | null>(null);

  const attempt = async (f: () => Promise<void>) => {
    setFailure(null);
    setBusy(true);
    try {
      await f();
    } catch (e) {
      setFailure(reason(e));
    } finally {
      setBusy(false);
    }
  };
  const open = (folder: DriveFolder, s = settings) => {
    save({ driveDraft: undefined });
    modal.value = null;
    return load({ type: "drive", settings: s, folder });
  };
  const create = async (s = settings) => open((await api.driveFolders(s, true))[0], s);
  const login = () =>
    attempt(async () => {
      const s = { client_id: await api.checkClientId(client_id) };
      if (!(await signInDrive(s, secret.trim() || undefined))) return;
      setSettings(s);
      const found = await api.driveFolders(s, false);
      if (found.length === 0) await create(s);
      else if (found.length === 1) await open(found[0], s);
      else setFolders(found);
    });

  if (folders) {
    return (
      <Dialog title={tr("drive.connect")} width={640} close={close}>
        <div>{tr("drive.choose")}</div>
        <div class="scroll">
          {folders.map((f) => (
            <Choice key={f.id} onClick={() => void open(f)}>
              {f.name}
            </Choice>
          ))}
        </div>
        <div class="small danger">{failure}</div>
        {!folders.some((f) => f.name === FOLDER_NAME) && (
          <div class="buttons">
            <Button disabled={busy} onClick={() => void attempt(() => create())}>
              {tr("drive.create")}
            </Button>
          </div>
        )}
      </Dialog>
    );
  }
  const labels = [
    tr("drive.step_project"),
    tr("drive.step_consent"),
    tr("drive.step_client"),
    tr("drive.step_login"),
  ];
  const cancel = signingIn.value;
  return (
    <Dialog title={tr("drive.connect")} width={640} close={close}>
      <div class="steps">
        {labels.map((label, i) => (
          <Switch key={label} label={`${i + 1}. ${label}`} on={step === i} onClick={() => edit({ step: i })} />
        ))}
      </div>
      <div class="step">
        {STEPS[step] === "project" && <Project />}
        {STEPS[step] === "consent" && <Consent />}
        {STEPS[step] === "client" && <Client />}
        {STEPS[step] === "login" && (
          <>
            <FieldTitle>{tr("drive.client_id")}</FieldTitle>
            <TextField
              value={client_id}
              placeholder="xxxx.apps.googleusercontent.com"
              onText={(text) => edit({ client_id: text })}
            />
            <FieldTitle>{tr("drive.client_secret")}</FieldTitle>
            <TextField
              hidden
              value={secret}
              placeholder={saved ? tr("ai.key_saved") : undefined}
              onText={setSecret}
            />
            <Check
              on={stay}
              onToggle={() => {
                setStay(!stay);
                save({ signInEachTime: stay });
              }}
            >
              {tr("drive.stay")}
            </Check>
            <div class="notice">
              <p>{tr("drive.warning")}</p>
              <p>{tr("drive.mismatch")}</p>
            </div>
          </>
        )}
      </div>
      <div class="small danger">{failure}</div>
      {cancel ? (
        <div class="buttons">
          <span class="grow">{tr("drive.waiting")}</span>
          <Button onClick={cancel}>{tr("common.cancel")}</Button>
        </div>
      ) : (
        <div class="buttons">
          <Button onClick={() => importSettings(setFailure)}>{tr("drive.import")}</Button>
          <span class="grow" />
          <Button disabled={step === 0} onClick={() => edit({ step: step - 1 })}>
            {tr("drive.back")}
          </Button>
          {step < STEPS.length - 1 ? (
            <Button kind="primary" onClick={() => edit({ step: step + 1 })}>
              {tr("drive.next")}
            </Button>
          ) : (
            <Button kind="primary" disabled={!client_id || !(secret || saved) || busy} onClick={() => void login()}>
              {busy ? tr("common.working") : tr("drive.google")}
            </Button>
          )}
        </div>
      )}
    </Dialog>
  );
}

/** ほかの端末で書き出した設定を読んで、ログインの手順に進む。 */
function importSettings(show: (error: string | null) => void) {
  const input = document.createElement("input");
  input.type = "file";
  input.accept = ".json";
  input.onchange = async () => {
    const file = input.files?.[0];
    if (!file) return;
    try {
      const s = await api.importDriveSettings(await file.arrayBuffer());
      edit({
        step: STEPS.length - 1,
        client_id: s.client_id,
      });
      show(null);
    } catch (e) {
      show(reason(e));
    }
  };
  input.click();
}

/** 秘密の値は、もともと持っていないので入らない。 */
export const exportDriveSettings = (settings: DriveSettings) =>
  saveText("papermagi-drive.json", `${JSON.stringify(settings, null, 2)}\n`);
