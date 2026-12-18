"use client";
import Link from "next/link";
import { Search as Lens, ArrowRight, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { pages, type Section } from "@/lib/navigation";

function matches(index: Section[], query: string) {
  const phrase = query.trim().toLowerCase();
  if (!phrase) return pages.slice(0, 6).map((p) => ({ ...p, heading: "", body: "" }));
  const words = phrase.split(/\s+/);
  return index
    .flatMap((section) => {
      const { title, heading, body } = section;
      const label = (heading || title).toLowerCase();
      const full = (title + " " + heading + " " + body).toLowerCase();
      if (!words.every((w) => full.includes(w))) return [];
      const score =
        label === phrase
          ? 4
          : label.startsWith(phrase)
            ? 3
            : label.includes(phrase)
              ? 2
              : full.includes(phrase)
                ? 1
                : 0;
      const position = Math.max(0, body.toLowerCase().indexOf(words[0]) - 36);
      return [
        {
          ...section,
          score,
          body:
            (position ? "…" : "") +
            body.slice(position, position + 125) +
            (body.length > position + 125 ? "…" : ""),
        },
      ];
    })
    .sort((a, b) => b.score - a.score)
    .slice(0, 30);
}
export default function Search() {
  const dialog = useRef<HTMLDialogElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const loading = useRef(false);
  const [index, setIndex] = useState<Section[]>([]);
  const [query, setQuery] = useState("");
  const [failed, setFailed] = useState(false);
  const results = matches(index, query);
  async function load() {
    if (loading.current) return;
    loading.current = true;
    setFailed(false);
    try {
      const response = await fetch("/search.json");
      if (!response.ok) throw Error();
      setIndex(await response.json());
    } catch {
      setFailed(true);
    } finally {
      loading.current = false;
    }
  }
  useEffect(() => {
    const shortcut = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        if (!document.querySelector("dialog[open]")) {
          const button = document.getElementById("open-search");
          if (document.activeElement === document.body) button?.focus();
          button?.click();
        } else if (dialog.current?.open) field.current?.focus();
      }
    };
    document.addEventListener("keydown", shortcut);
    return () => document.removeEventListener("keydown", shortcut);
  }, []);
  return (
    <>
      <button
        type="button"
        id="open-search"
        className="search-trigger"
        aria-label="Search documentation"
        aria-keyshortcuts="Control+k Meta+k"
        onClick={() => {
          dialog.current?.showModal();
          field.current?.focus();
          if (!index.length) load();
        }}
      >
        <Lens size={18} aria-hidden="true" />
        <span>Search</span>
        <kbd>Ctrl K</kbd>
      </button>
      <dialog
        ref={dialog}
        className="search-dialog"
        aria-label="Search documentation"
        onClose={() => setQuery("")}
        onClick={(e) => {
          if (e.target === dialog.current) dialog.current.close();
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Escape") {
            e.preventDefault();
            e.currentTarget.close();
            return;
          }
          const links = Array.from(e.currentTarget.querySelectorAll("a"));
          if (e.key === "Enter" && e.target === field.current) {
            e.preventDefault();
            links[0]?.click();
            return;
          }
          if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
          e.preventDefault();
          const active = links.indexOf(document.activeElement as HTMLAnchorElement);
          const next = active + (e.key === "ArrowDown" ? 1 : -1);
          (links[next] ?? field.current)?.focus();
        }}
      >
        <div>
          <div className="flex items-center gap-3 py-2 pl-5 pr-2 border-b border-rules">
            <Lens size={20} aria-hidden="true" />
            <input
              type="search"
              autoComplete="off"
              ref={field}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              aria-label="Search documentation"
              placeholder="Search documentation"
              className="min-w-0 flex-1 py-2"
            />
            <button
              type="button"
              className="icon"
              aria-label="Close search"
              onClick={() => dialog.current?.close()}
            >
              <X size={19} aria-hidden="true" />
            </button>
          </div>
          <div className="search-results">
            {failed && query.trim() ? (
              <p role="alert">
                Couldn’t load the index.{" "}
                <button type="button" className="underline" onClick={load}>
                  Retry
                </button>
              </p>
            ) : query.trim() && !index.length ? (
              <p role="status">Loading index…</p>
            ) : !results.length ? (
              <p role="status">
                No results.{" "}
                <button
                  type="button"
                  className="underline"
                  onClick={() => {
                    setQuery("");
                    field.current?.focus();
                  }}
                >
                  Clear search
                </button>
              </p>
            ) : (
              results.map(({ title, href, heading, body }) => (
                <Link key={href} href={href} onClick={() => dialog.current?.close()}>
                  <span>
                    <strong>
                      {title}
                      {heading ? " / " + heading : ""}
                    </strong>
                    {body && <small>{body}</small>}
                  </span>
                  <ArrowRight size={18} aria-hidden="true" />
                </Link>
              ))
            )}
          </div>
        </div>
      </dialog>
    </>
  );
}
