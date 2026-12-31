<script setup lang="ts">
import { computed } from "vue";

type Place = "both" | "sending" | "server" | "conflict" | "unreachable";
const props = defineProps<{ place: Place; big?: boolean }>();

const labels: Record<Place, string> = {
  both: "Saved in both places",
  sending: "On its way to the server",
  server: "Only on the server",
  conflict: "Changed in two places",
  unreachable: "Server not reachable",
};
const here = computed(() => props.place !== "server");
const there = computed(() => ["both", "server", "conflict"].includes(props.place));
const cut = computed(() => props.place === "conflict" || props.place === "unreachable");
</script>

<template>
  <svg :class="['dots', place, { big }]" viewBox="0 0 33 12" role="img" :aria-label="labels[place]">
    <circle :class="{ full: here }" cx="6" cy="6" r="4.5" />
    <path v-if="cut" d="M11 6h3.5M18.5 6H22" />
    <path v-else :class="{ moving: place === 'sending' }" d="M11 6h11" />
    <circle :class="{ full: there }" cx="27" cy="6" r="4.5" />
  </svg>
</template>

<style scoped>
.dots {
  display: inline-block;
  width: 40px;
  height: 14.5px;
  vertical-align: -2px;
  fill: none;
  stroke: var(--vp-c-brand-1);
  stroke-width: 1.8;
}
.dots.big {
  width: 56px;
  height: 20px;
}
.full {
  fill: var(--vp-c-brand-1);
}
.conflict {
  stroke: var(--m-warn);
}
.conflict .full {
  fill: var(--m-warn);
}
.unreachable {
  stroke: var(--vp-c-text-2);
}
.unreachable .full {
  fill: var(--vp-c-text-2);
}
.moving {
  stroke-dasharray: 2.4 2.4;
}
@media (prefers-reduced-motion: no-preference) {
  .moving {
    animation: move 1.1s linear infinite;
  }
  @keyframes move {
    to {
      stroke-dashoffset: -9.6;
    }
  }
}
</style>
