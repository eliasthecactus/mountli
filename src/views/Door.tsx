import { Monitor } from "lucide-react";
import { type FormEvent, useCallback, useEffect, useState } from "react";
import { devices, door, endDevice, enter, leave, toProblem } from "../lib/engine";
import { ago } from "../lib/format";
import { text } from "../lib/text";
import type { Device } from "../lib/types";

/** What somebody sees who is not inside yet. */
export function Door() {
  const [password, setPassword] = useState<boolean | null>(null);
  const [wrong, setWrong] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    door().then(
      (found) => setPassword(found.password),
      () => setPassword(false),
    );
  }, []);

  const go = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setBusy(true);
    setWrong(null);
    try {
      await enter(String(new FormData(event.currentTarget).get("password")));
      // Everything starts again, now with a session.
      location.reload();
    } catch (reason) {
      setWrong(toProblem(reason).message);
      setBusy(false);
    }
  };

  if (password === null) return null;
  if (!password) {
    return (
      <main className="message">
        <h1>{text.locked.title}</h1>
        <p>{text.locked.body}</p>
        <code>mountli serve</code>
      </main>
    );
  }
  return (
    <main className="message">
      <img src="/icon.png" alt="" width="56" height="56" />
      <h1>{text.door.title}</h1>
      <form onSubmit={(event) => void go(event)}>
        {/* So that a password manager knows what the password is for. */}
        <input type="text" name="username" autoComplete="username" value="mountli" readOnly hidden />
        <label className="field">
          <span>{text.door.password}</span>
          <input type="password" name="password" autoComplete="current-password" required />
        </label>
        {wrong && (
          <p className="wrong" role="alert">
            {wrong}
          </p>
        )}
        <div className="buttons">
          <button type="submit" className="main" disabled={busy}>
            {text.door.enter}
          </button>
        </div>
      </form>
    </main>
  );
}

/** Every browser that is inside, for the settings. */
export function Devices() {
  const [found, setFound] = useState<Device[]>([]);
  const look = useCallback(() => devices().then(setFound, () => {}), []);
  useEffect(() => void look(), [look]);
  const end = async (device: Device) => {
    if (device.this) {
      await leave();
      location.reload();
    } else {
      await endDevice(device.id);
      await look();
    }
  };
  if (found.length === 0) return null;
  return (
    <section aria-labelledby="devices">
      <h2 id="devices">{text.door.devices}</h2>
      <ul className="rows">
        {found.map((device) => (
          <li key={device.id}>
            <Monitor aria-hidden />
            <span className="names">
              <b>{device.name}</b>
              <small>{device.this ? text.door.this : text.door.last(ago(device.last))}</small>
            </span>
            <button
              type="button"
              className="link"
              aria-label={`${text.door.end}: ${device.name}`}
              onClick={() => void end(device)}
            >
              {text.door.end}
            </button>
          </li>
        ))}
      </ul>
      {found.length > 2 && (
        <button type="button" className="link" onClick={() => void endDevice(null).then(look)}>
          {text.door.endOthers}
        </button>
      )}
    </section>
  );
}
