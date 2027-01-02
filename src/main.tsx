import { createRoot } from "react-dom/client";
import { App } from "./App";
import { language } from "./lib/language";
import { start } from "./lib/store";
import "./styles.css";

document.documentElement.lang = language;
createRoot(document.getElementById("root")!).render(<App />);
void start();

// The keyboard of a phone leaves less space for the page, and even less after the phone was turned.
addEventListener("resize", () => {
  const field = document.activeElement;
  if (field?.matches("input, textarea")) field.scrollIntoView({ block: "nearest" });
});
