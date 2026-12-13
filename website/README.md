# Kanade website

Use Node.js 22.13+ and npm. Run the following from `website/` in a Kanade checkout.

```sh
npm ci
npm run dev
```

## Add a guide

1. Edit [docs/wiki](../docs/wiki/) in the repository. Link guides by filename, for example `[niri](Niri.md)`.
2. Register a new guide in [lib/navigation.ts](lib/navigation.ts) using the filename without `.md`. For example, `Niri` maps to `/docs/niri/`.
3. Check the page and search for a heading with Ctrl+K or Cmd+K.

## Check the export

Build before testing. The tests read the generated files in `out/`.

```sh
npm run lint
npm run build
npm test
```

The tests check the exported pages, links, heading anchors and search results against the wiki. Serve `out/` at the root of a static HTTPS site. The copy buttons use the browser clipboard API, which requires a secure context.
