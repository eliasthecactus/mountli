import { ArrowLeft } from "lucide-react";
import { type FormEvent, useId, useState } from "react";
import { bytes } from "../lib/format";
import type { Draft } from "../lib/import";
import { links } from "../lib/links";
import { useLogin } from "../lib/login";
import { type Choice, choice, type Field, keepsLogin, needed, toForm } from "../lib/providers";
import { toAdd, toLocation } from "../lib/route";
import { createVault, save, used } from "../lib/store";
import { text } from "../lib/text";
import type { Abilities, Form, Location, Problem, SignIn } from "../lib/types";
import { Link } from "../ui/Link";
import { askForPhotos, PhotoAccess } from "./PhotoAccess";

const GB = 1_000_000_000;
/** Where the photos of a phone go if nobody wants something else. */
const PHOTOS = "/Photos";
const limits = [1, 5, 10, 20, 50, 100, 500].map((count) => count * GB);

type Props = {
  chosen: Choice;
  location: Location | null;
  /** What another program knows about it. */
  draft?: Draft;
  can: Abilities;
  signIn: SignIn;
};

/** For a new location, and for changing one. Secrets that are known already are not shown, only that they are. */
export function FormView({ chosen, location, draft, can, signIn }: Props) {
  const [typed, setTyped] = useState<Record<string, string>>(() => ({
    ...Object.fromEntries(chosen.fields.flatMap((field) => (field.value ? [[field.name, field.value]] : []))),
    ...location?.options,
    ...draft?.typed,
  }));
  const [name, setName] = useState(location?.name ?? draft?.name ?? "");
  const [readOnly, setReadOnly] = useState(location?.readOnly ?? false);
  const [everything, setEverything] = useState(location?.everything ?? false);
  const [never, setNever] = useState((location?.never ?? []).join("\n"));
  const [saveMoney, setSaveMoney] = useState(location?.saveMoney ?? false);
  const [photos, setPhotos] = useState(location?.photos || null);
  const [limit, setLimit] = useState(location?.space.limit ?? 10 * GB);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [repeated, setRepeated] = useState<Record<string, string>>({});
  const back = location ? toLocation(location.id) : toAdd;
  const id = location?.id ?? null;

  // A location of a Nextcloud is changed like every other WebDAV server, and can still sign in on its page.
  const page = (location ? choice(location.options.preset ?? "") : undefined)?.browser ?? chosen.browser;
  const inBrowser = page === "server" || (page === "service" && signIn.here);
  const [byHand, setByHand] = useState(!inBrowser || Boolean(draft?.typed.password));
  const fields = needed(chosen, byHand || location !== null, signIn.known, typed, location?.options);
  const known = location !== null && keepsLogin(location.options, typed, chosen);
  const ownApp = fields.some((field) => field.ownApp);
  const login = useLogin((number) => void submit({ login: number }), setProblem);
  const visit = login.visit;
  const first = inBrowser && !byHand && !location && !visit?.done;
  const empty = problem?.code === "vault-empty";
  const ofRclone = typed.vault === "rclone";
  // A password that is stored already was typed twice before.
  const twice: [name: string, label: string][] = [["vaultPassword", text.add.vault.again]];
  if (ofRclone) twice.push(["vaultSalt", text.add.rclone.second]);
  const again = twice.filter(([name]) => typed[name]);

  const words = ofRclone ? text.add.rclone : text.add.vault;

  /** Whether there is an old answer. Whoever types the first password again also says whether there is a second one. */
  function stored(field: Field): boolean {
    const format = location?.options.vault;
    if (field.name === "vaultSalt") return format === "rclone" && !typed.vaultPassword;
    return field.as !== "vault" || Boolean(format);
  }

  function form(more: Record<string, string> = {}): Form {
    const shown = new Set(fields.map((field) => field.name));
    // A question that nobody was asked has no answer. What is stored may have more than this form knows.
    const hidden = chosen.fields.filter((field) => !shown.has(field.name) && (!location || field.when));
    const silent = new Set(hidden.map((field) => field.name));
    const answers = Object.fromEntries(Object.entries(typed).filter(([name]) => !silent.has(name)));
    // What is changed is already complete, so nothing is added to it again.
    const form = toForm(chosen, { ...answers, ...more }, location ? (options) => options : undefined);
    if (location?.options.preset) form.options.preset = location.options.preset;
    return {
      ...form,
      name: name.trim() || chosen.name,
      readOnly,
      limit,
      everything,
      saveMoney,
      photos: photos ?? "",
      never: never.split("\n"),
    };
  }

  async function submit(more: { fingerprint?: string; login?: string; create?: boolean } = {}) {
    setBusy(true);
    setProblem(null);
    setRepeated({});
    const { fingerprint, login = visit?.done ? visit.login : undefined, create } = more;
    const full = { ...form(fingerprint ? { fingerprint } : {}), login };
    // An empty folder of rclone is as good as before, and would only ask the same again.
    const wrong = (create ? await createVault(full, id) : null) ?? (await save(full, id, create && ofRclone));
    if (!wrong && draft) used(draft);
    setProblem(wrong);
    setBusy(false);
  }

  async function begin() {
    setBusy(true);
    setProblem(null);
    await login.begin(form(), id);
    setBusy(false);
  }

  const send = (event: FormEvent) => {
    event.preventDefault();
    void (empty ? submit({ create: true }) : first ? begin() : submit());
  };

  const turn = () => {
    login.end();
    setProblem(null);
    setByHand(!byHand);
  };

  return (
    <article className="page">
      <a className="back" href={back}>
        <ArrowLeft aria-hidden /> {text.back}
      </a>
      <header>
        <h1>{location ? text.add.change : chosen.name}</h1>
        {chosen.note && !location && <p>{chosen.note}</p>}
        {draft?.note && <p>{draft.note}</p>}
        {ownApp && (
          <p>
            {text.login.ownApp(chosen.name)} <Link to={links.ownApp(chosen.id)}>{text.login.how}</Link>
          </p>
        )}
      </header>
      <form onSubmit={send}>
        {fields.map((field) => (
          <Input
            key={field.name}
            field={field}
            known={known && stored(field)}
            value={typed[field.name] ?? ""}
            onChange={(value) => setTyped({ ...typed, [field.name]: value })}
          />
        ))}
        <Input
          field={{ name: "title", label: text.add.name, hint: text.add.nameHint, example: chosen.name, optional: true }}
          known={false}
          value={name}
          onChange={setName}
        />
        {can.limit && !everything && (
          <label className="field">
            <span>{text.add.space}</span>
            <select value={limit} onChange={(event) => setLimit(Number(event.target.value))}>
              {[...new Set([...limits, limit])]
                .sort((a, b) => a - b)
                .map((each) => (
                  <option key={each} value={each}>
                    {bytes(each)}
                  </option>
                ))}
            </select>
            <small>{text.add.spaceHint}</small>
          </label>
        )}
        <Input
          field={{
            name: "never",
            label: text.add.never,
            hint: text.add.neverHint,
            example: "node_modules\n*.iso",
            long: true,
            optional: true,
          }}
          known={false}
          value={never}
          onChange={setNever}
        />
        {can.keep && (
          <label className="check">
            <input type="checkbox" checked={everything} onChange={(event) => setEverything(event.target.checked)} />
            {text.add.everything}
          </label>
        )}
        {can.saveMoney && (
          <label className="check">
            <input type="checkbox" checked={saveMoney} onChange={(event) => setSaveMoney(event.target.checked)} />
            {text.add.saveMoney}
          </label>
        )}
        {can.photos && !readOnly && (
          <label className="check">
            <input
              type="checkbox"
              checked={photos !== null}
              onChange={(event) => {
                setPhotos(event.target.checked ? PHOTOS : null);
                if (event.target.checked) askForPhotos();
              }}
            />
            {text.add.photos}
          </label>
        )}
        {can.photos && !readOnly && photos !== null && (
          <>
            <Input
              field={{ name: "photos", label: text.add.photosFolder, hint: text.add.photosHint, example: PHOTOS }}
              known={false}
              value={photos}
              onChange={setPhotos}
            />
            <PhotoAccess />
          </>
        )}
        <label className="check">
          <input type="checkbox" checked={readOnly} onChange={(event) => setReadOnly(event.target.checked)} />
          {text.add.readOnly}
        </label>
        {problem?.code === "fingerprint" ? (
          <section className="notice" role="alert">
            <b>{text.add.key.title}</b>
            <code>{problem.detail}</code>
            <p>{text.add.key.body}</p>
            <div className="buttons">
              <button type="button" className="main" onClick={() => void submit({ fingerprint: problem.detail ?? "" })}>
                {text.add.key.yes}
              </button>
              <button type="button" onClick={() => setProblem(null)}>
                {text.add.cancel}
              </button>
            </div>
          </section>
        ) : empty ? (
          <section className="notice" role="alert">
            <b>{words.title}</b>
            <p>{words.body}</p>
            {again.map(([name, label]) => (
              <Input
                key={name}
                field={{ name: `${name}Again`, label, secret: true }}
                known={false}
                value={repeated[name] ?? ""}
                onChange={(value) => setRepeated({ ...repeated, [name]: value })}
              />
            ))}
            <div className="buttons">
              <button
                type="submit"
                className="main"
                disabled={busy || again.some(([name]) => repeated[name] !== typed[name])}
              >
                {words.yes}
              </button>
              <button type="button" onClick={() => setProblem(null)}>
                {text.add.cancel}
              </button>
            </div>
          </section>
        ) : visit && !visit.done ? (
          <section className="notice calm" aria-live="polite">
            <b>{text.login.waiting}</b>
            <p>{text.login.waitingHint}</p>
            <div className="buttons">
              <button type="button" onClick={login.openAgain}>
                {text.login.open}
              </button>
              <button type="button" onClick={login.end}>
                {text.add.cancel}
              </button>
            </div>
          </section>
        ) : (
          <>
            {visit && <p aria-live="polite">{text.login.signedIn(visit.user)}</p>}
            {problem && (
              <p className="wrong" role="alert">
                {ofRclone && problem.code === "vault-password" ? text.add.rclone.wrong : problem.message}
              </p>
            )}
            <div className="buttons">
              <button type="submit" className="main" disabled={busy}>
                {busy ? text.add.connecting : first ? text.login.browser : location ? text.add.save : text.add.connect}
              </button>
              {inBrowser && (location || visit) && (
                <button type="button" disabled={busy} onClick={() => void begin()}>
                  {text.login.again}
                </button>
              )}
              {page === "server" && !location && !visit && (
                <button type="button" className="link" disabled={busy} onClick={turn}>
                  {byHand ? text.login.byBrowser : text.login.byHand}
                </button>
              )}
            </div>
          </>
        )}
      </form>
    </article>
  );
}

type InputProps = { field: Field; known: boolean; value: string; onChange: (value: string) => void };

function Input({ field, known, value, onChange }: InputProps) {
  const id = useId();
  const hint = useId();
  const unchanged = known && field.secret;
  const common = {
    id,
    name: field.name,
    value,
    required: !field.optional && !unchanged,
    placeholder: unchanged ? text.add.unchanged : field.example,
    "aria-describedby": field.hint ? hint : undefined,
    autoComplete: "off",
    autoCapitalize: "none",
    autoCorrect: "off",
    spellCheck: false,
  };
  const change = (event: { target: { value: string } }) => onChange(event.target.value);
  return (
    <label className="field" htmlFor={id}>
      <span>
        {field.label}
        {field.optional && <small> ({text.add.optional})</small>}
      </span>
      {field.choices ? (
        <select id={id} name={field.name} value={value} onChange={change}>
          {field.choices.map(([each, label]) => (
            <option key={each} value={each}>
              {label}
            </option>
          ))}
        </select>
      ) : field.long ? (
        <textarea {...common} rows={4} onChange={change} />
      ) : (
        <input {...common} type={field.secret ? "password" : "text"} onChange={change} />
      )}
      {field.hint && <small id={hint}>{field.hint}</small>}
    </label>
  );
}
