import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, existsSync } from "node:fs";
import { parse } from "parse5";

const wiki = readdirSync("../docs/wiki").filter((f) => f.endsWith(".md") && !f.startsWith("_"));
const paths = [
  "/",
  ...wiki.map((f) => (f === "Home.md" ? "/docs/" : "/docs/" + f.slice(0, -3).toLowerCase() + "/")),
];
const index = JSON.parse(readFileSync("out/search.json", "utf8"));
function* elements(node) {
  if (node.tagName) yield node;
  for (const c of node.childNodes ?? []) yield* elements(c);
}
const routes = new Map(
  paths.map((path) => {
    const html = parse(readFileSync("out" + path + "index.html", "utf8"));
    const ids = new Set();
    const links = [];
    for (const tag of elements(html)) {
      for (const { name, value } of tag.attrs) {
        if (name === "id") ids.add(value);
        if (tag.tagName === "a" && name === "href") links.push(value);
      }
    }
    return [path, { ids, links }];
  }),
);
function check(path, href) {
  const url = new URL(href, "https://site.invalid" + path);
  const base = "https://github.com/LazyGreed/kanade/blob/main/";
  if (url.href.startsWith(base))
    assert.ok(existsSync("../" + url.pathname.slice("/LazyGreed/kanade/blob/main/".length)), href);
  if (url.origin !== "https://site.invalid") return;
  const page = routes.get(url.pathname);
  assert.ok(page, path + " links to missing " + href);
  if (url.hash)
    assert.ok(
      page.ids.has(decodeURIComponent(url.hash.slice(1))),
      path + " links to missing " + href,
    );
}
for (const [path, { links }] of routes)
  test(path, () => {
    assert.ok(links.length > 0);
    for (const href of links) check(path, href);
    if (path !== "/")
      assert.ok(
        index.some((row) => row.href === path),
        "Missing from search index",
      );
  });
test("search results link to exported sections", () => {
  for (const row of index) check("/", row.href);
});
