import { Folders, Settings } from "lucide-react";
import { useNarrow } from "./lib/narrow";
import { forEditing } from "./lib/providers";
import { toLocations, toSettings } from "./lib/route";
import { useStore } from "./lib/store";
import { text } from "./lib/text";
import { AddView } from "./views/AddView";
import { FormView } from "./views/FormView";
import { Locations } from "./views/Locations";
import { LocationView } from "./views/LocationView";
import { SettingsView } from "./views/SettingsView";
import { Welcome } from "./views/Welcome";

export function App() {
  const { overview, problem, route } = useStore();
  const narrow = useNarrow();
  if (problem?.code === "locked") return <Locked />;
  if (!overview) return problem ? <Message title={text.problem} body={problem.message} /> : null;

  const { locations } = overview;
  const settings = route.page === "settings";
  const id = route.page === "locations" || route.page === "edit" ? route.id : null;
  const chosen = locations.find((location) => location.id === id);
  // A computer has room for the list and a location, so it shows the first one. A phone starts with the list.
  const shown = route.page !== "locations" || narrow ? chosen : (chosen ?? locations[0]);
  const choice = chosen && forEditing(chosen.provider);
  const list = <Locations overview={overview} shown={shown?.id ?? null} narrow={narrow} />;

  return (
    <div className="app">
      {!narrow && (
        <aside>
          {list}
          <a className="location" href={toSettings} aria-current={settings ? "page" : undefined}>
            <Settings aria-hidden /> {text.settings}
          </a>
        </aside>
      )}
      {/* A page of its own for each address, so that it starts at the top. */}
      <main key={JSON.stringify(route)}>
        {problem && <p className="problem">{problem.message}</p>}
        {settings ? (
          <SettingsView overview={overview} />
        ) : route.page === "add" ? (
          <AddView chosen={route.choice} draft={route.draft} can={overview.can} signIn={overview.signIn} />
        ) : route.page === "edit" && choice ? (
          <FormView key={chosen.id} chosen={choice} location={chosen} can={overview.can} signIn={overview.signIn} />
        ) : shown ? (
          <LocationView key={shown.id} location={shown} can={overview.can} narrow={narrow} />
        ) : locations.length ? (
          list
        ) : (
          <Welcome />
        )}
      </main>
      {narrow && (
        <nav aria-label={text.app}>
          <a href={toLocations} aria-current={settings ? undefined : "page"}>
            <Folders aria-hidden /> {text.locations}
          </a>
          <a href={toSettings} aria-current={settings ? "page" : undefined}>
            <Settings aria-hidden /> {text.settings}
          </a>
        </nav>
      )}
    </div>
  );
}

function Message({ title, body, command }: { title: string; body: string; command?: string }) {
  return (
    <main className="message">
      <h1>{title}</h1>
      <p>{body}</p>
      {command && <code>{command}</code>}
    </main>
  );
}

const Locked = () => <Message title={text.locked.title} body={text.locked.body} command="mountli serve" />;
