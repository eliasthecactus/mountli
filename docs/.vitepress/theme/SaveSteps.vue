<script setup lang="ts">
const steps = [
  ["unreachable", "Note", "The file is on this device and in the outbox. The program that saved it continues."],
  [
    "unreachable",
    "Check",
    "Is the file on the server still the one you opened? If not, it is a conflict, and both stay.",
  ],
  ["sending", "Send", "The new version goes to the server beside the old one, or as one single request."],
  ["sending", "Compare", "Size and, where possible, checksum must match what you saved."],
  ["sending", "Swap", "The new version takes the place of the old one, only if nobody else was faster."],
  ["both", "Confirm", "The server is asked once more. Only now does the change leave the outbox."],
] as const;
</script>

<template>
  <ol>
    <li v-for="[place, title, text] in steps" :key="title">
      <TwoDots :place="place" />
      <b>{{ title }}</b>
      <span>{{ text }}</span>
    </li>
  </ol>
</template>

<style scoped>
ol {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
  gap: 20px;
  margin: 24px 0;
  padding: 0;
  list-style: none;
}
li {
  margin: 0;
  padding-top: 10px;
  border-top: 3px solid var(--vp-c-brand-1);
  font-size: 15px;
  line-height: 1.5;
}
b {
  display: block;
  margin-top: 6px;
  font-size: 16px;
}
span {
  color: var(--vp-c-text-2);
}
/* The site gives every following item a margin on top. */
li + li {
  margin-top: 0;
}
</style>
