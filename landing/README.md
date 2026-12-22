# OpenFader website

Static site built with Astro: the landing page at `/` and the user docs at `/docs`.

The product tagline is **Control your mixer from any device**. Website copy
imports it from `src/brand.ts`; keep the repo README, package descriptions and
GitHub About consistent with it. Use direct, factual supporting copy.

```sh
cd landing
npm install
npm run dev      # local preview
npm run build    # static output in landing/dist/
```

## Layout

- `src/pages/index.astro` and `src/components/`: the landing page.
- `src/content/docs/*.md`: one Markdown file per docs page. Frontmatter sets
  the title, sidebar group and order.
- `src/layouts/DocsLayout.astro`, `src/styles/docs.css`: docs sidebar and page styles.
- `public/brand/`, `public/fonts/`: copies of files from `app/assets/`. If the
  logo or fonts change there, copy them here again.
- `public/screenshots/`: real app screenshots used on the page and in the docs.

## Writing docs

Every claim in the docs should match the app's code: exact on-screen labels,
real limits, and what depends on the connected mixer. Do not describe a
feature as working on a mixer unless it has been verified there.

## Screenshots and tablet previews

The hero uses `public/screenshots/ipad-2026-11-07/mixing-active.gif` with a
separate iPad frame. The native UI is 4:3; the frame is 2896 × 2208 with
its 2752 × 2064 screen at (72, 72). Keep these proportions when replacing media.
Reduced-motion users see the matching static raw capture. The tablet moves
slightly down as the Features section passes over it.

The feature carousel uses the five `*-framed.png` images from that directory.
Docs use the same framed captures, compact phone frames, and cropped dialog
images. Clicking a framed screenshot opens the original raw capture.
`src/lib/rehype-doc-shots.mjs` adds sizing and links at build time.

## Mixer compatibility

`src/data/compatibility.json` holds the models, features and status shown on
the compatibility page. Update it when support for a mixer changes.
