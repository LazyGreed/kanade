"use client";
import { useState, useEffect } from "react";
import {
  Wifi,
  Volume2,
  BatteryFull,
  Timer,
  Pause,
  Play,
  RotateCcw,
  CalendarDays,
} from "lucide-react";

const modes = ["Clock", "Timer", "Date"] as const;
type Mode = (typeof modes)[number];
const digits = (n: number) => String(n).padStart(2, "0");
const format = (n: number) => digits(Math.floor(n / 60)) + ":" + digits(n % 60);

function Countdown() {
  const [seconds, setSeconds] = useState(1500);
  const [end, setEnd] = useState(() => Date.now() + 1500000);
  const running = !!end && seconds > 0;
  useEffect(() => {
    if (!running) return;
    const id = setInterval(
      () => setSeconds(Math.max(0, Math.ceil((end - Date.now()) / 1000))),
      1000,
    );
    return () => clearInterval(id);
  }, [end, running]);
  function reset() {
    setSeconds(1500);
    setEnd(Date.now() + 1500000);
  }
  return (
    <>
      <Timer size={19} aria-hidden="true" />
      <span>{format(seconds)}</span>
      <button
        type="button"
        aria-label={running ? "Pause timer" : "Start timer"}
        onClick={() => {
          if (seconds === 0) reset();
          else setEnd(running ? 0 : Date.now() + seconds * 1000);
        }}
      >
        {running ? (
          <Pause size={17} fill="currentColor" aria-hidden="true" />
        ) : (
          <Play size={17} fill="currentColor" aria-hidden="true" />
        )}
      </button>
      <button type="button" aria-label="Reset timer" onClick={reset}>
        <RotateCcw size={18} aria-hidden="true" />
      </button>
    </>
  );
}
export default function Preview() {
  const [mode, setMode] = useState<Mode>("Clock");
  const [now, setNow] = useState<Date>();
  useEffect(() => {
    let id: ReturnType<typeof setTimeout>;
    function update() {
      const date = new Date();
      setNow(date);
      id = setTimeout(update, 60_000 - (date.getTime() % 60_000));
    }
    update();
    return () => clearTimeout(id);
  }, []);
  return (
    <figure className="preview">
      <div className="landscape">
        <div
          role="img"
          aria-label="Cobalt print of snow-capped peaks above a lake and pine forest"
          className="print"
        />
        <div className={"island " + mode.toLowerCase()}>
          {mode === "Timer" ? (
            <Countdown />
          ) : (
            <button
              type="button"
              aria-label="Preview a 25-minute timer"
              onClick={() => setMode("Timer")}
            >
              {mode === "Clock" ? (
                <>
                  <span>
                    {now ? digits(now.getHours()) + ":" + digits(now.getMinutes()) : "--:--"}
                  </span>
                  <Wifi size={18} aria-hidden="true" />
                  <Volume2 size={18} aria-hidden="true" />
                  <BatteryFull size={22} aria-hidden="true" />
                </>
              ) : (
                <>
                  <CalendarDays size={18} aria-hidden="true" />
                  <span>
                    {now
                      ? now.toLocaleDateString("en", {
                          weekday: "short",
                          day: "numeric",
                          month: "short",
                        })
                      : "---, -- ---"}
                  </span>
                </>
              )}
            </button>
          )}
        </div>
      </div>
      <figcaption>
        <span className="label">
          Fig. 01 <span>/</span> The Island
        </span>
        <div role="group" aria-label="Island preview">
          {modes.map((m) => (
            <button type="button" key={m} aria-pressed={mode === m} onClick={() => setMode(m)}>
              {m}
            </button>
          ))}
        </div>
      </figcaption>
    </figure>
  );
}
