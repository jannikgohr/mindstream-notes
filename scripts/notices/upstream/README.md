# Upstream copies for the notices

[`generate.mjs`](../generate.mjs) quotes these files in
`static/THIRD-PARTY-NOTICES.txt`. They come from neither a lockfile nor an
installed package, so they are pinned here. When the part they belong to
changes version, fetch the file again from the new version, rerun
`pnpm notices` and read the diff.

| File                        | What it is                                                                        | Source                                                                                                                                                       |
| --------------------------- | --------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `GPL-2`                     | GNU GPL 2.0 text                                                                  | Ubuntu `base-files` 14ubuntu6.2, `/usr/share/common-licenses/GPL-2`                                                                                          |
| `liberation-exceptions.txt` | Red Hat's exceptions to the GPL for Liberation fonts 1.x                          | Ubuntu `fonts-liberation-sans-narrow` 1:1.07.6-4build1, `/usr/share/doc/fonts-liberation-sans-narrow/copyright`, lines 10-33, with the Debian indent removed |
| `harfbuzz-COPYING`          | HarfBuzz licence                                                                  | https://github.com/harfbuzz/harfbuzz/blob/e079dd20/COPYING, the revision harfbuzzjs 0.3.6 builds                                                             |
| `adobe-afm-notice.txt`      | Adobe's notice for the core 14 AFM files                                          | https://github.com/apache/pdfbox/blob/trunk/LICENSE.txt, lines 243-249                                                                                       |
| `typst-NOTICE`              | Typst's notice, which its crates do not ship                                      | https://github.com/typst/typst/blob/v0.15.1/NOTICE                                                                                                           |
| `lppl-1-3c.txt`             | LaTeX Project Public License 1.3c                                                 | https://www.latex-project.org/lppl/lppl-1-3c.txt (CTAN)                                                                                                      |
| `hypher/*.tex`              | The leading comment of each pattern file, up to the first line that is no comment | https://github.com/typst/hypher/tree/v0.1.8/patterns                                                                                                         |

`pdfmake-bundle/` holds the licence files of the libraries pdfmake's prebuilt
bundle carries that are not installed here, from their npm packages: core-js
3.50.0, the version the bundle names, and expose-loader 5.0.1 and file-saver
2.0.5, the lowest versions pdfmake 0.3.12's `devDependencies` allow.

The typst-assets notice and the ICU data licence come from their crates, the
pica licence and the PDF font metrics from their npm packages.
