# Interface and look

<Status is="works" />

The same React code runs on computers, on phones and in a browser. It is small on purpose: Mountli is a folder first, and a window second.

## Rules of the look

- **Blue has one job.** It shows where a file is and what can be pressed. Everything else is grey. When something needs attention, it is amber. Red is only for a problem that stops you.
- **The two dots are the sign of Mountli.** Every state has its own shape, not only its own colour.
- **The mountains** appear where there is nothing else to show: at the first start and on the first page of this site.
- **System fonts in the app**, so it feels at home on each system. Figtree is the font of this site.
- **No boxes in boxes.** Lines and space separate things. Only what you can press or what sums something up has a background.

| | Light | Dark |
|---|---|---|
| Blue | `#0062d1` | `#5cb0ff` |
| Blue behind mountains | `#0064d6` | `#0a3f7e` |
| Amber | `#985700` | `#f5b64f` |
| Text | `#14181c` | `#e9ecef` |
| Quiet text | `#55606a` | `#a5afb9` |
| Page | `#ffffff` | `#1c2024` |

All of them are variables at the top of `src/styles.css`.

## Rules of the words

- Say what happened and what to do next. “Not reachable. Mountli tries again by itself.” is better than “Error 503”.
- No words from the inside: no sync, no cache, no remote, no mount. There is a device, a server, a file and a location.
- Every word is in `src/lib/words/`, `src/lib/providers.ts` or `words/`, and nowhere else.

## Languages

English comes first, and the others say the same:

- `src/lib/words/en.ts` has the words of the window. `de.ts`, `fr.ts` and `it.ts` have the same shape, so TypeScript finds what is missing.
- `words/de.json` and the files next to it have the sentences that come from elsewhere in English: labels of the forms, and what the engine says. `{}` stands for anything. The interface and the engine read the same files.

A new error in the engine needs its sentence in each of these files, otherwise a test fails. For a new language, add it in `src/lib/language.ts` and `crates/engine/src/language.rs`, and write its two files. All languages follow the rules above, and the tests refuse dashes between words. German, French and Italian are written as in Switzerland.

## How it is organised

```
src/
  App.tsx         which page is shown
  lib/engine.ts   the way to the engine, in the app and in a browser
  lib/store.ts    what the engine said last, and the current page
  lib/text.ts     the words in the language of the person
  lib/words/      every word, one file for each language
  lib/types.ts    what the engine sends
  lib/providers.ts  every service with its form
  ui/             small parts: the dots, the mountains, links
  views/          the pages
```

- **The engine is right.** The interface changes nothing by itself. It sends a call and draws the answer.
- **The page is part of the address**, so the back button of a phone or a browser works.
- **One width decides.** Under 700 pixels there is one thing at a time and a bar at the bottom. Above, the list stays on the left.

## Everybody can use it

- Everything works with the keyboard, and the focus is always visible.
- On a phone, everything you can press is at least 44 pixels high.
- Movement stops when the system asks for less of it.
- An automatic check (axe) looks at every page in light and dark for each change. It finds about half of the problems, so please try a new page with a screen reader as well.
