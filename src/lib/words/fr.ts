// French as in Switzerland: no space in front of ":", "?" and "!", and none inside the quotation marks.

import { ago, bytes } from "../format";
import type { Words } from "../text";
import type { Activity, Location, Place } from "../types";

const files = (count: number) => (count === 1 ? "1 fichier" : `${count} fichiers`);
const changes = (count: number) => (count === 1 ? "1 modification" : `${count} modifications`);
const waits = (count: number) => `${changes(count)} en attente`;

const places: Record<Place, string> = {
  both: "Enregistré aux deux endroits",
  sending: "En route vers le serveur",
  server: "Seulement sur le serveur",
  conflict: "Modifié à deux endroits",
  unreachable: "Serveur injoignable",
};

function summary(location: Location): string {
  if (location.paused) return "Non connecté";
  if (location.problem) return "A besoin de votre attention";
  switch (location.place) {
    case "both":
      return "Tout est enregistré";
    case "sending":
      if (location.waiting.saving) return `${waits(location.waiting.changes)} du Wi-Fi`;
      return `${changes(location.waiting.changes)} en route`;
    case "server":
      return "Tout est sur le serveur";
    case "conflict":
      return `${files(location.conflicts.length)} ${location.conflicts.length === 1 ? "modifié" : "modifiés"} à deux endroits`;
    case "unreachable":
      return "Injoignable";
  }
}

function detail(location: Location, now?: number): string {
  if (location.paused)
    return "Le dossier revient dès que vous le connectez de nouveau. Les modifications restent sur cet appareil.";
  switch (location.place) {
    case "both":
      return "Rien n'est en attente.";
    case "sending":
      if (location.waiting.saving) return "Ce réseau peut coûter quelque chose. Ce que vous ouvrez arrive quand même.";
      return `${location.waiting.bytes ? `Encore ${bytes(location.waiting.bytes)}. ` : ""}Vous pouvez fermer la fenêtre.`;
    case "server":
      return "Les fichiers sont téléchargés quand vous les ouvrez.";
    case "conflict":
      return "Les deux versions sont gardées. Décidez quand vous avez le temps.";
    case "unreachable": {
      const since =
        location.unreachableSince === null ? "" : `Dernier contact: ${ago(location.unreachableSince, now)}. `;
      const waiting = location.waiting.changes ? `${waits(location.waiting.changes)} sur cet appareil. ` : "";
      return `${since}${waiting}Mountli réessaie tout seul.`;
    }
  }
}

function happened(activity: Activity, now?: number): string {
  switch (activity.event) {
    case "sending":
      return `En route vers le serveur, ${activity.percent} %`;
    case "queued":
      return `Ensuite, ${bytes(activity.bytes)}`;
    case "saved":
      return `${activity.files > 1 ? `${files(activity.files)} enregistrés` : "Enregistré"}, ${ago(activity.at, now)}`;
    case "opened":
      return `Ouvert, ${ago(activity.at, now)}`;
    case "listed":
      return `${bytes(activity.bytes)}, seulement sur le serveur`;
    case "changed":
      return "Modifié ici et sur le serveur";
    case "held":
      return "Attend le serveur";
  }
}

const text: Words["text"] = {
  app: "Mountli",
  locations: "Emplacements",
  settings: "Réglages",
  back: "Retour",
  readOnly: "Lecture seule",
  activity: "Activité",
  onThisDevice: "Sur cet appareil",
  used: (used, limit) => `${bytes(used)} sur ${bytes(limit)} au plus`,
  free: (left) => `${bytes(left)} libres`,
  usedHint: "Les fichiers plus anciens font de la place tout seuls, une fois enregistrés",
  add: {
    title: "Ajouter un emplacement",
    intro: "Où sont vos fichiers?",
    groups: { servers: "Serveurs", clouds: "Clouds", buckets: "Buckets" },
    elsewhere:
      "Dropbox, Google Drive, OneDrive et SharePoint ne s'ajoutent que dans l'app sur un ordinateur, car le navigateur doit retrouver son chemin après la connexion.",
    name: "Nom",
    nameHint: "Le dossier sur cet appareil porte ce nom.",
    optional: "facultatif",
    unchanged: "Inchangé",
    more: "Plus",
    never: "Ne jamais envoyer",
    neverHint:
      "Noms de fichiers et de dossiers, un par ligne. Ils restent sur cet appareil. Un * remplace n'importe quel texte. Ce qui est déjà sur le serveur n'est pas concerné.",
    everything:
      "Tout garder sur cet appareil, même ce que personne n'a encore ouvert. C'est une deuxième copie de tous les fichiers.",
    saveMoney:
      "Économiser les données mobiles. Les modifications attendent le Wi-Fi ou un câble, et seul ce que vous ouvrez est téléchargé.",
    photos: "Apporter ici les photos et vidéos de ce téléphone, y compris les anciennes. Rien n'est jamais supprimé.",
    photosFolder: "Dossier pour les photos",
    photosHint: "Chaque mois y reçoit son propre dossier.",
    photosDenied: "Mountli n’a pas encore le droit de voir les photos de ce téléphone.",
    photosAllow: "Autoriser",
    readOnly: "Lecture seule. Mountli ne modifie jamais rien sur le serveur.",
    space: "Place sur cet appareil",
    spaceHint:
      "Pour les fichiers que vous avez ouverts. Les modifications et les fichiers que vous gardez ne comptent pas.",
    connect: "Connecter",
    connecting: "Essai de connexion…",
    save: "Enregistrer",
    cancel: "Annuler",
    change: "Modifier l'emplacement",
    key: {
      title: "Est-ce le bon serveur?",
      body: "Il montre cette clé. Comparez-la avec celle que vous avez reçue des responsables du serveur. Mountli s'en souvient et s'arrête si elle change un jour.",
      yes: "Oui, connecter",
    },
    vault: {
      title: "Créer un dossier chiffré?",
      body: "Ce dossier est vide. Mountli peut désormais chiffrer tout ce que vous y mettez. Sans le mot de passe, personne ne peut rouvrir ces fichiers, et personne ne peut le retrouver.",
      again: "Encore une fois le même mot de passe",
      yes: "Créer",
    },
    rclone: {
      title: "Utiliser ces mots de passe à partir de maintenant?",
      body: "Il n'y a rien de chiffré dans ce dossier. S'il devrait y avoir quelque chose, vérifiez d'abord son nom. Mountli ne peut pas savoir si vos mots de passe sont les mêmes que dans rclone, et chiffrera avec eux tout ce que vous mettez dans ce dossier. Sans eux, personne ne peut rouvrir ces fichiers, et personne ne peut les retrouver.",
      second: "Encore une fois le deuxième mot de passe",
      yes: "Utiliser",
      wrong:
        "Rien dans ce dossier ne s'ouvre avec ces indications. Comparez les deux mots de passe et les réglages des noms avec rclone.",
    },
  },
  others: {
    title: "Depuis un autre programme",
    link: "Mountain Duck, Cyberduck ou rclone les connaît déjà",
    hint: "Reprenez des signets de Cyberduck et de Mountain Duck (.duck), le fichier rclone.conf ou le fichier d'un autre Mountli. Rien n'y est modifié.",
    choose: "Choisir des fichiers",
    found: "Choisissez-en un pour le compléter et l'essayer.",
  },
  login: {
    browser: "Se connecter avec le navigateur",
    again: "Se connecter de nouveau",
    byHand: "Utiliser plutôt un mot de passe d'application",
    byBrowser: "Se connecter plutôt avec le navigateur",
    waiting: "En attente de votre navigateur…",
    waitingHint: "Confirmez la connexion sur la page qui s'est ouverte. Mountli continue ensuite tout seul.",
    open: "Rouvrir la page",
    signedIn: (user) => (user ? `Connecté en tant que ${user}.` : "Connecté."),
    ownApp: (name) =>
      `Mountli n'est pas encore enregistré chez ${name} et a donc besoin d'une clé à vous. Vous la créez une seule fois, en quelques minutes.`,
    how: "Comment faire",
  },
  actions: {
    open: "Ouvrir le dossier",
    edit: "Modifier",
    pause: "Déconnecter",
    resume: "Connecter",
    remove: "Retirer",
    retry: "Réessayer",
  },
  removal: {
    title: (name) => `Retirer ${name}?`,
    body: "Le dossier disparaît de cet appareil. Vos fichiers sur le serveur restent tels quels.",
    lost: (message) => `${message} Retirer quand même?`,
    yes: "Retirer",
    anyway: "Retirer et les perdre",
    no: "Garder",
  },
  files: {
    tab: "Fichiers",
    top: "Tout en haut",
    empty: "Ce dossier est vide.",
    loading: "Le serveur est interrogé…",
    search: "Rechercher",
    searchHint: "La recherche ne porte que sur les dossiers déjà ouverts une fois.",
    nothing: "Rien avec ce nom.",
    keep: "Toujours garder sur cet appareil",
    letGo: "Ne plus garder ici",
    keeping: "Gardé sur cet appareil",
    free: "Libérer la place",
    freeHint: "Retirer de cet appareil. Cela reste sur le serveur",
    earlier: "Versions précédentes",
    asking: "Le serveur est interrogé sur les versions précédentes…",
    none: "Le serveur n'a aucune version précédente de ce fichier.",
    restore: "Restaurer",
    restoring: "Restauration…",
    restored: "C'est fait. La version d'avant est dans la liste, au cas où vous voudriez la reprendre.",
    more: "Plus",
    download: "Télécharger",
    rename: "Renommer",
    newName: "Nouveau nom",
    move: "Déplacer",
    moving: (name) => `Où mettre «${name}»?`,
    movingHint: "Ouvrez le dossier qui doit le contenir.",
    moveHere: "Déplacer ici",
    remove: "Supprimer",
    removing: (name) => `Supprimer «${name}» aussi sur le serveur?`,
    removingFolder: (name) => `Supprimer «${name}» et tout son contenu, aussi sur le serveur?`,
    yes: "Supprimer",
    no: "Garder",
    cancel: "Annuler",
    save: "Enregistrer",
    newFolder: "Nouveau dossier",
    folderName: "Nom du dossier",
    create: "Créer",
    close: "Fermer",
    next: "Suivant",
    previous: "Précédent",
    beginning: "Ce n'est que le début du fichier. Téléchargez-le pour voir la suite.",
    unreadable: "Le navigateur ne peut pas afficher ce fichier.",
  },
  trash: {
    title: "Corbeille",
    hint: "Ceci a été supprimé sur le serveur. Restaurer le remet là où c'était, sans jamais rien remplacer.",
    readOnly:
      "Ceci a été supprimé sur le serveur. Cet emplacement est en lecture seule, donc rien ne peut être restauré ici.",
    empty: "La corbeille est vide.",
    from: (place) => `de ${place}`,
    more: "Le serveur en a davantage. Son propre site web montre tout.",
    toFiles: "Retour aux fichiers",
    back: (name, place) =>
      place === "/" ? `«${name}» est de retour.` : `«${name}» est de retour dans ${place.slice(1)}.`,
    renamed: (name, now) => `Il y a maintenant un autre «${name}», celui-ci s'appelle donc «${now}».`,
    problems: {
      absent: "Ce n'est plus dans la corbeille.",
      changed: "Quelqu'un d'autre a modifié quelque chose au même moment. Regardez la liste encore une fois.",
      exists: "Il y a quelque chose avec ce nom à l'ancien endroit. Renommez-le ou déplacez-le d'abord.",
      full: "Il n'y a pas assez de place sur le serveur.",
      "no-folder":
        "Le dossier qui le contenait n'existe plus. Restaurez d'abord ce dossier, ou créez-en un avec son nom.",
      "no-trash":
        "Ce serveur ne montre pas de corbeille. Sur un Nextcloud, l'app «Fichiers supprimés» doit être activée.",
    },
  },
  uploads: {
    title: "Envois",
    button: "Envoyer",
    drop: "Relâchez pour envoyer ici",
    waiting: "En attente",
    sending: (percent) => `${percent} %`,
    exists: "Il y a déjà un fichier avec ce nom.",
    replace: "Remplacer",
    both: "Garder les deux",
    skip: "Passer",
    again: "Réessayer",
    broken: "La connexion a été interrompue.",
  },
  door: {
    title: "Se connecter",
    password: "Mot de passe",
    enter: "Ouvrir",
    devices: "Connectés",
    this: "ce navigateur",
    last: (ago) => `vu pour la dernière fois ${ago}`,
    end: "Déconnecter",
    endOthers: "Déconnecter tous les autres",
  },
  conflicts: {
    title: "Modifié à deux endroits",
    hint: "Le fichier a été modifié ici et sur le serveur. Les deux versions sont dans le dossier jusqu'à ce que vous décidiez.",
    both: "Garder les deux",
    mine: "Prendre la mienne",
    other: "Prendre celle du serveur",
  },
  deletions: {
    title: (count) => `${count} suppressions vous attendent`,
    hint: "Autant à la fois pourrait être une erreur. Rien n'a encore été supprimé sur le serveur.",
    yes: "Supprimer sur le serveur",
    no: "Les reprendre",
  },
  refused: "Le serveur n'accepte pas ceci",
  missing: "Ceci devrait être sur cet appareil et ne peut pas être récupéré",
  taken: (who) => `${who || "Quelqu'un d'autre"} a ouvert le fichier, il ne peut donc être que lu`,
  shared: {
    title: "Ouvert à deux endroits",
    hint: "Si vous enregistrez tous les deux, les deux versions restent. Parlez-vous d'abord, et vous vous épargnez la comparaison.",
    who: (name, who) => `${name}: ${who || "quelqu'un d'autre"} l'a aussi ouvert`,
  },
  noActivity: "Il ne s'est encore rien passé",
  noActivityHint: "Les fichiers que vous ouvrez ou modifiez apparaissent ici",
  kept: "Toujours gardé sur cet appareil",
  keptAll: "Tout est gardé sur cet appareil",
  keptAllHint: "Ce qui manque arrive tout seul, même quand d'autres l'ajoutent",
  nothingKept: "Rien n'est gardé durablement",
  nothingKeptHint: "Les fichiers vont et viennent selon la place que vous accordez",
  empty: {
    title: "Vos serveurs et vos clouds comme des dossiers ordinaires",
    body: "Ajoutez un serveur, un cloud ou un bucket. Ses fichiers apparaissent comme un dossier sur cet appareil et sont téléchargés quand vous les ouvrez.",
    add: "Ajouter un emplacement",
    examples: "Montrer des exemples",
  },
  examples: { note: "Ces emplacements sont inventés.", hide: "Masquer les exemples" },
  speed: {
    title: "Vitesse",
    hint: "Pour tous les emplacements ensemble, afin que d'autres puissent aussi utiliser la connexion.",
    upload: "Envoi",
    download: "Téléchargement",
    none: "Sans limite",
    hours: "Seulement à certaines heures",
    from: "De",
    to: "À",
    workdays: "Seulement du lundi au vendredi",
  },
  moving: {
    title: "Autre ordinateur",
    hint: "Emportez tous les emplacements dans un seul fichier. L'autre Mountli le lit sous «Ajouter un emplacement».",
    logins: "Avec les identifiants, chiffrés par un mot de passe",
    password: "Mot de passe du fichier",
    passwordHint:
      "Au moins 10 caractères. Sans lui, personne ne peut lire les identifiants dans le fichier, et personne ne peut le retrouver.",
    again: "Encore une fois le même mot de passe",
    write: "Enregistrer le fichier",
    written: (path) => `Enregistré: ${path}`,
    withoutLogins: "Les identifiants ne sont pas dans le fichier, car ils ne sortent jamais par un navigateur.",
    locked: "Ce fichier a besoin de son mot de passe",
    read: "Ajouter les emplacements",
    added: (count) =>
      count === 0
        ? "Tous les emplacements de ce fichier sont déjà ici."
        : count === 1
          ? "1 nouvel emplacement."
          : `${count} nouveaux emplacements.`,
  },
  notices: "M'avertir quand un fichier a été modifié à deux endroits, ou quand quelque chose a besoin de moi",
  atLogin: "Démarrer Mountli avec cet ordinateur, pour que les dossiers soient toujours là",
  appearance: "Apparence",
  themes: { system: "Comme le système", light: "Clair", dark: "Sombre" },
  language: "Langue",
  ownLanguage: "Comme le système",
  about: "À propos",
  version: "Version",
  licence: "Open source, licence MIT",
  documentation: "Documentation (en anglais)",
  source: "Code source",
  report: "Signaler un problème",
  problem: "Mountli n'a pas pu démarrer",
  locked: {
    title: "Cette page a besoin de son adresse complète",
    body: "Relancez Mountli avec cette commande et ouvrez l'adresse complète qu'il affiche, y compris la partie après le #.",
  },
};

export default { places, summary, detail, happened, text } satisfies Words;
