// German as in Switzerland: no "ß", straight quotation marks, and no dashes between words.

import { ago, bytes } from "../format";
import type { Words } from "../text";
import type { Activity, Location, Place } from "../types";

const files = (count: number) => (count === 1 ? "1 Datei" : `${count} Dateien`);
const changes = (count: number) => (count === 1 ? "1 Änderung" : `${count} Änderungen`);
const waits = (count: number) => `${changes(count)} ${count === 1 ? "wartet" : "warten"}`;

const places: Record<Place, string> = {
  both: "An beiden Orten gespeichert",
  sending: "Unterwegs zum Server",
  server: "Nur auf dem Server",
  conflict: "An zwei Orten geändert",
  unreachable: "Server nicht erreichbar",
};

function summary(location: Location): string {
  if (location.paused) return "Nicht verbunden";
  if (location.problem) return "Braucht deine Aufmerksamkeit";
  switch (location.place) {
    case "both":
      return "Alles ist gespeichert";
    case "sending":
      if (location.waiting.saving) return `${waits(location.waiting.changes)} auf WLAN`;
      return `${changes(location.waiting.changes)} unterwegs`;
    case "server":
      return "Alles ist auf dem Server";
    case "conflict":
      return `${files(location.conflicts.length)} an zwei Orten geändert`;
    case "unreachable":
      return "Nicht erreichbar";
  }
}

function detail(location: Location, now?: number): string {
  if (location.paused)
    return "Der Ordner ist erst wieder da, wenn du ihn verbindest. Änderungen bleiben auf diesem Gerät.";
  switch (location.place) {
    case "both":
      return "Nichts wartet.";
    case "sending":
      if (location.waiting.saving) return "Dieses Netz kann etwas kosten. Was du öffnest, kommt trotzdem.";
      return `${location.waiting.bytes ? `Noch ${bytes(location.waiting.bytes)}. ` : ""}Du kannst das Fenster schliessen.`;
    case "server":
      return "Dateien werden geholt, wenn du sie öffnest.";
    case "conflict":
      return "Beide Versionen bleiben. Entscheide, wenn du Zeit hast.";
    case "unreachable": {
      const since =
        location.unreachableSince === null ? "" : `Zuletzt gesehen: ${ago(location.unreachableSince, now)}. `;
      const waiting = location.waiting.changes ? `${waits(location.waiting.changes)} auf diesem Gerät. ` : "";
      return `${since}${waiting}Mountli versucht es von selbst wieder.`;
    }
  }
}

function happened(activity: Activity, now?: number): string {
  switch (activity.event) {
    case "sending":
      return `Unterwegs zum Server, ${activity.percent} %`;
    case "queued":
      return `Als Nächstes, ${bytes(activity.bytes)}`;
    case "saved":
      return `${activity.files > 1 ? `${files(activity.files)} gespeichert` : "Gespeichert"}, ${ago(activity.at, now)}`;
    case "opened":
      return `Geöffnet, ${ago(activity.at, now)}`;
    case "listed":
      return `${bytes(activity.bytes)}, nur auf dem Server`;
    case "changed":
      return "Hier und auf dem Server geändert";
    case "held":
      return "Wartet auf den Server";
  }
}

const text: Words["text"] = {
  app: "Mountli",
  locations: "Orte",
  settings: "Einstellungen",
  back: "Zurück",
  readOnly: "Nur lesen",
  activity: "Aktivität",
  onThisDevice: "Auf diesem Gerät",
  used: (used, limit) => `${bytes(used)} von höchstens ${bytes(limit)}`,
  free: (left) => `${bytes(left)} frei`,
  usedHint: "Ältere Dateien machen von selbst Platz, sobald sie gespeichert sind",
  add: {
    title: "Ort hinzufügen",
    intro: "Wo sind deine Dateien?",
    groups: { servers: "Server", clouds: "Clouds", buckets: "Buckets" },
    elsewhere:
      "Dropbox, Google Drive, OneDrive und SharePoint lassen sich nur in der App auf einem Computer hinzufügen, weil der Browser nach der Anmeldung zurückfinden muss.",
    name: "Name",
    nameHint: "So heisst der Ordner auf diesem Gerät.",
    optional: "freiwillig",
    unchanged: "Unverändert",
    more: "Mehr",
    never: "Nie hochladen",
    neverHint:
      "Namen von Dateien und Ordnern, einer pro Zeile. Sie bleiben auf diesem Gerät. Ein * steht für beliebigen Text. Was schon auf dem Server ist, bleibt davon unberührt.",
    everything:
      "Alles auf diesem Gerät behalten, auch was noch niemand geöffnet hat. Das ist eine zweite Kopie aller Dateien.",
    saveMoney: "Mobile Daten sparen. Änderungen warten auf WLAN oder Kabel, und nur was du öffnest, wird geholt.",
    photos: "Die Fotos und Videos dieses Telefons hierher bringen, auch die von früher. Dabei wird nie etwas gelöscht.",
    photosFolder: "Ordner für die Fotos",
    photosHint: "Darin bekommt jeder Monat einen eigenen Ordner.",
    photosDenied: "Mountli darf die Fotos dieses Telefons noch nicht sehen.",
    photosAllow: "Erlauben",
    readOnly: "Nur lesen. Mountli ändert nie etwas auf dem Server.",
    space: "Platz auf diesem Gerät",
    spaceHint: "Für Dateien, die du geöffnet hast. Änderungen und Dateien, die du behältst, zählen nicht dazu.",
    connect: "Verbinden",
    connecting: "Verbindung wird versucht…",
    save: "Speichern",
    cancel: "Abbrechen",
    change: "Ort ändern",
    key: {
      title: "Ist das der richtige Server?",
      body: "Er zeigt diesen Schlüssel. Vergleiche ihn mit dem, den du von den Betreibern des Servers hast. Mountli merkt ihn sich und hält an, falls er sich je ändert.",
      yes: "Ja, verbinden",
    },
    vault: {
      title: "Verschlüsselten Ordner erstellen?",
      body: "Dieser Ordner ist leer. Mountli kann ab jetzt alles verschlüsseln, was du hineinlegst. Ohne das Passwort kann niemand diese Dateien wieder öffnen, und niemand kann es zurückholen.",
      again: "Dasselbe Passwort noch einmal",
      yes: "Erstellen",
    },
    rclone: {
      title: "Ab jetzt diese Passwörter verwenden?",
      body: "In diesem Ordner ist nichts Verschlüsseltes. Falls etwas da sein sollte, prüfe zuerst seinen Namen. Mountli kann nicht wissen, ob deine Passwörter dieselben sind wie in rclone, und verschlüsselt damit alles, was du in diesen Ordner legst. Ohne sie kann niemand diese Dateien wieder öffnen, und niemand kann sie zurückholen.",
      second: "Das zweite Passwort noch einmal",
      yes: "Verwenden",
      wrong:
        "Mit diesen Angaben lässt sich nichts in diesem Ordner öffnen. Vergleiche beide Passwörter und die Einstellungen der Namen mit rclone.",
    },
  },
  others: {
    title: "Aus einem anderen Programm",
    link: "Mountain Duck, Cyberduck oder rclone kennt sie schon",
    hint: "Übernimm Lesezeichen von Cyberduck und Mountain Duck (.duck), die Datei rclone.conf oder die Datei eines anderen Mountli. Dort wird nichts geändert.",
    choose: "Dateien wählen",
    found: "Wähle einen Ort, um ihn zu vervollständigen und auszuprobieren.",
  },
  login: {
    browser: "Mit dem Browser anmelden",
    again: "Neu anmelden",
    byHand: "Stattdessen ein App-Passwort verwenden",
    byBrowser: "Stattdessen mit dem Browser anmelden",
    waiting: "Warten auf deinen Browser…",
    waitingHint: "Bestätige die Anmeldung auf der Seite, die sich geöffnet hat. Mountli macht dann von selbst weiter.",
    open: "Seite noch einmal öffnen",
    signedIn: (user) => (user ? `Angemeldet als ${user}.` : "Angemeldet."),
    ownApp: (name) =>
      `Mountli ist bei ${name} noch nicht registriert und braucht deshalb einen eigenen Schlüssel von dir. Du erstellst ihn einmal, in wenigen Minuten.`,
    how: "So geht es",
  },
  actions: {
    open: "Ordner öffnen",
    edit: "Ändern",
    pause: "Trennen",
    resume: "Verbinden",
    remove: "Entfernen",
    retry: "Noch einmal versuchen",
  },
  removal: {
    title: (name) => `${name} entfernen?`,
    body: "Der Ordner verschwindet von diesem Gerät. Deine Dateien auf dem Server bleiben, wie sie sind.",
    lost: (message) => `${message} Trotzdem entfernen?`,
    yes: "Entfernen",
    anyway: "Entfernen und verlieren",
    no: "Behalten",
  },
  files: {
    tab: "Dateien",
    top: "Ganz oben",
    empty: "Dieser Ordner ist leer.",
    loading: "Der Server wird gefragt…",
    search: "Suchen",
    searchHint: "Nur Ordner, die schon einmal geöffnet wurden, werden durchsucht.",
    nothing: "Nichts mit diesem Namen.",
    keep: "Immer auf diesem Gerät behalten",
    letGo: "Nicht länger hier behalten",
    keeping: "Bleibt auf diesem Gerät",
    free: "Platz freigeben",
    freeHint: "Von diesem Gerät entfernen. Auf dem Server bleibt es",
    earlier: "Frühere Versionen",
    asking: "Der Server wird nach früheren Versionen gefragt…",
    none: "Der Server hat keine frühere Version dieser Datei.",
    restore: "Wiederherstellen",
    restoring: "Wird wiederhergestellt…",
    restored: "Fertig. Die Version von vorher ist in der Liste, falls du sie zurückhaben willst.",
    more: "Mehr",
    download: "Herunterladen",
    rename: "Umbenennen",
    newName: "Neuer Name",
    move: "Verschieben",
    moving: (name) => `Wohin soll "${name}"?`,
    movingHint: "Öffne den Ordner, in den es gehört.",
    moveHere: "Hierhin verschieben",
    remove: "Löschen",
    removing: (name) => `"${name}" auch auf dem Server löschen?`,
    removingFolder: (name) => `"${name}" mit allem darin löschen, auch auf dem Server?`,
    yes: "Löschen",
    no: "Behalten",
    cancel: "Abbrechen",
    save: "Speichern",
    newFolder: "Neuer Ordner",
    folderName: "Name des Ordners",
    create: "Erstellen",
    close: "Schliessen",
    next: "Weiter",
    previous: "Zurück",
    beginning: "Das ist nur der Anfang der Datei. Lade sie herunter, um den Rest zu sehen.",
    unreadable: "Der Browser kann diese Datei nicht anzeigen.",
  },
  trash: {
    title: "Papierkorb",
    hint: "Das wurde auf dem Server gelöscht. Beim Wiederherstellen kommt es dorthin zurück, wo es war, und ersetzt nie etwas.",
    readOnly:
      "Das wurde auf dem Server gelöscht. Dieser Ort ist nur zum Lesen, deshalb lässt sich hier nichts wiederherstellen.",
    empty: "Der Papierkorb ist leer.",
    from: (place) => `aus ${place}`,
    more: "Der Server hat noch mehr. Auf seiner eigenen Website ist alles zu sehen.",
    toFiles: "Zurück zu den Dateien",
    back: (name, place) => (place === "/" ? `"${name}" ist wieder da.` : `"${name}" ist wieder in ${place.slice(1)}.`),
    renamed: (name, now) => `Es gibt inzwischen ein anderes "${name}", deshalb heisst dieses jetzt "${now}".`,
    problems: {
      absent: "Das ist nicht mehr im Papierkorb.",
      changed: "Jemand anderes hat im selben Moment etwas geändert. Schau dir die Liste noch einmal an.",
      exists: "Am alten Platz ist etwas mit diesem Namen. Benenne das zuerst um oder verschiebe es.",
      full: "Auf dem Server ist nicht genug Platz.",
      "no-folder":
        "Den Ordner, in dem es war, gibt es nicht mehr. Stelle zuerst ihn wieder her, oder erstelle einen mit seinem Namen.",
      "no-trash":
        'Dieser Server zeigt keinen Papierkorb. Auf einer Nextcloud muss die App "Gelöschte Dateien" eingeschaltet sein.',
    },
  },
  uploads: {
    title: "Uploads",
    button: "Hochladen",
    drop: "Loslassen, um es hier hochzuladen",
    waiting: "Wartet",
    sending: (percent) => `${percent} %`,
    exists: "Es gibt schon eine Datei mit diesem Namen.",
    replace: "Ersetzen",
    both: "Beide behalten",
    skip: "Überspringen",
    again: "Noch einmal versuchen",
    broken: "Die Verbindung wurde unterbrochen.",
  },
  door: {
    title: "Anmelden",
    password: "Passwort",
    enter: "Öffnen",
    devices: "Angemeldet",
    this: "dieser Browser",
    last: (ago) => `zuletzt gesehen: ${ago}`,
    end: "Abmelden",
    endOthers: "Alle anderen abmelden",
  },
  conflicts: {
    title: "An zwei Orten geändert",
    hint: "Die Datei wurde hier und auf dem Server geändert. Beide Versionen sind im Ordner, bis du entscheidest.",
    both: "Beide behalten",
    mine: "Meine nehmen",
    other: "Die vom Server nehmen",
  },
  deletions: {
    title: (count) => `${count} Löschungen warten auf dich`,
    hint: "So viele auf einmal könnten ein Versehen sein. Auf dem Server wurde noch nichts gelöscht.",
    yes: "Auf dem Server löschen",
    no: "Zurückholen",
  },
  refused: "Das nimmt der Server nicht an",
  missing: "Das sollte auf diesem Gerät sein und lässt sich nicht holen",
  taken: (who) => `${who || "Jemand anderes"} hat die Datei offen, deshalb lässt sie sich nur lesen`,
  shared: {
    title: "An zwei Orten offen",
    hint: "Wenn ihr beide speichert, bleiben beide Versionen. Sprecht euch vorher ab, dann spart ihr euch das Vergleichen.",
    who: (name, who) => `${name}: ${who || "Jemand anderes"} hat die Datei auch offen`,
  },
  noActivity: "Es ist noch nichts passiert",
  noActivityHint: "Hier erscheinen Dateien, die du öffnest oder änderst",
  kept: "Immer auf diesem Gerät",
  keptAll: "Alles bleibt auf diesem Gerät",
  keptAllHint: "Was fehlt, kommt von selbst, auch wenn andere etwas hinzufügen",
  nothingKept: "Nichts wird dauerhaft behalten",
  nothingKeptHint: "Dateien kommen und gehen mit dem Platz, den du erlaubst",
  empty: {
    title: "Deine Server und Clouds als gewöhnliche Ordner",
    body: "Füge einen Server, eine Cloud oder einen Bucket hinzu. Die Dateien erscheinen als Ordner auf diesem Gerät und werden geholt, wenn du sie öffnest.",
    add: "Ort hinzufügen",
    examples: "Beispiele zeigen",
  },
  examples: { note: "Diese Orte sind erfunden.", hide: "Beispiele ausblenden" },
  speed: {
    title: "Tempo",
    hint: "Für alle Orte zusammen, damit auch andere die Verbindung nutzen können.",
    upload: "Hochladen",
    download: "Herunterladen",
    none: "Keine Grenze",
    hours: "Nur zu bestimmten Zeiten",
    from: "Von",
    to: "Bis",
    workdays: "Nur von Montag bis Freitag",
  },
  moving: {
    title: "Anderer Computer",
    hint: 'Nimm alle Orte in einer Datei mit. Das andere Mountli liest sie unter "Ort hinzufügen".',
    logins: "Mit den Anmeldungen, verschlüsselt mit einem Passwort",
    password: "Passwort für die Datei",
    passwordHint:
      "Mindestens 10 Zeichen. Ohne das Passwort kann niemand die Anmeldungen in der Datei lesen, und niemand kann es zurückholen.",
    again: "Dasselbe Passwort noch einmal",
    write: "Datei speichern",
    written: (path) => `Gespeichert: ${path}`,
    withoutLogins: "Die Anmeldungen sind nicht in der Datei, weil sie nie über einen Browser hinausgehen.",
    locked: "Diese Datei braucht ihr Passwort",
    read: "Orte hinzufügen",
    added: (count) =>
      count === 0
        ? "Alle Orte aus dieser Datei sind schon hier."
        : `${count === 1 ? "1 Ort ist" : `${count} Orte sind`} neu.`,
  },
  notices: "Melden, wenn eine Datei an zwei Orten geändert wurde oder wenn etwas mich braucht",
  atLogin: "Mountli mit diesem Computer starten, damit die Ordner immer da sind",
  appearance: "Aussehen",
  themes: { system: "Wie das System", light: "Hell", dark: "Dunkel" },
  language: "Sprache",
  ownLanguage: "Wie das System",
  about: "Über Mountli",
  version: "Version",
  licence: "Open Source, MIT-Lizenz",
  documentation: "Dokumentation (englisch)",
  source: "Quellcode",
  report: "Problem melden",
  problem: "Mountli konnte nicht starten",
  locked: {
    title: "Diese Seite braucht ihre ganze Adresse",
    body: "Starte Mountli noch einmal mit diesem Befehl und öffne die ganze Adresse, die es ausgibt, auch den Teil nach dem #.",
  },
};

export default { places, summary, detail, happened, text } satisfies Words;
