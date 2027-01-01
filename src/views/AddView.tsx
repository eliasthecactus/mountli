import { ArrowLeft, Cloud, Database, Server } from "lucide-react";
import { choice, choices, type Group } from "../lib/providers";
import { toChoice, toLocations } from "../lib/route";
import { text } from "../lib/text";
import type { Abilities } from "../lib/types";
import { FormView } from "./FormView";

const groups: Group[] = ["clouds", "servers", "buckets"];
export const groupIcons: Record<Group, typeof Cloud> = { clouds: Cloud, servers: Server, buckets: Database };

/** First what kind of storage it is, then how to reach it. */
export function AddView({ chosen, can }: { chosen: string | null; can: Abilities }) {
  const found = chosen ? choice(chosen) : undefined;
  if (found) return <FormView key={found.id} chosen={found} location={null} can={can} />;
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
                .filter((each) => each.group === group)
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
      <p className="hint">{text.add.soon}</p>
    </article>
  );
}
