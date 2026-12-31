import "@fontsource-variable/figtree";
import type { Theme } from "vitepress";
import DefaultTheme from "vitepress/theme-without-fonts";
import Architecture from "./Architecture.vue";
import Home from "./Home.vue";
import SaveSteps from "./SaveSteps.vue";
import Status from "./Status.vue";
import TwoDots from "./TwoDots.vue";
import "./style.css";

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    for (const [name, component] of Object.entries({ Architecture, Home, SaveSteps, Status, TwoDots })) {
      app.component(name, component);
    }
  },
} satisfies Theme;
