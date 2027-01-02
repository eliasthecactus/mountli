// Every word of the interface, apart from the forms in `providers.ts`. The other languages have the same shape.

import { ago, bytes } from "../format";
import type { Activity, Location, Place } from "../types";

const files = (count: number) => (count === 1 ? "1 file" : `${count} files`);
const changes = (count: number) => (count === 1 ? "1 change" : `${count} changes`);
const waits = (count: number) => `${changes(count)} ${count === 1 ? "waits" : "wait"}`;

/** What the two dots mean, for people who hear the interface instead of seeing it. */
const places: Record<Place, string> = {
  both: "Saved in both places",
  sending: "On its way to the server",
  server: "Only on the server",
  conflict: "Changed in two places",
  unreachable: "Server not reachable",
};

function summary(location: Location): string {
  if (location.paused) return "Not connected";
  if (location.problem) return "Needs your attention";
  switch (location.place) {
    case "both":
      return "Everything is saved";
    case "sending":
      if (location.waiting.saving) return `${waits(location.waiting.changes)} for Wi-Fi`;
      return `${changes(location.waiting.changes)} on ${location.waiting.changes === 1 ? "its" : "their"} way`;
    case "server":
      return "Everything is on the server";
    case "conflict":
      return `${files(location.conflicts.length)} changed in two places`;
    case "unreachable":
      return "Not reachable";
  }
}

function detail(location: Location, now?: number): string {
  if (location.paused) return "The folder is not there until you connect it again. Changes stay on this device.";
  switch (location.place) {
    case "both":
      return "Nothing is waiting.";
    case "sending":
      if (location.waiting.saving) return "This network may cost money. What you open still comes.";
      return `${location.waiting.bytes ? `${bytes(location.waiting.bytes)} left. ` : ""}You can close the window.`;
    case "server":
      return "Files are fetched when you open them.";
    case "conflict":
      return "Both versions are kept. Decide when you have time.";
    case "unreachable": {
      const since = location.unreachableSince === null ? "" : `Last seen ${ago(location.unreachableSince, now)}. `;
      const waiting = location.waiting.changes ? `${waits(location.waiting.changes)} on this device. ` : "";
      return `${since}${waiting}Mountli tries again by itself.`;
    }
  }
}

function happened(activity: Activity, now?: number): string {
  switch (activity.event) {
    case "sending":
      return `Going to the server, ${activity.percent} %`;
    case "queued":
      return `Next, ${bytes(activity.bytes)}`;
    case "saved":
      return `${activity.files > 1 ? `${files(activity.files)} saved` : "Saved"} ${ago(activity.at, now)}`;
    case "opened":
      return `Opened ${ago(activity.at, now)}`;
    case "listed":
      return `${bytes(activity.bytes)}, only on the server`;
    case "changed":
      return "Changed here and on the server";
    case "held":
      return "Waits for the server";
  }
}

const text = {
  app: "Mountli",
  locations: "Locations",
  settings: "Settings",
  back: "Back",
  readOnly: "Read only",
  activity: "Activity",
  onThisDevice: "On this device",
  used: (used: number, limit: number) => `${bytes(used)} of at most ${bytes(limit)}`,
  free: (left: number) => `${bytes(left)} free`,
  usedHint: "Older files make room by themselves, once they are saved",
  add: {
    title: "Add a location",
    intro: "Where are your files?",
    groups: { servers: "Servers", clouds: "Clouds", buckets: "Buckets" },
    elsewhere:
      "Dropbox, Google Drive, OneDrive and SharePoint can only be added in the Mountli app on a computer, because the browser has to find its way back after the login.",
    name: "Name",
    nameHint: "The folder on this device gets this name.",
    optional: "optional",
    unchanged: "Unchanged",
    more: "More",
    never: "Never upload",
    neverHint:
      "Names of files and folders, one on each line. They stay on this device. A * stands for any text. What is on the server already is not affected.",
    everything: "Keep everything on this device, also what nobody has opened yet. This is a second copy of all files.",
    saveMoney: "Save mobile data. Changes wait for Wi-Fi or a cable, and only what you open is fetched.",
    photos: "Bring the photos and videos of this phone here, also those from before. Nothing is ever deleted.",
    photosFolder: "Folder for the photos",
    photosHint: "Each month gets a folder of its own in there.",
    photosDenied: "Android does not let Mountli see the photos of this phone.",
    photosAllow: "Allow it",
    readOnly: "Read only. Mountli never changes anything on the server.",
    space: "Space on this device",
    spaceHint: "For files that you have opened. Changes and files you keep are not counted.",
    connect: "Connect",
    connecting: "Trying to connect…",
    save: "Save",
    cancel: "Cancel",
    change: "Change the location",
    key: {
      title: "Is this the right server?",
      body: "It shows this key. Compare it with the one that the person who runs the server gave you. Mountli remembers it and stops if it ever changes.",
      yes: "Yes, connect",
    },
    vault: {
      title: "Create an encrypted folder?",
      body: "This folder is empty. Mountli can encrypt everything that you put into it from now on. Without the password, nobody can open these files again, and nobody can bring it back.",
      again: "The same password once more",
      yes: "Create it",
    },
    /** In this format, nobody can look up whether a password is right as long as there is nothing. */
    rclone: {
      title: "Use these passwords from now on?",
      body: "There is nothing encrypted in this folder. If there should be, check its name first. Mountli cannot tell whether your passwords are the same as in rclone, and everything that you put into this folder will be encrypted with them. Without them, nobody can open these files again, and nobody can bring them back.",
      second: "The second password once more",
      yes: "Use them",
      wrong:
        "Nothing in this folder opens with what you typed. Compare both passwords and the settings of the names with rclone.",
    },
  },
  others: {
    title: "From another program",
    link: "Mountain Duck, Cyberduck or rclone knows them already",
    hint: "Take over bookmarks from Cyberduck and Mountain Duck (.duck), the file rclone.conf, or the file of another Mountli. Nothing is changed there.",
    choose: "Choose files",
    found: "Choose one to complete it and to try whether it works.",
  },
  login: {
    browser: "Sign in with the browser",
    again: "Sign in again",
    byHand: "Use an app password instead",
    byBrowser: "Sign in with the browser instead",
    waiting: "Waiting for your browser…",
    waitingHint: "Confirm the login on the page that has opened. Mountli then goes on by itself.",
    open: "Open the page again",
    signedIn: (user: string | null) => (user ? `Signed in as ${user}.` : "Signed in."),
    ownApp: (name: string) =>
      `Mountli is not registered with ${name} yet, so it needs a key of your own. You create it once, in a few minutes.`,
    how: "Show me how",
  },
  actions: {
    open: "Open the folder",
    edit: "Change",
    pause: "Disconnect",
    resume: "Connect",
    remove: "Remove",
    retry: "Try again",
  },
  removal: {
    title: (name: string) => `Remove ${name}?`,
    body: "The folder disappears from this device. Your files on the server stay as they are.",
    lost: (message: string) => `${message} Remove it anyway?`,
    yes: "Remove",
    anyway: "Remove and lose them",
    no: "Keep it",
  },
  files: {
    tab: "Files",
    top: "Top",
    empty: "This folder is empty.",
    loading: "Asking the server…",
    search: "Search",
    searchHint: "Only folders that were opened before are searched.",
    nothing: "Nothing with this name.",
    keep: "Always keep on this device",
    letGo: "Do not keep it here any longer",
    keeping: "Kept on this device",
    free: "Free up",
    freeHint: "Remove it from this device. It stays on the server",
    earlier: "Earlier versions",
    asking: "Asking the server for earlier versions…",
    none: "The server has no earlier version of this file.",
    restore: "Restore",
    restoring: "Restoring…",
    restored: "Done. The version from before is in the list, in case you want it back.",
    more: "More",
    download: "Download",
    rename: "Rename",
    newName: "New name",
    move: "Move",
    moving: (name: string) => `Where should "${name}" go?`,
    movingHint: "Open the folder that it belongs in.",
    moveHere: "Move it here",
    remove: "Delete",
    removing: (name: string) => `Delete "${name}" on the server as well?`,
    removingFolder: (name: string) => `Delete "${name}" and everything in it, also on the server?`,
    yes: "Delete",
    no: "Keep it",
    cancel: "Cancel",
    save: "Save",
    newFolder: "New folder",
    folderName: "Name of the folder",
    create: "Create",
    close: "Close",
    next: "Next",
    previous: "Previous",
    beginning: "This is only the beginning of the file. Download it to see the rest.",
    unreadable: "The browser cannot show this file.",
  },
  trash: {
    title: "Trash",
    hint: "This was deleted on the server. Restoring puts it back to where it was, and never replaces anything.",
    readOnly: "This was deleted on the server. This location is read only, so nothing can be restored here.",
    empty: "The trash is empty.",
    from: (place: string) => `from ${place}`,
    more: "The server has more than this. Its own website shows everything.",
    toFiles: "Back to the files",
    back: (name: string, place: string) =>
      place === "/" ? `"${name}" is back.` : `"${name}" is back in ${place.slice(1)}.`,
    renamed: (name: string, now: string) => `There is another "${name}" now, so this one came back as "${now}".`,
    problems: {
      absent: "This is not in the trash any more.",
      changed: "Somebody else has changed something at the same moment. Look at the list again.",
      exists: "There is something with this name in the old place. Rename or move that first.",
      full: "There is not enough room on the server.",
      "no-folder": "The folder that it was in is gone. Restore that folder first, or create a new one with its name.",
      "no-trash": 'This server shows no trash. On a Nextcloud, the app "Deleted files" has to be turned on.',
    } as Record<string, string>,
  },
  uploads: {
    title: "Uploads",
    button: "Upload",
    drop: "Let go to upload it here",
    waiting: "Waiting",
    sending: (percent: number) => `${percent} %`,
    exists: "There is a file with this name already.",
    replace: "Replace it",
    both: "Keep both",
    skip: "Skip",
    again: "Try again",
    broken: "The connection was interrupted.",
  },
  door: {
    title: "Sign in",
    password: "Password",
    enter: "Open",
    devices: "Signed in",
    this: "this browser",
    last: (ago: string) => `last seen ${ago}`,
    end: "Sign out",
    endOthers: "Sign out all others",
  },
  conflicts: {
    title: "Changed in two places",
    hint: "The file was changed here and on the server. Both versions are in the folder until you decide.",
    both: "Keep both",
    mine: "Use mine",
    other: "Use the server's",
  },
  deletions: {
    title: (count: number) => `${count} deletions wait for you`,
    hint: "So many at once could be a mistake. Nothing was deleted on the server yet.",
    yes: "Delete them on the server",
    no: "Bring them back",
  },
  refused: "The server does not take these",
  missing: "These should be on this device and cannot be fetched",
  taken: (who: string) => `${who || "Somebody else"} has it open, so it can only be read`,
  shared: {
    title: "Open in two places",
    hint: "If both of you save it, both versions stay. Talk to each other first, and you save yourselves the comparison.",
    who: (name: string, who: string) => `${name}: ${who || "somebody else"} has it open as well`,
  },
  noActivity: "Nothing has happened yet",
  noActivityHint: "Files that you open or change appear here",
  kept: "Always kept on this device",
  keptAll: "Everything is kept on this device",
  keptAllHint: "What is missing comes by itself, also when others add it",
  nothingKept: "Nothing is kept permanently",
  nothingKeptHint: "Files come and go with the space you allow",
  empty: {
    title: "Your servers and cloud storage as ordinary folders",
    body: "Add a server, a cloud or a bucket. Its files appear as a folder on this device, and they are fetched when you open them.",
    add: "Add a location",
    examples: "Show examples",
  },
  examples: { note: "These locations are made up.", hide: "Hide examples" },
  speed: {
    title: "Speed",
    hint: "For all locations together, so that others can use the connection as well.",
    upload: "Upload",
    download: "Download",
    none: "No limit",
    hours: "Only at certain times",
    from: "From",
    to: "Until",
    workdays: "Only from Monday to Friday",
  },
  moving: {
    title: "Another computer",
    hint: "Take all locations with you in one file. The other Mountli reads it under “Add a location”.",
    logins: "With the logins, encrypted with a password",
    password: "Password for the file",
    passwordHint:
      "At least 10 signs. Without it, nobody can read the logins in the file, and nobody can bring it back.",
    again: "The same password once more",
    write: "Save the file",
    written: (path: string) => `Saved: ${path}`,
    withoutLogins: "The logins are not in the file, because they never leave through a browser.",
    locked: "This file needs its password",
    read: "Add the locations",
    added: (count: number) =>
      count === 0
        ? "All locations in this file are here already."
        : `${count === 1 ? "1 location is" : `${count} locations are`} new.`,
  },
  notices: "Tell me when a file was changed in two places, or when something needs me",
  atLogin: "Start Mountli with this computer, so that the folders are always there",
  appearance: "Appearance",
  themes: { system: "Like the system", light: "Light", dark: "Dark" },
  language: "Language",
  ownLanguage: "Like the system",
  about: "About",
  version: "Version",
  licence: "Open source, MIT licence",
  documentation: "Documentation",
  source: "Source code",
  report: "Report a problem",
  problem: "Mountli could not start",
  locked: {
    title: "This page needs its full address",
    body: "Start Mountli again with this command and open the complete address it prints, including the part after the #.",
  },
};

export default { places, summary, detail, happened, text };
