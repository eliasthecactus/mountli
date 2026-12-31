<script setup lang="ts">
// Says at the top of a page whether its topic can be used. A page without this sign describes the project itself.
defineProps<{ is: "works" | "partly" | "planned"; in?: string }>();
</script>

<template>
  <aside :class="is">
    <strong v-if="is === 'works'">Works today.</strong>
    <strong v-else-if="is === 'partly'">Works partly.</strong>
    <strong v-else>Not built yet.</strong>
    <span>
      <slot>
        <template v-if="is === 'planned'">
          This page describes the design<template v-if="$props.in"> for release {{ $props.in }}</template
          >. See the <a href="/mountli/project/roadmap">roadmap</a>.
        </template>
      </slot>
    </span>
  </aside>
</template>

<style scoped>
aside {
  margin: 20px 0;
  padding: 10px 16px;
  border-radius: 10px;
  background: var(--vp-c-bg-soft);
  font-size: 15px;
  line-height: 1.55;
}
strong {
  margin-inline-end: 0.35em;
}
.works strong {
  color: var(--vp-c-brand-1);
}
.partly strong,
.planned strong {
  color: var(--m-warn);
}
aside :deep(p) {
  display: inline;
  margin: 0;
  line-height: inherit;
}
</style>
