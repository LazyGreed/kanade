import type { Metadata } from "next";
import { RootProvider } from "fumadocs-ui/provider/next";
import "@fontsource-variable/instrument-sans/index.css";
import "@fontsource/instrument-serif/latin-400-italic.css";
import "@fontsource/ibm-plex-mono/latin-400.css";
import "@fontsource/ibm-plex-mono/latin-500.css";
import "./globals.css";
import Header from "@/components/header";
import { repo } from "@/lib/navigation";

export const metadata: Metadata = {
  title: { default: "Kanade · Wayland desktop shell", template: "%s · Kanade" },
  description:
    "Kanade is a Wayland desktop shell written in Rust. Set up the Island, Dock, notifications and lock screen on niri or Umbriel.",
};
export default function Layout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" suppressHydrationWarning>
      <body>
        <RootProvider
          search={{ enabled: false }}
          theme={{
            defaultTheme: "system",
            enableSystem: true,
            hotKey: false,
            storageKey: "kanade-theme",
            attribute: "class",
          }}
        >
          <a className="skip" href="#main">
            Skip to content
          </a>
          <Header />
          {children}
          <footer className="wrap">
            <div className="flex flex-wrap justify-between items-center gap-5 border-t border-rules py-8 text-sm text-graphite">
              <span>Kanade · Wayland desktop shell</span>
              <div className="flex gap-6">
                <a href={repo + "/blob/main/LICENSE"}>Apache 2.0</a>
                <a href={repo}>GitHub ↗</a>
              </div>
            </div>
          </footer>
        </RootProvider>
      </body>
    </html>
  );
}
