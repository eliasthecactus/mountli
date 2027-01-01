// Starts the real app in a running emulator, adds a location in its window, and looks for it where other apps do: at
// the documents provider. Needs mountli-testserver on 127.0.0.1:8718 and an APK that was built with --debug.
//   node tests/smoke/android.mjs app.apk

import { execFileSync } from "node:child_process";
import { setTimeout as sleep } from "node:timers/promises";

const app = "ch.benavo.mountli";
const documents = `content://${app}.files`;
const server = "127.0.0.1:8718";
/** The same server, as the emulator sees it. */
const address = "http://10.0.2.2:8718";

const adb = (...words) => execFileSync("adb", words, { encoding: "utf8" });
const shell = (command) => adb("shell", command);
const query = (path, columns) => shell(`content query --uri '${documents}/${path}' --projection ${columns}`);
const running = () => shell(`pidof ${app} || true`).trim();
const pages = () => adb("logcat", "-d", "-s", "RustStdoutStderr").split("interface ready").length - 1;

async function eventually(what, work) {
  const end = Date.now() + 60_000;
  while (Date.now() < end) {
    const answer = await work();
    if (answer) return answer;
    await sleep(500);
  }
  throw new Error(`Not within a minute: ${what}`);
}

/** Calls the engine from the window, as the interface does. */
async function call(name, params) {
  adb("forward", "tcp:9222", `localabstract:webview_devtools_remote_${running()}`);
  const [page] = await (await fetch("http://127.0.0.1:9222/json")).json();
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => Object.assign(socket, { onopen: resolve, onerror: reject }));
  const answer = new Promise((resolve) => {
    socket.onmessage = ({ data }) => resolve(JSON.parse(data));
  });
  const expression = `window.__TAURI_INTERNALS__.invoke("call", ${JSON.stringify({ name, params })})`;
  const what = { expression, awaitPromise: true, returnByValue: true };
  socket.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: what }));
  const { result } = await answer;
  socket.close();
  if (!result || result.exceptionDetails) throw new Error(`${name}: ${JSON.stringify(result)}`);
  return result.result.value;
}

async function run() {
  // Right after its start, the emulator closes its connection once more.
  await eventually("a connection as root", () => {
    try {
      adb("root");
      return true;
    } catch {
      return false;
    }
  });
  adb("wait-for-device");
  adb("install", "-r", process.argv[2]);
  shell(`pm clear ${app}`);
  shell(`setprop wrap.${app} MOUNTLI_LOG=info`);
  adb("logcat", "-c");

  // The provider comes first, and there is no window yet.
  await eventually("an empty list of locations", () => query("root", "title").includes("No result found"));
  const before = running();
  shell(`am start -W -n ${app}/.MainActivity`);
  await eventually("the first page", () => pages() === 1);
  // The bars of the system are above and below the page, and not on top of it.
  const views = shell(`dumpsys activity ${app}/.MainActivity`);
  const [, top, bottom] = views.match(/RustWebView\{\S+ \S+ \S+ \d+,(\d+)-\d+,(\d+)/);
  const [, height] = shell("wm size").match(/x(\d+)/);
  if (top === "0" || bottom === height) throw new Error(`The page goes from ${top} to ${bottom} of ${height}.`);

  const options = { address };
  await call("location.add", { form: { name: "Smoke", provider: "webdav", options } });
  const row = await eventually("the location in the list", () =>
    query("root", "title:document_id").match(/title=Smoke, document_id=(\S+)/),
  );
  const children = (id) => query(`document/${encodeURIComponent(id)}/children`, "_display_name:document_id");
  const notes = children(row[1]).match(/_display_name=Notes, document_id=(\S+)/);
  const file = children(notes[1]).match(/_display_name=Deep.txt, document_id=(\S+)/);

  shell(`printf 'from the emulator' | content write --uri '${documents}/document/${encodeURIComponent(file[1])}'`);
  await eventually("the change on the server", async () =>
    (await (await fetch(`http://${server}/Notes/Deep.txt`)).text()).startsWith("from the emulator"),
  );

  // Without a window the provider goes on, and the next window finds the same engine.
  shell("input keyevent KEYCODE_BACK");
  await sleep(2_000);
  if (!query("root", "title").includes("Smoke")) throw new Error("The location is gone without a window.");
  shell(`am start -W -n ${app}/.MainActivity`);
  await eventually("a second window", () => pages() === 2);
  if (running() !== before) throw new Error("The window and the provider are not in the same process.");
}

try {
  await run();
  console.log("The app starts, and its locations are there for other apps.");
} catch (error) {
  console.error(adb("logcat", "-d", "-t", "400"));
  console.error(error);
  process.exitCode = 1;
}
