import { ArrowLeft, Cloud, Database, Server } from "lucide-react";
import { type ChangeEvent, type FormEvent, useEffect, useState } from "react";
import { type Choice, choice, choices, type Group } from "../lib/providers";
import { toChoice, toDraft, toLocations } from "../lib/route";
import { takeIn, takeOver, useStore } from "../lib/store";
import { text } from "../lib/text";
import type { Abilities, Problem, SignIn } from "../lib/types";
import { FormView } from "./FormView";

const groups: Group[] = ["clouds", "servers", "buckets"];
export const groupIcons: Record<Group, typeof Cloud> = { clouds: Cloud, servers: Server, buckets: Database };

type Props = { chosen: string | null; draft: number | null; can: Abilities; signIn: SignIn };

/** First what kind of storage it is, then how to reach it. */
export function AddView({ chosen, draft, can, signIn }: Props) {
  const drafts = useStore((state) => state.found?.drafts);
  const works = (each: Choice) =>
    (signIn.here || each.browser !== "service") && (can.local || each.provider !== "local");
  const found = chosen ? choice(chosen) : undefined;
  if (found && works(found))
    return (
      <FormView
        key={found.id}
        chosen={found}
        location={null}
        draft={drafts?.find((each) => each.id === draft)}
        can={can}
        signIn={signIn}
      />
    );
  return (
    <article className="page">
      <a className="back" href={toLocations}>
        <ArrowLeft aria-hidden /> {text.back}
      </a>
      <header>
        <h1>{text.add.title}</h1>
        <p>
          {text.add.intro}{" "}
          <button type="button" className="link" onClick={() => document.getElementById("others")?.scrollIntoView()}>
            {text.others.link}
          </button>
        </p>
      </header>
      {groups.map((group) => {
        const Icon = groupIcons[group];
        return (
          <section key={group} className="choices" aria-labelledby={group}>
            <h2 id={group}>{text.add.groups[group]}</h2>
            <ul>
              {choices
                .filter((each) => each.group === group && works(each))
                .map((each) => (
                  <li key={each.id}>
                    <a href={toChoice(each.id)}>
                      <Icon aria-hidden /> {each.name}
                    </a>
                  </li>
                ))}
            </ul>
          </section>
        );
      })}
      {!signIn.here && <p className="hint">{text.add.elsewhere}</p>}
      <Others works={works} />
    </article>
  );
}

/** The file of another Mountli. Only if the logins are in it, somebody has to say something. */
function Whole({ file }: { file: string }) {
  const [answer, setAnswer] = useState<number | Problem | null>(null);
  const [password, setPassword] = useState("");
  useEffect(() => void takeIn(file).then(setAnswer), [file]);
  if (answer === null) return null;
  if (typeof answer === "number") return <p>{text.moving.added(answer)}</p>;
  if (!answer.code.startsWith("file-password"))
    return (
      <p className="wrong" role="alert">
        {answer.message}
      </p>
    );
  const send = (event: FormEvent) => {
    event.preventDefault();
    void takeIn(file, password).then(setAnswer);
  };
  return (
    <form className="notice" onSubmit={send}>
      <b>{text.moving.locked}</b>
      <label className="field">
        <span>{text.moving.password}</span>
        <input
          type="password"
          autoComplete="off"
          value={password}
          onChange={(event) => setPassword(event.target.value)}
        />
      </label>
      {answer.code !== "file-password" && (
        <p className="wrong" role="alert">
          {answer.message}
        </p>
      )}
      <div className="buttons">
        <button type="submit" className="main" disabled={!password}>
          {text.moving.read}
        </button>
      </div>
    </form>
  );
}

/** Takes over what Cyberduck, Mountain Duck or rclone know already. */
function Others({ works }: { works: (each: Choice) => boolean }) {
  const found = useStore((state) => state.found);
  const change = (event: ChangeEvent<HTMLInputElement>) => {
    void takeOver([...(event.target.files ?? [])]);
    // The same file can be chosen again.
    event.target.value = "";
  };
  return (
    <section className="choices" aria-labelledby="others">
      <h2 id="others">{text.others.title}</h2>
      <p className="hint">{text.others.hint}</p>
      <div className="buttons">
        <label>
          {text.others.choose}
          <input type="file" multiple onChange={change} />
        </label>
      </div>
      {found && (
        <div aria-live="polite">
          {found.whole.map((file) => (
            <Whole key={file} file={file} />
          ))}
          {found.drafts.length > 0 && <p>{text.others.found}</p>}
          <ul>
            {found.drafts.map((each) => {
              const kind = choice(each.choice);
              if (!kind || !works(kind)) return null;
              const Icon = groupIcons[kind.group];
              return (
                <li key={each.id}>
                  <a href={toDraft(each.choice, each.id)}>
                    <Icon aria-hidden />
                    <span>
                      {each.name} <small>{kind.name}</small>
                    </span>
                  </a>
                </li>
              );
            })}
          </ul>
          {found.left.map(({ name, why }) => (
            <p key={name} className="hint">
              {name}: {why}
            </p>
          ))}
        </div>
      )}
    </section>
  );
}
