import Link from "next/link";
import { notFound } from "next/navigation";
import { Fragment, jsx, jsxs } from "react/jsx-runtime";
import { unified } from "unified";
import rehypeReact from "rehype-react";
import { CodeBlock, Pre } from "fumadocs-ui/components/codeblock";
import { ArrowLeft, ArrowRight, ChevronDown } from "lucide-react";
import { groups, pages, page, repo } from "@/lib/navigation";
import { wiki } from "@/lib/wiki";
import Contents from "@/components/contents";
import "./guide.css";

export const dynamicParams = false;
export function generateStaticParams() {
  return pages.map((p) => ({ slug: p.slug ? [p.slug] : [] }));
}
type Props = { params: Promise<{ slug?: string[] }> };
async function current({ params }: Props) {
  const { slug } = await params;
  return pages.find((p) => p.slug === (slug ?? []).join("/")) ?? notFound();
}
export async function generateMetadata(props: Props) {
  const doc = await current(props);
  return {
    title: doc.title + " — Documentation",
    description: wiki(doc).sections.find((s) => s.body.trim())?.body.slice(0, 160) ?? "",
  };
}
const renderer = unified().use(rehypeReact, {
  Fragment,
  jsx,
  jsxs,
  passNode: true,
  components: {
    pre({ node, children }) {
      const code = node?.children[0];
      const lang =
        code?.type === "element"
          ? String(code.properties.className ?? "").replace("language-", "")
          : "";
      return (
        <CodeBlock title={lang || "Text"}>
          <Pre>{children}</Pre>
        </CodeBlock>
      );
    },
    table({ children }) {
      return (
        <div className="table-region" role="region" aria-label="Scrollable table" tabIndex={0}>
          <table>{children}</table>
        </div>
      );
    },
    a({ href, children }) {
      return href?.startsWith("/") ? (
        <Link href={href}>{children}</Link>
      ) : (
        <a href={href}>{children}</a>
      );
    },
  },
});
export default async function Guide(props: Props) {
  const doc = await current(props);
  const { heading, tree, toc } = wiki(doc);
  const n = pages.indexOf(doc);
  const prev = pages[n - 1],
    next = pages[n + 1];
  const renderSidebar = (label: string) => (
    <nav aria-label={label} className="guides">
      {groups.map((g) => (
        <div key={g.name}>
          <p className="label">{g.name}</p>
          {g.files.map(page).map((p) => (
            <Link
              key={p.slug}
              href={p.href}
              aria-current={p.slug === doc.slug ? "page" : undefined}
            >
              {p.title}
            </Link>
          ))}
        </div>
      ))}
    </nav>
  );
  return (
    <main className="wrap doc-grid" id="main">
      <aside className="side">{renderSidebar("Guides")}</aside>
      <details className="small-side" key={doc.slug}>
        <summary>
          Documentation <ChevronDown size={17} aria-hidden="true" />
        </summary>
        {renderSidebar("Mobile guides")}
      </details>
      <article>
        <div className="label text-cobalt-deep">
          Documentation / {groups.find((g) => g.files.includes(doc.file))?.name}
        </div>
        <h1>{heading}</h1>
        {toc.length > 1 && (
          <details className="inline-toc" key={doc.slug}>
            <summary>On this page</summary>
            <nav aria-label="On this page (mobile)">
              {toc.map((i) => (
                <a key={i.url} href={i.url}>
                  {i.title}
                </a>
              ))}
            </nav>
          </details>
        )}
        <div className="writing">{renderer.stringify(tree)}</div>
        <a className="source-link" href={repo + "/blob/main/docs/wiki/" + doc.file + ".md"}>
          View source on GitHub ↗
        </a>
        <nav className="pager" aria-label="Adjacent guides">
          {prev && (
            <Link href={prev.href} rel="prev">
              <ArrowLeft size={18} aria-hidden="true" />
              {prev.title}
            </Link>
          )}
          {next && (
            <Link href={next.href} rel="next" className="ml-auto">
              {next.title}
              <ArrowRight size={18} aria-hidden="true" />
            </Link>
          )}
        </nav>
      </article>
      <aside className="on-page">{toc.length > 0 && <Contents items={toc} />}</aside>
    </main>
  );
}
