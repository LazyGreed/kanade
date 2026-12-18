"use client";
import { usePathname } from "next/navigation";
import { useEffect, useRef, useState } from "react";
import { ArrowUpRight, Check, Monitor, Sun, Moon, Menu, X } from "lucide-react";
import { useTheme } from "next-themes";
import Link from "next/link";
import { repo } from "@/lib/navigation";
import Search from "./search";

const themes = [
  ["system", Monitor],
  ["light", Sun],
  ["dark", Moon],
] as const;
function Appearance() {
  const { theme, setTheme } = useTheme();
  const menu = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    const id = requestAnimationFrame(() => setReady(true));
    return () => cancelAnimationFrame(id);
  }, []);
  const selected = ready ? theme : "system";
  const Icon = themes.find(([name]) => name === selected)?.[1] ?? Monitor;
  return (
    <div className="appearance">
      <button
        type="button"
        className="icon"
        ref={trigger}
        aria-label="Appearance"
        aria-haspopup="true"
        title="Appearance"
        popoverTarget="appearance"
      >
        <Icon size={21} aria-hidden="true" />
      </button>
      <div popover="auto" ref={menu} id="appearance" role="group" aria-label="Appearance">
        {themes.map(([name, Glyph]) => (
          <button
            type="button"
            key={name}
            aria-pressed={selected === name}
            onClick={() => {
              setTheme(name);
              menu.current?.hidePopover();
              trigger.current?.focus();
            }}
          >
            <Glyph size={18} aria-hidden="true" />
            {name[0].toUpperCase() + name.slice(1)}
            {name === selected && <Check className="ml-auto" size={16} aria-hidden="true" />}
          </button>
        ))}
      </div>
    </div>
  );
}
function Navigation({ label = "Main" }: { label?: string }) {
  const path = usePathname();
  return (
    <nav aria-label={label}>
      <Link aria-current={path === "/" ? "page" : undefined} href="/">
        Overview
      </Link>
      <Link aria-current={path.startsWith("/docs") ? "page" : undefined} href="/docs/">
        Documentation
      </Link>
      <a href={repo}>
        GitHub <ArrowUpRight size={16} aria-hidden="true" />
      </a>
    </nav>
  );
}
export default function Header() {
  const menu = useRef<HTMLDialogElement>(null);
  const header = useRef<HTMLElement>(null);
  useEffect(() => {
    const update = () => {
      const y = window.scrollY;
      if (y > 48 || y < 16) header.current?.classList.toggle("compact", y > 48);
    };
    update();
    window.addEventListener("scroll", update, { passive: true });
    return () => window.removeEventListener("scroll", update);
  }, []);
  return (
    <header ref={header} className="site-header">
      <div className="wrap head-row">
        <Link className="wordmark" href="/">
          <svg aria-hidden="true" width="32" height="32" viewBox="0 0 36 36">
            <path fill="currentColor" d="M1 2h8v32H1zM11 17 24 2h11L21 17zM11 19h10l14 15H24z" />
          </svg>
          Kanade
        </Link>
        <Navigation label="Main" />
        <div className="flex items-center ml-auto">
          <Search />
          <Appearance />
          <button
            type="button"
            className="icon menu-trigger"
            aria-label="Open navigation"
            onClick={() => menu.current?.showModal()}
          >
            <Menu size={22} aria-hidden="true" />
          </button>
        </div>
        <dialog
          className="mobile-menu"
          ref={menu}
          aria-label="Site navigation"
          onClick={(e) => {
            if ((e.target as Element).closest("a,button") || e.target === menu.current)
              menu.current?.close();
          }}
        >
          <div>
            <button type="button" className="icon ml-auto" aria-label="Close menu">
              <X aria-hidden="true" />
            </button>
            <Navigation label="Mobile navigation" />
          </div>
        </dialog>
      </div>
    </header>
  );
}
