import { ArrowLeft } from "lucide-react";
import { type FormEvent, useId, useState } from "react";
import { bytes } from "../lib/format";
import { type Choice, type Field, toForm } from "../lib/providers";
import { toAdd, toLocation } from "../lib/route";
import { save } from "../lib/store";
import { text } from "../lib/text";
import type { Abilities, Location, Problem } from "../lib/types";

const GB = 1_000_000_000;
const limits = [1, 5, 10, 20, 50, 100, 500].map((count) => count * GB);

/** For a new location, and for changing one. Secrets that are known already are not shown, only that they are. */
export function FormView({ chosen, location, can }: { chosen: Choice; location: Location | null; can: Abilities }) {
  const [typed, setTyped] = useState<Record<string, string>>(() => ({
    ...Object.fromEntries(chosen.fields.flatMap((field) => (field.value ? [[field.name, field.value]] : []))),
    ...location?.options,
  }));
  const [name, setName] = useState(location?.name ?? "");
  const [readOnly, setReadOnly] = useState(location?.readOnly ?? false);
  const [limit, setLimit] = useState(location?.space.limit ?? 10 * GB);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const back = location ? toLocation(location.id) : toAdd;

  async function submit(fingerprint?: string) {
    setBusy(true);
    setProblem(null);
    const answers = fingerprint ? { ...typed, fingerprint } : typed;
    // What is changed is already complete, so nothing is added to it again.
    const form = toForm(chosen, answers, location ? (options) => options : undefined);
    if (location?.options.preset) form.options.preset = location.options.preset;
    const wrong = await save({ ...form, name: name.trim() || chosen.name, readOnly, limit }, location?.id ?? null);
    setProblem(wrong);
    setBusy(false);
  }

  const send = (event: FormEvent) => {
    event.preventDefault();
    void submit();
  };

  return (
    <article className="page">
      <a className="back" href={back}>
        <ArrowLeft aria-hidden /> {text.back}
      </a>
      <header>
        <h1>{location ? text.add.change : chosen.name}</h1>
        {chosen.note && !location && <p>{chosen.note}</p>}
      </header>
      <form onSubmit={send}>
        {chosen.fields.map((field) => (
          <Input
            key={field.name}
            field={field}
            known={location !== null}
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
        {can.limit && (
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
              <button type="button" className="main" onClick={() => void submit(problem.detail ?? "")}>
                {text.add.key.yes}
              </button>
              <button type="button" onClick={() => setProblem(null)}>
                {text.add.cancel}
              </button>
            </div>
          </section>
        ) : (
          <>
            {problem && (
              <p className="wrong" role="alert">
                {problem.message}
              </p>
            )}
            <div className="buttons">
              <button type="submit" className="main" disabled={busy}>
                {busy ? text.add.connecting : location ? text.add.save : text.add.connect}
              </button>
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
