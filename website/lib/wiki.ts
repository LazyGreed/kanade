import { readFileSync } from "node:fs";
import { unified } from "unified";
import remarkParse from "remark-parse";
import remarkGfm from "remark-gfm";
import remarkRehype from "remark-rehype";
import rehypeSlug from "rehype-slug";
import { visit } from "unist-util-visit";
import { toString } from "hast-util-to-string";
import { repo, pages, type Section } from "./navigation";

const parser = unified().use(remarkParse).use(remarkGfm).use(remarkRehype).use(rehypeSlug);
export function wiki({ file, title, href }: (typeof pages)[number]) {
  const source = readFileSync("../docs/wiki/" + file + ".md", "utf8");
  const tree = parser.runSync(parser.parse(source));
  const sections: Section[] = [{ title, heading: "", href, body: "" }];
  const toc = [];
  const heading = tree.children.shift();
  if (!heading || heading.type !== "element" || heading.tagName !== "h1")
    throw Error(file + " needs a title");
  for (const item of tree.children) {
    if (item.type !== "element") continue;
    if (item.tagName === "h2" || item.tagName === "h3") {
      const url = "#" + item.properties.id;
      const label = toString(item);
      toc.push({ title: label, url, depth: Number(item.tagName[1]) });
      sections.push({ title, href: href + url, heading: label, body: "" });
    } else {
      sections[sections.length - 1].body += toString(item).replace(/\s+/g, " ").trim() + " ";
    }
  }
  visit(tree, "element", (node) => {
    if (node.tagName !== "a") return;
    const url = String(node.properties.href);
    if (url.startsWith("#") || /^https?:/.test(url)) return;
    const [path, anchor] = url.split("#");
    const target = pages.find((p) => p.file + ".md" === path);
    node.properties.href = target
      ? target.href + (anchor ? "#" + anchor : "")
      : new URL(url, repo + "/blob/main/docs/wiki/").href;
  });
  return { tree, toc, sections, heading: file === "Home" ? "Introduction" : toString(heading) };
}
