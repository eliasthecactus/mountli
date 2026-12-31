import { useSyncExternalStore } from "react";

// A phone, or a narrow window. `styles.css` uses the same width.
const query = window.matchMedia("(max-width: 700px)");

const subscribe = (changed: () => void) => {
  query.addEventListener("change", changed);
  return () => query.removeEventListener("change", changed);
};

export const useNarrow = () => useSyncExternalStore(subscribe, () => query.matches);
