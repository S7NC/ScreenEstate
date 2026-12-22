import type { Language } from "./types";

const en = {
  preview: "Import listings for a preview. Nothing is published until you review and approve it.",
  consent: "I own or legally control this website and have the rights to publish its public text and images under CC0.",
  source: "Import source",
  sourceUrl: "Website URL",
  sourceHelp: "Changing this import source does not change your public profile.",
  sourceInvalid: "Enter a public HTTPS website with port 443 or no port, no login details, spaces or #fragment. Local addresses and IP addresses are not supported.",
  start: "Start import",
};

export type ListingImportKey = keyof typeof en;

const messages: Record<Language, Record<ListingImportKey, string>> = {
  en,
  nl: {
    preview: "Importeer advertenties om ze vooraf te bekijken. Er wordt niets gepubliceerd voordat je het nakijkt en goedkeurt.",
    consent: "Ik bezit deze website of heb er rechtmatig zeggenschap over en heb de rechten om de openbare teksten en afbeeldingen ervan onder CC0 te publiceren.",
    source: "Importbron",
    sourceUrl: "Website-URL",
    sourceHelp: "Deze importbron wijzigen verandert je openbare profiel niet.",
    sourceInvalid: "Vul een openbare HTTPS-website in met poort 443 of geen poort, zonder inloggegevens, spaties of #fragment. Lokale adressen en IP-adressen worden niet ondersteund.",
    start: "Import starten",
  },
  fr: {
    preview: "Importez les annonces pour un aper\u00e7u. Rien n\u2019est publi\u00e9 avant votre v\u00e9rification et votre approbation.",
    consent: "Ce site web m\u2019appartient ou je le contr\u00f4le l\u00e9galement, et je dispose des droits pour publier ses textes et images publics sous CC0.",
    source: "Source d\u2019importation",
    sourceUrl: "URL du site web",
    sourceHelp: "Modifier cette source d\u2019importation ne modifie pas votre profil public.",
    sourceInvalid: "Indiquez un site HTTPS public avec le port 443 ou aucun port, sans identifiants, espaces ni #fragment. Les adresses locales et les adresses IP ne sont pas prises en charge.",
    start: "D\u00e9marrer l\u2019import",
  },
  de: {
    preview: "Importiere Angebote zur Vorschau. Nichts wird ver\u00f6ffentlicht, bevor du es gepr\u00fcft und freigegeben hast.",
    consent: "Diese Website geh\u00f6rt mir oder ich verf\u00fcge rechtm\u00e4\u00dfig \u00fcber sie und habe die Rechte, ihre \u00f6ffentlichen Texte und Bilder unter CC0 zu ver\u00f6ffentlichen.",
    source: "Importquelle",
    sourceUrl: "Website-URL",
    sourceHelp: "Eine \u00c4nderung dieser Importquelle \u00e4ndert dein \u00f6ffentliches Profil nicht.",
    sourceInvalid: "Gib eine \u00f6ffentliche HTTPS-Website mit Port 443 oder ohne Port an, ohne Anmeldedaten, Leerzeichen oder #Fragment. Lokale Adressen und IP-Adressen werden nicht unterst\u00fctzt.",
    start: "Import starten",
  },
};

export function listingImportCopy(language: Language, key: ListingImportKey): string {
  return messages[language][key];
}
