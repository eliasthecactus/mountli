<script setup lang="ts">
import { withBase } from "vitepress";

const doors = [
  ["Use it", "What Mountli is, how to try it, and how it behaves on each system.", "/guide/what-is-mountli"],
  ["Run it", "The web client for a NAS or home server, and how to keep it safe.", "/web-client/"],
  ["Build it", "How the engine works, how a save survives a crash, and how to write a provider.", "/develop/start"],
];
const promises = [
  [
    "both",
    "A save counts when the server has it",
    "Until then, your change waits in an outbox that survives a crash and a dead battery.",
  ],
  [
    "conflict",
    "Nothing is overwritten in silence",
    "When a file changed in two places, you get both versions and decide later.",
  ],
  ["server", "Files come when you open them", "A folder with a terabyte takes no room, until you use something in it."],
] as const;
</script>

<template>
  <div class="home">
    <header>
      <svg viewBox="0 0 1200 400" preserveAspectRatio="none" aria-hidden="true">
        <path
          fill="#9be4ff"
          opacity=".18"
          d="M0 400V250l150-120 90 70L420 20l140 170 90-60 170 150 130-190 250 210v100z"
        />
        <path fill="#fff" opacity=".12" d="M0 400v-70l210-120 160 100 210-190 190 170 140-80 290 150v40z" />
      </svg>
      <div class="in">
        <h1>Your servers and cloud storage as ordinary folders</h1>
        <p>
          On Mac, Windows, Linux, iPhone, iPad and Android, and in any browser. Open source, without an account and without
          a server in between.
        </p>
        <nav>
          <a class="first" :href="withBase('/guide/try-it')">Try it today</a>
          <a :href="withBase('/project/roadmap')">What works already</a>
        </nav>
        <img class="only-light" :src="withBase('/screens/computer-light.webp')" width="1100" height="640" alt="Mountli with four locations. Two files are on their way to a Nextcloud server." />
        <img class="only-dark" :src="withBase('/screens/computer-dark.webp')" width="1100" height="640" alt="Mountli with four locations. Two files are on their way to a Nextcloud server." />
      </div>
    </header>
    <main class="in">
      <p class="state">
        <strong>Mountli is young, and there is no finished download yet.</strong> Most of it works and is tested, and
        <a :href="withBase('/guide/features')">this list</a> says what does not. To try it,
        <a :href="withBase('/guide/try-it')">build it yourself</a>, and use files that you also have somewhere else.
      </p>
      <section class="promises">
        <div v-for="[place, title, text] in promises" :key="title">
          <TwoDots :place="place" big />
          <h2>{{ title }}</h2>
          <p>{{ text }}</p>
        </div>
      </section>
      <section class="doors">
        <a v-for="[title, text, to] in doors" :key="title" :href="withBase(to)">
          <h2>{{ title }}</h2>
          <p>{{ text }}</p>
        </a>
      </section>
    </main>
  </div>
</template>

<style scoped>
.in {
  position: relative;
  max-width: 1148px;
  margin: 0 auto;
}
header {
  position: relative;
  overflow: hidden;
  padding: clamp(40px, 7vw, 84px) 24px 0;
  background: var(--m-field);
  color: #fff;
}
header svg {
  position: absolute;
  inset: auto 0 0;
  width: 100%;
  height: 62%;
}
h1 {
  max-width: 15em;
  font-size: clamp(34px, 5.6vw, 54px);
  line-height: 1.06;
  font-weight: 700;
  letter-spacing: -0.02em;
  text-wrap: balance;
}
header p {
  max-width: 36em;
  margin-top: 18px;
  font-size: 19px;
  line-height: 1.5;
}
nav {
  display: flex;
  flex-wrap: wrap;
  gap: 12px 26px;
  align-items: center;
  margin: 28px 0 44px;
}
nav a {
  color: #fff;
  font-weight: 600;
  line-height: 48px;
  text-decoration: underline;
  text-underline-offset: 4px;
}
nav .first {
  padding: 0 24px;
  border-radius: 11px;
  background: #fff;
  color: #003e86;
  text-decoration: none;
}
nav a:focus-visible {
  outline: 3px solid #fff;
  outline-offset: 3px;
}
header img {
  width: 100%;
  height: auto;
  border-radius: 12px 12px 0 0;
  box-shadow: 0 26px 70px rgb(0 0 0 / 38%);
}
main {
  padding: 40px 24px 72px;
}
.state {
  padding: 14px 18px;
  border-radius: 12px;
  background: var(--vp-c-bg-soft);
  line-height: 1.55;
}
.state a {
  color: var(--vp-c-brand-1);
  text-decoration: underline;
  text-underline-offset: 2px;
}
.promises,
.doors {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
  gap: 32px 40px;
  margin-top: 52px;
}
h2 {
  text-wrap: balance;
  margin-top: 10px;
  font-size: 21px;
  line-height: 1.25;
  font-weight: 650;
  letter-spacing: -0.01em;
}
section p {
  margin-top: 8px;
  color: var(--vp-c-text-2);
  line-height: 1.6;
}
.doors a {
  padding: 14px 0 22px;
  border-top: 1px solid var(--vp-c-divider);
}
.doors h2 {
  color: var(--vp-c-brand-1);
}
.doors a:hover h2 {
  text-decoration: underline;
}
</style>
