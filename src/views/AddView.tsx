import { ArrowLeft, Cloud, Database, Server } from "lucide-react";
import { type Choice, choice, choices, type Group } from "../lib/providers";
import { toChoice, toLocations } from "../lib/route";
import { text } from "../lib/text";
import type { Abilities, SignIn } from "../lib/types";
import { FormView } from "./FormView";

const groups: Group[] = ["clouds", "servers", "buckets"];
export const groupIcons: Record<Group, typeof Cloud> = { clouds: Cloud, servers: Server, buckets: Database };

type Props = { chosen: string | null; can: Abilities; signIn: SignIn };

/** First what kind of storage it is, then how to reach it. */
export function AddView({ chosen, can, signIn }: Props) {
  const works = (each: Choice) => signIn.here || each.browser !== "service";
  const found = chosen ? choice(chosen) : undefined;
  if (found && works(found))
    return <FormView key={found.id} chosen={found} location={null} can={can} signIn={signIn} />;
  return (
    <article className="page">
      <a className="back" href={toLocations}>
        <ArrowLeft aria-hidden /> {text.back}
      </a>
      <header>
        <h1>{text.add.title}</h1>
        <p>{text.add.intro}</p>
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
    </article>
  );
}
