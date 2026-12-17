export const repo = "https://github.com/LazyGreed/kanade";
export const groups = [
  {
    name: "Start here",
    files: ["Home", "Installation", "SDDM", "Niri", "Umbriel", "Compatibility", "HDR"],
  },
  {
    name: "Your desktop",
    files: [
      "Settings",
      "Configuration",
      "Snapshots",
      "Appearance",
      "Presets",
      "Icons",
      "Studio",
      "Automation",
      "Widget-Packs",
      "App-Overrides",
      "Community",
      "Wallpapers",
      "Collections",
      "Desk",
      "Lock",
      "Motion",
      "Keyboard",
      "Gestures",
      "Accessibility",
      "Sounds",
    ],
  },
  {
    name: "Island",
    files: [
      "Island",
      "Island-Design",
      "Dock",
      "Overview",
      "Fullscreen",
      "Quick-Settings",
      "OSD",
      "Power",
      "Launcher",
      "Assistant",
      "Files",
      "Clipboard",
      "Notifications",
      "Media",
      "Focus",
      "History",
      "Health",
      "Calendar",
      "Google-Calendar",
      "Capture",
      "Recording",
      "Dictation",
    ],
  },
  {
    name: "Reference",
    files: ["CLI", "Hooks", "Live-Activities", "Plugins", "Performance", "Visual-Testing"],
  },
];
export function page(file: string) {
  const slug = file === "Home" ? "" : file.toLowerCase();
  return {
    file,
    slug,
    title: file === "Home" ? "Introduction" : file === "Niri" ? "niri" : file.replaceAll("-", " "),
    href: slug ? "/docs/" + slug + "/" : "/docs/",
  };
}
export const pages = groups.flatMap((g) => g.files.map(page));
export interface Section {
  title: string;
  heading: string;
  href: string;
  body: string;
}
