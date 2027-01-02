// Italian.

import { ago, bytes } from "../format";
import type { Words } from "../text";
import type { Activity, Location, Place } from "../types";

const files = (count: number) => `${count} file`;
const changes = (count: number) => (count === 1 ? "1 modifica" : `${count} modifiche`);
const waits = (count: number) => `${changes(count)} in attesa`;

const places: Record<Place, string> = {
  both: "Salvato in entrambi i posti",
  sending: "In viaggio verso il server",
  server: "Solo sul server",
  conflict: "Modificato in due posti",
  unreachable: "Server non raggiungibile",
};

function summary(location: Location): string {
  if (location.paused) return "Non collegato";
  if (location.problem) return "Richiede la tua attenzione";
  switch (location.place) {
    case "both":
      return "Tutto è salvato";
    case "sending":
      if (location.waiting.saving) return `${waits(location.waiting.changes)} del Wi-Fi`;
      return `${changes(location.waiting.changes)} in viaggio`;
    case "server":
      return "Tutto è sul server";
    case "conflict":
      return `${files(location.conflicts.length)} ${location.conflicts.length === 1 ? "modificato" : "modificati"} in due posti`;
    case "unreachable":
      return "Non raggiungibile";
  }
}

function detail(location: Location, now?: number): string {
  if (location.paused)
    return "La cartella torna quando la colleghi di nuovo. Le modifiche restano su questo dispositivo.";
  switch (location.place) {
    case "both":
      return "Niente è in attesa.";
    case "sending":
      if (location.waiting.saving) return "Questa rete può costare. Quello che apri arriva comunque.";
      return `${location.waiting.bytes ? `Ancora ${bytes(location.waiting.bytes)}. ` : ""}Puoi chiudere la finestra.`;
    case "server":
      return "I file vengono scaricati quando li apri.";
    case "conflict":
      return "Entrambe le versioni restano. Decidi quando hai tempo.";
    case "unreachable": {
      const since =
        location.unreachableSince === null ? "" : `Ultimo contatto: ${ago(location.unreachableSince, now)}. `;
      const waiting = location.waiting.changes ? `${waits(location.waiting.changes)} su questo dispositivo. ` : "";
      return `${since}${waiting}Mountli riprova da solo.`;
    }
  }
}

function happened(activity: Activity, now?: number): string {
  switch (activity.event) {
    case "sending":
      return `In viaggio verso il server, ${activity.percent} %`;
    case "queued":
      return `Poi, ${bytes(activity.bytes)}`;
    case "saved":
      return `${activity.files > 1 ? `${files(activity.files)} salvati` : "Salvato"}, ${ago(activity.at, now)}`;
    case "opened":
      return `Aperto, ${ago(activity.at, now)}`;
    case "listed":
      return `${bytes(activity.bytes)}, solo sul server`;
    case "changed":
      return "Modificato qui e sul server";
    case "held":
      return "Aspetta il server";
  }
}

const text: Words["text"] = {
  app: "Mountli",
  locations: "Posizioni",
  settings: "Impostazioni",
  back: "Indietro",
  readOnly: "Sola lettura",
  activity: "Attività",
  onThisDevice: "Su questo dispositivo",
  used: (used, limit) => `${bytes(used)} di al massimo ${bytes(limit)}`,
  free: (left) => `${bytes(left)} liberi`,
  usedHint: "I file più vecchi fanno posto da soli, una volta salvati",
  add: {
    title: "Aggiungi una posizione",
    intro: "Dove sono i tuoi file?",
    groups: { servers: "Server", clouds: "Cloud", buckets: "Bucket" },
    elsewhere:
      "Dropbox, Google Drive, OneDrive e SharePoint si possono aggiungere solo nell'app su un computer, perché il browser deve ritrovare la strada dopo l'accesso.",
    name: "Nome",
    nameHint: "La cartella su questo dispositivo avrà questo nome.",
    optional: "facoltativo",
    unchanged: "Invariato",
    more: "Altro",
    never: "Non caricare mai",
    neverHint:
      "Nomi di file e cartelle, uno per riga. Restano su questo dispositivo. Un * sta per qualsiasi testo. Quello che è già sul server non viene toccato.",
    everything:
      "Tieni tutto su questo dispositivo, anche quello che nessuno ha ancora aperto. È una seconda copia di tutti i file.",
    saveMoney:
      "Risparmia dati mobili. Le modifiche aspettano il Wi-Fi o un cavo, e viene scaricato solo quello che apri.",
    photos: "Portare qui le foto e i video di questo telefono, anche quelli di prima. Non viene mai eliminato niente.",
    photosFolder: "Cartella per le foto",
    photosHint: "Ogni mese riceve lì una cartella propria.",
    photosDenied: "Android non lascia vedere a Mountli le foto di questo telefono.",
    photosAllow: "Consentire",
    readOnly: "Sola lettura. Mountli non modifica mai niente sul server.",
    space: "Spazio su questo dispositivo",
    spaceHint: "Per i file che hai aperto. Le modifiche e i file che tieni non contano.",
    connect: "Collega",
    connecting: "Provo a collegarmi…",
    save: "Salva",
    cancel: "Annulla",
    change: "Modifica la posizione",
    key: {
      title: "È il server giusto?",
      body: "Mostra questa chiave. Confrontala con quella che hai ricevuto da chi gestisce il server. Mountli la ricorda e si ferma se un giorno cambia.",
      yes: "Sì, collega",
    },
    vault: {
      title: "Creare una cartella cifrata?",
      body: "Questa cartella è vuota. Da adesso Mountli può cifrare tutto quello che ci metti. Senza la password nessuno può riaprire questi file, e nessuno può recuperarla.",
      again: "Ancora una volta la stessa password",
      yes: "Crea",
    },
    rclone: {
      title: "Usare queste password da adesso in poi?",
      body: "In questa cartella non c'è niente di cifrato. Se invece dovrebbe esserci qualcosa, controlla prima il suo nome. Mountli non può sapere se le tue password sono le stesse di rclone, e con queste cifrerà tutto quello che metti in questa cartella. Senza di esse nessuno può riaprire questi file, e nessuno può recuperarle.",
      second: "Ancora una volta la seconda password",
      yes: "Usa",
      wrong:
        "Con questi dati non si apre niente in questa cartella. Confronta entrambe le password e le impostazioni dei nomi con rclone.",
    },
  },
  others: {
    title: "Da un altro programma",
    link: "Mountain Duck, Cyberduck o rclone le conosce già",
    hint: "Prendi i segnalibri di Cyberduck e Mountain Duck (.duck), il file rclone.conf o il file di un altro Mountli. Là non viene modificato niente.",
    choose: "Scegli i file",
    found: "Scegline una per completarla e provarla.",
  },
  login: {
    browser: "Accedi con il browser",
    again: "Accedi di nuovo",
    byHand: "Usa invece una password per app",
    byBrowser: "Accedi invece con il browser",
    waiting: "In attesa del tuo browser…",
    waitingHint: "Conferma l'accesso nella pagina che si è aperta. Poi Mountli continua da solo.",
    open: "Apri di nuovo la pagina",
    signedIn: (user) => (user ? `Accesso eseguito come ${user}.` : "Accesso eseguito."),
    ownApp: (name) =>
      `Mountli non è ancora registrato presso ${name}, quindi ha bisogno di una tua chiave. La crei una volta sola, in pochi minuti.`,
    how: "Come si fa",
  },
  actions: {
    open: "Apri la cartella",
    edit: "Modifica",
    pause: "Scollega",
    resume: "Collega",
    remove: "Rimuovi",
    retry: "Riprova",
  },
  removal: {
    title: (name) => `Rimuovere ${name}?`,
    body: "La cartella sparisce da questo dispositivo. I tuoi file sul server restano come sono.",
    lost: (message) => `${message} Rimuovere comunque?`,
    yes: "Rimuovi",
    anyway: "Rimuovi e perdile",
    no: "Tieni",
  },
  files: {
    tab: "File",
    top: "In cima",
    empty: "Questa cartella è vuota.",
    loading: "Chiedo al server…",
    search: "Cerca",
    searchHint: "La ricerca comprende solo le cartelle già aperte almeno una volta.",
    nothing: "Niente con questo nome.",
    keep: "Tieni sempre su questo dispositivo",
    letGo: "Non tenerlo più qui",
    keeping: "Resta su questo dispositivo",
    free: "Libera spazio",
    freeHint: "Rimuovi da questo dispositivo. Sul server resta",
    earlier: "Versioni precedenti",
    asking: "Chiedo al server le versioni precedenti…",
    none: "Il server non ha versioni precedenti di questo file.",
    restore: "Ripristina",
    restoring: "Ripristino…",
    restored: "Fatto. La versione di prima è nell'elenco, nel caso la rivolessi.",
    more: "Altro",
    download: "Scarica",
    rename: "Rinomina",
    newName: "Nuovo nome",
    move: "Sposta",
    moving: (name) => `Dove va «${name}»?`,
    movingHint: "Apri la cartella in cui deve stare.",
    moveHere: "Sposta qui",
    remove: "Elimina",
    removing: (name) => `Eliminare «${name}» anche sul server?`,
    removingFolder: (name) => `Eliminare «${name}» con tutto il contenuto, anche sul server?`,
    yes: "Elimina",
    no: "Tieni",
    cancel: "Annulla",
    save: "Salva",
    newFolder: "Nuova cartella",
    folderName: "Nome della cartella",
    create: "Crea",
    close: "Chiudi",
    next: "Avanti",
    previous: "Indietro",
    beginning: "Questo è solo l'inizio del file. Scaricalo per vedere il resto.",
    unreadable: "Il browser non può mostrare questo file.",
  },
  trash: {
    title: "Cestino",
    hint: "Questo è stato eliminato sul server. Il ripristino lo rimette dov'era e non sostituisce mai niente.",
    readOnly:
      "Questo è stato eliminato sul server. Questa posizione è in sola lettura, quindi qui non si può ripristinare niente.",
    empty: "Il cestino è vuoto.",
    from: (place) => `da ${place}`,
    more: "Il server ne ha ancora. Il suo sito web mostra tutto.",
    toFiles: "Torna ai file",
    back: (name, place) => (place === "/" ? `«${name}» è tornato.` : `«${name}» è tornato in ${place.slice(1)}.`),
    renamed: (name, now) => `Adesso c'è un altro «${name}», quindi questo ora si chiama «${now}».`,
    problems: {
      absent: "Questo non è più nel cestino.",
      changed: "Qualcun altro ha modificato qualcosa nello stesso momento. Guarda di nuovo l'elenco.",
      exists: "Nel vecchio posto c'è qualcosa con questo nome. Prima rinominalo o spostalo.",
      full: "Sul server non c'è abbastanza spazio.",
      "no-folder": "La cartella in cui era non esiste più. Prima ripristina quella, o creane una con il suo nome.",
      "no-trash": "Questo server non mostra un cestino. Su un Nextcloud l'app «File eliminati» deve essere attiva.",
    },
  },
  uploads: {
    title: "Caricamenti",
    button: "Carica",
    drop: "Rilascia per caricare qui",
    waiting: "In attesa",
    sending: (percent) => `${percent} %`,
    exists: "C'è già un file con questo nome.",
    replace: "Sostituisci",
    both: "Tieni entrambi",
    skip: "Salta",
    again: "Riprova",
    broken: "Il collegamento si è interrotto.",
  },
  door: {
    title: "Accedi",
    password: "Password",
    enter: "Apri",
    devices: "Accessi attivi",
    this: "questo browser",
    last: (ago) => `visto l'ultima volta ${ago}`,
    end: "Esci",
    endOthers: "Fai uscire tutti gli altri",
  },
  conflicts: {
    title: "Modificato in due posti",
    hint: "Il file è stato modificato qui e sul server. Entrambe le versioni sono nella cartella finché non decidi.",
    both: "Tieni entrambe",
    mine: "Usa la mia",
    other: "Usa quella del server",
  },
  deletions: {
    title: (count) => `${count} eliminazioni aspettano te`,
    hint: "Così tante in una volta potrebbero essere un errore. Sul server non è ancora stato eliminato niente.",
    yes: "Elimina sul server",
    no: "Riprendile",
  },
  refused: "Il server non accetta questi",
  missing: "Questi dovrebbero essere su questo dispositivo e non si possono scaricare",
  taken: (who) => `${who || "Qualcun altro"} ha aperto il file, quindi si può solo leggere`,
  shared: {
    title: "Aperto in due posti",
    hint: "Se salvate entrambi, restano entrambe le versioni. Parlatene prima, e vi risparmiate il confronto.",
    who: (name, who) => `${name}: anche ${who || "qualcun altro"} lo ha aperto`,
  },
  noActivity: "Non è ancora successo niente",
  noActivityHint: "Qui appaiono i file che apri o modifichi",
  kept: "Sempre su questo dispositivo",
  keptAll: "Tutto resta su questo dispositivo",
  keptAllHint: "Quello che manca arriva da solo, anche quando lo aggiungono altri",
  nothingKept: "Niente viene tenuto in modo permanente",
  nothingKeptHint: "I file vanno e vengono secondo lo spazio che concedi",
  empty: {
    title: "I tuoi server e cloud come normali cartelle",
    body: "Aggiungi un server, un cloud o un bucket. I suoi file appaiono come una cartella su questo dispositivo e vengono scaricati quando li apri.",
    add: "Aggiungi una posizione",
    examples: "Mostra esempi",
  },
  examples: { note: "Queste posizioni sono inventate.", hide: "Nascondi gli esempi" },
  speed: {
    title: "Velocità",
    hint: "Per tutte le posizioni insieme, così anche altri possono usare il collegamento.",
    upload: "Caricamento",
    download: "Scaricamento",
    none: "Nessun limite",
    hours: "Solo in certi orari",
    from: "Dalle",
    to: "Alle",
    workdays: "Solo da lunedì a venerdì",
  },
  moving: {
    title: "Altro computer",
    hint: "Porta con te tutte le posizioni in un solo file. L'altro Mountli lo legge sotto «Aggiungi una posizione».",
    logins: "Con i dati di accesso, cifrati con una password",
    password: "Password del file",
    passwordHint:
      "Almeno 10 caratteri. Senza di essa nessuno può leggere i dati di accesso nel file, e nessuno può recuperarla.",
    again: "Ancora una volta la stessa password",
    write: "Salva il file",
    written: (path) => `Salvato: ${path}`,
    withoutLogins: "I dati di accesso non sono nel file, perché non escono mai da un browser.",
    locked: "Questo file ha bisogno della sua password",
    read: "Aggiungi le posizioni",
    added: (count) =>
      count === 0
        ? "Tutte le posizioni di questo file sono già qui."
        : count === 1
          ? "1 posizione nuova."
          : `${count} posizioni nuove.`,
  },
  notices: "Avvisami quando un file è stato modificato in due posti, o quando qualcosa ha bisogno di me",
  atLogin: "Avvia Mountli con questo computer, così le cartelle ci sono sempre",
  appearance: "Aspetto",
  themes: { system: "Come il sistema", light: "Chiaro", dark: "Scuro" },
  language: "Lingua",
  ownLanguage: "Come il sistema",
  about: "Informazioni",
  version: "Versione",
  licence: "Open source, licenza MIT",
  documentation: "Documentazione (in inglese)",
  source: "Codice sorgente",
  report: "Segnala un problema",
  problem: "Mountli non è riuscito ad avviarsi",
  locked: {
    title: "Questa pagina ha bisogno del suo indirizzo completo",
    body: "Avvia di nuovo Mountli con questo comando e apri l'indirizzo completo che mostra, compresa la parte dopo il #.",
  },
};

export default { places, summary, detail, happened, text } satisfies Words;
