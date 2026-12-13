export const repo = "https://github.com/LazyGreed/kanade";
export const groups = [
  { name: "Start here", files: ["Home", "Installation", "Niri", "Umbriel"] },
  {
    name: "Your desktop",
    files: ["Settings", "Keyboard", "Gestures", "Accessibility", "Wallpapers", "Desk", "SDDM"],
  },
  { name: "Island", files: ["Calendar", "Google-Calendar", "Capture", "Dictation"] },
  { name: "Reference", files: ["CLI", "Configuration", "Live-Activities", "Hooks"] },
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
