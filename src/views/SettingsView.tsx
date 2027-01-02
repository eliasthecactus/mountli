import { BookOpen, Bug, Code, Info } from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { inApp, toProblem } from "../lib/engine";
import { bytes } from "../lib/format";
import { type Language, languages } from "../lib/language";
import { links } from "../lib/links";
import { setSettings, setStartsAtLogin, startsAtLogin, writeOut } from "../lib/store";
import { text } from "../lib/text";
import type { Hours, Overview, Settings, Theme } from "../lib/types";
import { Link } from "../ui/Link";
import { Devices } from "./Door";

const themes: Theme[] = ["system", "light", "dark"];
const speeds = [0, 250_000, 500_000, 1_000_000, 2_000_000, 5_000_000, 10_000_000, 25_000_000, 50_000_000];

export function SettingsView({ overview }: { overview: Overview }) {
  const [atLogin, setAtLogin] = useState<boolean | null>(null);
  useEffect(() => void startsAtLogin().then(setAtLogin, () => {}), []);
  return (
    <article className="page">
      <header>
        <h1>{text.settings}</h1>
      </header>
      {overview.can.manage && (
        <fieldset className="choice">
          <legend>{text.appearance}</legend>
          {themes.map((theme) => (
            <label key={theme}>
              <input
                type="radio"
                name="theme"
                checked={overview.settings.theme === theme}
                onChange={() => void setSettings({ theme })}
              />
              {text.themes[theme]}
            </label>
          ))}
        </fieldset>
      )}
      {overview.can.manage && (
        <label className="field">
          <span>{text.language}</span>
          <select
            value={overview.settings.language ?? ""}
            onChange={(event) => void setSettings({ language: (event.target.value || null) as Language | null })}
          >
            <option value="">{text.ownLanguage}</option>
            {Object.entries(languages).map(([each, name]) => (
              <option key={each} value={each} lang={each}>
                {name}
              </option>
            ))}
          </select>
        </label>
      )}
      {atLogin !== null && (
        <label className="check">
          <input
            type="checkbox"
            checked={atLogin}
            onChange={(event) => void setStartsAtLogin(event.target.checked).then(setAtLogin, () => {})}
          />
          {text.atLogin}
        </label>
      )}
      {/* Only the app on a computer knows about the start, and only there are notices of the system. */}
      {atLogin !== null && (
        <label className="check">
          <input
            type="checkbox"
            checked={!overview.settings.quiet}
            onChange={(event) => void setSettings({ quiet: !event.target.checked })}
          />
          {text.notices}
        </label>
      )}
      {/* On an iPhone, another process sends the files, and it does not know about this. */}
      {overview.can.pause && (
        <section>
          <h2>{text.speed.title}</h2>
          <p className="hint">{text.speed.hint}</p>
          <div className="pair">
            {(["upload", "download"] as const).map((way) => (
              <label key={way} className="field">
                <span>{text.speed[way]}</span>
                <select
                  value={overview.settings[way]}
                  onChange={(event) => void setSettings({ [way]: Number(event.target.value) })}
                >
                  {[...new Set([...speeds, overview.settings[way]])]
                    .sort((a, b) => a - b)
                    .map((each) => (
                      <option key={each} value={each}>
                        {each === 0 ? text.speed.none : `${bytes(each)}/s`}
                      </option>
                    ))}
                </select>
              </label>
            ))}
          </div>
          {(overview.settings.upload > 0 || overview.settings.download > 0) && <Times settings={overview.settings} />}
        </section>
      )}
      {(atLogin !== null || !inApp) && overview.can.manage && overview.locations.length > 0 && <Moving />}
      {!inApp && <Devices />}
      <section>
        <h2>{text.about}</h2>
        <ul className="rows">
          <li>
            <Info aria-hidden />
            <span className="names">
              <b>
                {text.version} {overview.version}
              </b>
              <small>{text.licence}</small>
            </span>
          </li>
          <li>
            <BookOpen aria-hidden />
            <Link to={links.documentation}>{text.documentation}</Link>
          </li>
          <li>
            <Code aria-hidden />
            <Link to={links.repository}>{text.source}</Link>
          </li>
          <li>
            <Bug aria-hidden />
            <Link to={links.issues}>{text.report}</Link>
          </li>
        </ul>
      </section>
    </article>
  );
}

const clock = (minutes: number) =>
  `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;

/** When the limits count. */
function Times({ settings }: { settings: Settings }) {
  const { hours } = settings;
  const set = (some: Partial<Hours>) => hours && void setSettings({ hours: { ...hours, ...some } });
  return (
    <>
      <label className="check">
        <input
          type="checkbox"
          checked={hours !== null}
          onChange={(event) =>
            void setSettings({ hours: event.target.checked ? { from: 8 * 60, to: 18 * 60, workdays: true } : null })
          }
        />
        {text.speed.hours}
      </label>
      {hours && (
        <>
          <div className="pair">
            {(["from", "to"] as const).map((end) => (
              <label key={end} className="field">
                <span>{text.speed[end]}</span>
                <input
                  type="time"
                  value={clock(hours[end])}
                  onChange={({ target }) => {
                    const [hour, minute] = target.value.split(":").map(Number);
                    // Empty while somebody is still typing.
                    if (target.value) set({ [end]: hour * 60 + minute });
                  }}
                />
              </label>
            ))}
          </div>
          <label className="check">
            <input
              type="checkbox"
              checked={hours.workdays}
              onChange={(event) => set({ workdays: event.target.checked })}
            />
            {text.speed.workdays}
          </label>
        </>
      )}
    </>
  );
}

/** All locations in a file, for another computer. */
function Moving() {
  const [logins, setLogins] = useState(inApp);
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [says, setSays] = useState<{ text: string; wrong: boolean } | null>(null);
  const write = async (event: FormEvent) => {
    event.preventDefault();
    try {
      const path = await writeOut(logins ? password : undefined);
      setSays(path ? { text: text.moving.written(path), wrong: false } : null);
      setPassword("");
      setAgain("");
    } catch (reason) {
      setSays({ text: toProblem(reason).message, wrong: true });
    }
  };
  const ready = !logins || (password.length >= 10 && password === again);
  return (
    <section>
      <h2>{text.moving.title}</h2>
      <p className="hint">{text.moving.hint}</p>
      <form onSubmit={(event) => void write(event)}>
        {inApp ? (
          <label className="check">
            <input type="checkbox" checked={logins} onChange={(event) => setLogins(event.target.checked)} />
            {text.moving.logins}
          </label>
        ) : (
          <p className="hint">{text.moving.withoutLogins}</p>
        )}
        {logins && (
          <>
            <label className="field">
              <span>{text.moving.password}</span>
              <input
                type="password"
                autoComplete="new-password"
                value={password}
                onChange={(event) => setPassword(event.target.value)}
              />
              <small>{text.moving.passwordHint}</small>
            </label>
            <label className="field">
              <span>{text.moving.again}</span>
              <input
                type="password"
                autoComplete="new-password"
                value={again}
                onChange={(event) => setAgain(event.target.value)}
              />
            </label>
          </>
        )}
        {says && (
          <p className={says.wrong ? "wrong" : "hint"} role={says.wrong ? "alert" : "status"}>
            {says.text}
          </p>
        )}
        <div className="buttons">
          <button type="submit" disabled={!ready}>
            {text.moving.write}
          </button>
        </div>
      </form>
    </section>
  );
}
