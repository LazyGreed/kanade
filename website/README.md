# Kanade website

Run these commands from `website/` in a Kanade checkout with Node.js 22.13+ and npm.

```sh
npm ci
npm run dev
```

Edit the guides in [docs/wiki](../docs/wiki/). Register new files in [lib/navigation.ts](lib/navigation.ts). Next.js exports each guide and a local search index. Open search with Ctrl+K or Cmd+K.

```sh
npm run lint
npm run build
npm test
```

The tests check the exported pages, links, heading anchors and search results against the wiki. Serve `out/` at the root of a static HTTPS site. The copy buttons use the browser clipboard API, which requires a secure context.
