"use client";
import { AnchorProvider, TOCItem, type TableOfContents } from "fumadocs-core/toc";
export default function Contents({ items }: { items: TableOfContents }) {
  return (
    <AnchorProvider toc={items} single>
      <nav aria-label="On this page" className="contents-list">
        <p className="label">On this page</p>
        {items.map((i) => (
          <TOCItem key={i.url} href={i.url} data-depth={i.depth}>
            {i.title}
          </TOCItem>
        ))}
      </nav>
    </AnchorProvider>
  );
}
