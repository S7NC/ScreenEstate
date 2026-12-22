# Local Font Assets

Unmodified font binaries from the official `google/fonts` repository, pinned to
commit `ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9` (2026-12-18).
The upstream family directories provide TTF, not WOFF2. No conversion, subsetting,
font installation, or runtime download was performed. Italic is not included.

| File | Family / Style | Weight | Size (bytes) |
| --- | --- | --- | --- |
| `CormorantGaramond[wght].ttf` | Cormorant Garamond / normal, variable | `wght` 300-700, default 300 | 1,195,560 |
| `LaBelleAurore.ttf` | La Belle Aurore / normal, static | 400 | 59,364 |

Cormorant's internal default name is Light (version 4.001); regular weight is
400 within the variable range. La Belle Aurore reports version 1.001 2001.
The application's font face declares the full weight range, and editorial
headings explicitly select weight 400. The readable sans-serif UI is unchanged.

## Immutable Sources

- [Cormorant Garamond binary](https://raw.githubusercontent.com/google/fonts/ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9/ofl/cormorantgaramond/CormorantGaramond%5Bwght%5D.ttf)
- [Cormorant Garamond license](https://raw.githubusercontent.com/google/fonts/ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9/ofl/cormorantgaramond/OFL.txt)
- [La Belle Aurore binary](https://raw.githubusercontent.com/google/fonts/ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9/ofl/labelleaurore/LaBelleAurore.ttf)
- [La Belle Aurore license](https://raw.githubusercontent.com/google/fonts/ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9/ofl/labelleaurore/OFL.txt)

## Licensing

Both families use the SIL Open Font License 1.1, allowing bundling and embedding
with an application subject to its conditions. Preserve and distribute each
family's complete copyright notice and license with its font:

- `public/licenses/fonts/CormorantGaramond-OFL.txt`: Copyright 2015 the Cormorant Project Authors.
- `public/licenses/fonts/LaBelleAurore-OFL.txt`: Copyright (c) 2010, Kimberly Geswein.

Both binaries report OS/2 `fsType = 0` (no embedding restriction in that field).
The full OFL terms still apply.

License paths above are relative to the repository root. Vite uses its default
`public/` directory and copies its contents unchanged into `dist/`, independently
of CSS imports. The licenses therefore ship as
`dist/licenses/fonts/CormorantGaramond-OFL.txt` and
`dist/licenses/fonts/LaBelleAurore-OFL.txt`, available at the frontend paths
`/licenses/fonts/CormorantGaramond-OFL.txt` and
`/licenses/fonts/LaBelleAurore-OFL.txt`. Tauri's configured `frontendDist` is
`../dist`, so these files are included with the packaged frontend for offline
access. Font binaries remain under `src/assets/fonts/` for CSS asset references.
The production frontend build was checked for both emitted font assets and both
copied licenses. The native development app was launched; a new release installer
was not built for this styling change.

## Integrity

Downloaded binaries and separately preserved license files match the Git blob
IDs reported by the pinned official repository:

| File | Upstream Git Blob ID |
| --- | --- |
| `CormorantGaramond[wght].ttf` | `d992a83ce525c330fad3a19087746bcb2dc038ee` |
| `LaBelleAurore.ttf` | `df0b59ef27b8bb8e315cbf558a395469109038d6` |
| `public/licenses/fonts/CormorantGaramond-OFL.txt` | `507d70f4565352dbfcf2dfc9b42eb092b57c0be8` |
| `public/licenses/fonts/LaBelleAurore-OFL.txt` | `06117d9dfe08e8ac9818115cc1898c05a197c27f` |

Binary SHA-256 digests:

```text
b20b7d9626dd956b2c5e558692ad328b1f19e3275e2782db4fa07670d83f35e0  CormorantGaramond[wght].ttf
ed67462999e05f0cdac92f686374661e4d68c56fdcd7d05725c6df7b41eabd2a  LaBelleAurore.ttf
```

## Coverage Inspection

Inspected on macOS using CoreText/CoreGraphics directly from each local binary,
without installing fonts or dependencies. Cormorant contains 3,241 glyphs;
La Belle Aurore contains 354. Character-set membership checks passed for both:

- All 95 printable ASCII characters (U+0020-U+007E).
- All 62 Latin-1 letters U+00C0-U+00FF, excluding multiplication and division.
  This includes common EN/NL/FR/DE precomposed accented letters and lowercase
  German sharp S (U+00DF).
- French OE/oe ligatures (U+0152/U+0153) and uppercase Y diaeresis (U+0178).
- Nonbreaking space, guillemets, en/em dashes, curly single/double quotes,
  ellipsis, and euro sign (11 checked code points).

Cormorant additionally passed checks for Dutch IJ/ij ligatures
(U+0132/U+0133), German capital sharp S (U+1E9E), and combining grave, acute,
circumflex, tilde, diaeresis, ring, and cedilla
(U+0300/U+0301/U+0302/U+0303/U+0308/U+030A/U+0327).
La Belle Aurore lacks all ten of those additional code points. Ordinary Dutch
`IJ`/`ij` uses supported ASCII letters, but encoded ligatures need fallback.
German uppercase sharp S also needs fallback in La Belle Aurore. Precomposed
accents are covered; decomposed combining sequences need separate shaping
verification and may need fallback or normalization during future integration.

The acquisition checks above verify metadata and selected character coverage,
not language-wide shaping or mark positioning. Application browser tests also
verify successful same-origin font requests and loaded font faces across the
four supported UI languages, alongside responsive screenshots and overflow
checks. They do not certify every glyph or every native WebView/platform.
