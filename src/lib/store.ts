import { create } from "zustand";
import { call, signIn, toProblem } from "./engine";
import { parse, type Route } from "./route";
import type { Overview, Problem, Theme } from "./types";

type Store = { overview: Overview | null; problem: Problem | null; route: Route };

export const useStore = create<Store>(() => ({
  overview: null,
  problem: null,
  route: { page: "locations", id: null },
}));

const dark = window.matchMedia("(prefers-color-scheme: dark)");

function paint(): void {
  const theme = useStore.getState().overview?.settings.theme ?? "system";
  document.documentElement.dataset.theme = theme === "system" ? (dark.matches ? "dark" : "light") : theme;
}

/** Every call that changes something answers with the new overview. */
async function change(name: string, params: object = {}): Promise<void> {
  try {
    useStore.setState({ overview: await call<Overview>(name, params), problem: null });
  } catch (reason) {
    useStore.setState({ problem: toProblem(reason) });
  }
  paint();
}

export const setTheme = (theme: Theme) => change("settings.set", { settings: { theme } });
export const showExamples = (on: boolean) => change("examples.show", { on });

export async function start(): Promise<void> {
  paint();
  dark.addEventListener("change", paint);
  await signIn().catch(() => {});
  const follow = () => useStore.setState({ route: parse(location.hash) });
  addEventListener("hashchange", follow);
  follow();
  await change("overview");
  // After the first picture is really on the screen.
  if (useStore.getState().overview) requestAnimationFrame(() => setTimeout(() => void call("ready"), 0));
}
