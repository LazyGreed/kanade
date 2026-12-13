import Link from "next/link";
import { ArrowRight, ArrowUpRight, BookOpen, Command, Layers, Terminal, Scan } from "lucide-react";
import Preview from "@/components/preview";
import { CodeBlock, Pre } from "fumadocs-ui/components/codeblock";
import "./overview.css";

const features = [
  [
    Layers,
    "Island",
    "See a timer beside the current track. Open the Island to pause the countdown or change the music.",
    "/docs/cli/#surfaces",
  ],
  [
    Command,
    "Launcher",
    "Find an app, search the web or type a session command. Type reboot to start a countdown you can cancel.",
    "/docs/keyboard/#keys-in-kanades-surfaces",
  ],
  [
    Scan,
    "Capture",
    "Select a region, annotate a screenshot or record a window on niri.",
    "/docs/capture/",
  ],
  [
    Terminal,
    "Live Activities",
    "Send build progress to the Island from a script. Add buttons to act on it without leaving your workspace.",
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
            Your desktop,
            <br />
            <em>in one place.</em>
          </h1>
          <p className="summary">
            Kanade is a desktop shell for niri and Umbriel, written in Rust. The Island brings your
            apps, notifications and media controls to the edge of your screen.
          </p>
          <div className="actions">
            <Link className="primary" href="/docs/installation/">
              Get started <ArrowRight size={19} />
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
