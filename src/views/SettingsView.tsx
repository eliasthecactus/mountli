import { BookOpen, Bug, Code, Info } from "lucide-react";
import { useEffect, useState } from "react";
import { inApp } from "../lib/engine";
import { bytes } from "../lib/format";
import { links } from "../lib/links";
import { setSettings, setStartsAtLogin, startsAtLogin } from "../lib/store";
import { text } from "../lib/text";
import type { Overview, Theme } from "../lib/types";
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
        </section>
      )}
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
