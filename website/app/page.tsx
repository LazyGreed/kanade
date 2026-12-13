import Link from "next/link";
import { ArrowRight, ArrowUpRight, BookOpen, Command, Layers, Terminal, Scan } from "lucide-react";
import Preview from "@/components/preview";
import { CodeBlock, Pre } from "fumadocs-ui/components/codeblock";
import "./overview.css";

const features = [
  [
    Layers,
    "Island",
    "Hover over the countdown to reveal Pause. Click the Island to open the timer or switch to playback controls.",
    "/docs/cli/#surfaces",
  ],
  [
    Command,
    "Launcher",
    "Open an app or search the web. Type reboot and press Enter to start a 60-second countdown you can cancel.",
    "/docs/keyboard/#keys-in-kanades-surfaces",
  ],
  [
    Scan,
    "Capture",
    "Record a window or draw a box around part of the screen. Redact private text before sharing a screenshot.",
    "/docs/capture/",
  ],
  [
    Terminal,
    "Live Activities",
    "Follow a build on the Island. Add an Abort button to stop the build from there.",
    "/docs/live-activities/",
  ],
] as const;
export default function Overview() {
  return (
    <main id="main" className="wrap">
      <section className="hero">
        <div className="intro">
          <p className="label eyebrow">Wayland desktop shell</p>
          <h1>
            An Island on
            <br />
            <em>every screen.</em>
          </h1>
          <p className="summary">
            Kanade is a desktop shell for <Link className="text-link" href="/docs/niri/">niri</Link>{" "}
            and <Link className="text-link" href="/docs/umbriel/">Umbriel</Link>. Start a timer and
            the clock turns into a countdown. Play a song and the title appears beside it.
          </p>
          <div className="actions">
            <Link className="primary" href="/docs/installation/">
              Install Kanade <ArrowRight size={19} />
            </Link>
            <Link href="/docs/">
              <BookOpen size={18} />
              Documentation
            </Link>
          </div>
        </div>
        <Preview />
      </section>
      <section className="archive" aria-labelledby="features">
        <div className="index-row">
          <p className="label">
            <span>01</span> / Shell overview
          </p>
          <Link href="/docs/">
            All guides <ArrowRight size={17} />
          </Link>
        </div>
        <h2 id="features">Inside Kanade</h2>
        {features.map(([Icon, name, description, path]) => (
          <Link className="feature" href={path} key={name}>
            <Icon size={26} strokeWidth={1.65} />
            <h3>{name}</h3>
            <p>{description}</p>
            <ArrowUpRight size={22} />
          </Link>
        ))}
      </section>
      <section className="start" aria-labelledby="start">
        <div className="index-row">
          <p className="label">
            <span>02</span> / Quick start
          </p>
          <Link href="/docs/installation/">
            Installation guide <ArrowRight size={17} />
          </Link>
        </div>
        <div className="try">
          <h2 id="start">Start a timer</h2>
          <div>
            <p>
              With Kanade running, open a terminal and run this command. The Island shows a
              25-minute countdown. Hover over the Island and select Pause.
            </p>
            <CodeBlock title="Shell">
              <Pre>
                <code>kanade timer start 25m</code>
              </Pre>
            </CodeBlock>
            <Link className="text-link" href="/docs/cli/#calendar-weather-and-timer">
              See all timer commands
            </Link>
          </div>
        </div>
      </section>
    </main>
  );
}
