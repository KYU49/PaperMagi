// Google Driveに接続するための、設定の手順とログイン。

import proxyCode from "virtual:oauth-proxy";
import { signal } from "@preact/signals";
import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { api } from "./api";
import { save, stored, type DriveDraft, type DriveFolder, type DriveSettings } from "./config";
import { HERE, redirectUri } from "./drive";
import { tr } from "./i18n";
import { copy, load, modal, reason, saveText, signInDrive, signingIn } from "./state";
import { Button, Choice, Dialog, FieldTitle, Icon, IconButton, Switch, TextField } from "./ui";
import type { WorkerState } from "./worker/drive";

const CONSOLE = "https://console.cloud.google.com";
const REPOSITORY = "https://github.com/KYU49/PaperMagi";
const DEPLOY = `https://deploy.workers.cloudflare.com/?url=${REPOSITORY}/tree/main/workers/oauth-proxy`;
const CLOUDFLARE = "https://dash.cloudflare.com/?to=/:account/workers-and-pages/create";
/** 新しく作るフォルダの名前。coreの `FOLDER_NAME` と同じ。 */
const FOLDER_NAME = "PaperLibrary";
/** 入力が止まってから確かめるまでの時間（ミリ秒）。 */
const TYPING = 400;

/** 手順の途中。秘密の値は入れない。 */
const draft = signal<DriveDraft>(
  stored.driveDraft ?? {
    step: 0,
    simple: Boolean(stored.drive && !stored.drive.settings.worker_url),
    worker_url: stored.drive?.settings.worker_url ?? "",
    client_id: stored.drive?.settings.client_id ?? "",
    done: [],
  },
);

function edit(change: Partial<DriveDraft>) {
  draft.value = { ...draft.value, ...change };
  save({ driveDraft: draft.value });
}

/** Workerに登録してもらう、暗号化の鍵。ここには保存しない。 */
const cookieSecret = [...crypto.getRandomValues(new Uint8Array(32))]
  .map((b) => b.toString(16).padStart(2, "0"))
  .join("");

const close = () => {
  signingIn.value?.();
  modal.value = null;
};

/** 終わったら印を付ける項目。 */
function Task({ id, children }: { id: string; children: ComponentChildren }) {
  const { done } = draft.value;
  const on = done.includes(id);
  return (
    <label class="task">
      <input
        type="checkbox"
        checked={on}
        onChange={() => edit({ done: on ? done.filter((d) => d !== id) : [...done, id] })}
      />
      <span>{children}</span>
    </label>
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

function Proxy({ error }: { error: string | null }) {
  const { simple, worker_url } = draft.value;
  return (
    <>
      <div class="wrap">
        <Switch
          label={tr("drive.worker_use")}
          on={!simple}
          onClick={() => edit({ simple: false })}
        />
        <Switch label={tr("drive.worker_skip")} on={simple} onClick={() => edit({ simple: true })} />
      </div>
      {!simple && (
        <>
          <div>{tr("drive.worker_about")}</div>
          <Open url={DEPLOY}>{tr("drive.worker_deploy")}</Open>
          <div class="notice">
            {tr("drive.worker_manual")}
            <div class="wrap">
              <Button onClick={() => void copy(proxyCode)}>{tr("drive.worker_code")}</Button>
              <Button onClick={() => window.open(CLOUDFLARE, "_blank", "noreferrer")}>
                {tr("drive.worker_open")}
              </Button>
            </div>
          </div>
          <FieldTitle>{tr("drive.worker_url")}</FieldTitle>
          <TextField
            value={worker_url}
            placeholder="https://papermagi-oauth-proxy.example.workers.dev"
            onText={(text) => edit({ worker_url: text })}
          />
          <div class="small danger">{worker_url && error}</div>
        </>
      )}
    </>
  );
}

function Client({ settings }: { settings: DriveSettings | null }) {
  const { simple } = draft.value;
  return (
    <>
      <Open url={`${CONSOLE}/auth/clients/create`}>{tr("drive.client_open")}</Open>
      <Task id="web">{tr("drive.client_web")}</Task>
      {simple && (
        <>
          <Task id="origin">{tr("drive.client_origin")}</Task>
          <CopyField text={location.origin} />
        </>
      )}
      <Task id="redirect">{tr("drive.client_redirect")}</Task>
      {simple ? (
        <CopyField text={HERE} />
      ) : settings ? (
        <CopyField text={redirectUri(settings)} />
      ) : (
        <div class="notice">{tr("drive.client_need_url")}</div>
      )}
      <Task id="keep">{simple ? tr("drive.client_keep_id") : tr("drive.client_keep")}</Task>
    </>
  );
}

/** Workerに登録する4つの値。登録したものには印が付く。 */
function Secrets({ settings }: { settings: DriveSettings | null }) {
  const [state, setState] = useState<WorkerState | null>();
  const url = settings?.worker_url;
  useEffect(() => {
    if (!url) return;
    let current = true;
    const check = () => void api.askWorker(url).then((s) => current && setState(s));
    check();
    // Cloudflareの画面から戻ってきたとき
    window.addEventListener("focus", check);
    return () => {
      current = false;
      window.removeEventListener("focus", check);
    };
  }, [url]);
  if (!url) return <div class="notice">{tr("drive.client_need_url")}</div>;
  const rows: [name: string, what: ComponentChildren][] = [
    ["GOOGLE_CLIENT_ID", tr("drive.secret_client_id")],
    ["GOOGLE_CLIENT_SECRET", tr("drive.secret_client_secret")],
    ["ALLOWED_ORIGIN", <CopyField key="origin" text={location.origin} />],
    ["COOKIE_SECRET", <CopyField key="secret" text={cookieSecret} />],
  ];
  const wrongOrigin = state && !state.missing.includes("ALLOWED_ORIGIN") && !state.origin;
  return (
    <>
      <div>{tr("drive.secrets")}</div>
      <div class="secrets">
        {rows.map(([name, what]) => (
          <div key={name} class="task">
            <span class="icon">{state && !state.missing.includes(name) && <Icon name="check" />}</span>
            <code>{name}</code>
            <div class="grow">{what}</div>
          </div>
        ))}
      </div>
      {state === null && <div class="danger">{tr("drive.worker_missing")}</div>}
      {wrongOrigin && <div class="danger">{tr("drive_error.origin")}</div>}
    </>
  );
}

const STEPS = ["project", "consent", "worker", "client", "login"] as const;

/** 入力した値を確かめて、接続に使う設定にする。 */
function useSettings(): { settings: DriveSettings | null; error: string | null } {
  const { simple, worker_url, client_id } = draft.value;
  const [result, setResult] = useState<{ settings: DriveSettings | null; error: string | null }>({
    settings: null,
    error: null,
  });
  useEffect(() => {
    let current = true;
    const show = (settings: DriveSettings | null, error: string | null) =>
      current && setResult({ settings, error });
    const timer = setTimeout(() => {
      const check = simple ? api.checkClientId(client_id) : api.checkWorkerUrl(worker_url);
      check.then(
        (value) => show(simple ? { client_id: value } : { worker_url: value }, null),
        (e) => show(null, reason(e)),
      );
    }, TYPING);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [simple, worker_url, client_id]);
  return result;
}

export function DriveWizard() {
  const { step, simple, client_id } = draft.value;
  const { settings, error } = useSettings();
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
  const open = (folder: DriveFolder) => {
    save({ driveDraft: undefined });
    modal.value = null;
    return load({ type: "drive", settings: settings!, folder });
  };
  const create = async () => open((await api.driveFolders(settings!, true))[0]);
  const login = () =>
    attempt(async () => {
      if (!(await signInDrive(settings!))) return;
      const found = await api.driveFolders(settings!, false);
      if (found.length === 0) await create();
      else if (found.length === 1) await open(found[0]);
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
            <Button disabled={busy} onClick={() => void attempt(create)}>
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
    tr("drive.step_worker"),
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
        {STEPS[step] === "worker" && <Proxy error={error} />}
        {STEPS[step] === "client" && <Client settings={settings} />}
        {STEPS[step] === "login" && (
          <>
            {simple ? (
              <>
                <FieldTitle>{tr("drive.client_id")}</FieldTitle>
                <TextField
                  value={client_id}
                  placeholder="xxxx.apps.googleusercontent.com"
                  onText={(text) => edit({ client_id: text })}
                />
                <div class="small danger">{client_id && error}</div>
              </>
            ) : (
              <Secrets settings={settings} />
            )}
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
            <Button kind="primary" disabled={!settings || busy} onClick={() => void login()}>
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
        simple: !s.worker_url,
        worker_url: s.worker_url ?? "",
        client_id: s.client_id ?? "",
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
