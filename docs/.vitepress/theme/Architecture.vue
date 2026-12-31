<script setup lang="ts">
const rows = [
  {
    title: "What you see",
    cells: [
      ["Finder", "Mac"],
      ["Files", "iPhone, iPad"],
      ["Explorer", "Windows"],
      ["Any program", "Linux"],
      ["File picker", "Android"],
      ["Browser", "Any device"],
    ],
  },
  {
    title: "Adapters",
    cells: [
      ["File Provider", "Swift", 2],
      ["Cloud Files", "Rust"],
      ["FUSE", "Rust"],
      ["Documents provider", "Kotlin"],
      ["Web server", "Rust"],
    ],
  },
  {
    title: "Engine",
    engine: true,
    cells: [
      ["Files", "What exists, and where"],
      ["Outbox", "Changes the server has not confirmed"],
      ["Conflicts", "Keeps both sides"],
      ["Vault", "Logins and keys"],
    ],
  },
  {
    title: "Providers",
    cells: [
      ["WebDAV", "Nextcloud"],
      ["SFTP", "SSH servers"],
      ["S3", "And compatible"],
      ["Cloud accounts", "Drive, OneDrive"],
      ["Encryption", "Over any of them"],
    ],
  },
] as { title: string; engine?: boolean; cells: [string, string, number?][] }[];
</script>

<template>
  <div class="map">
    <section v-for="row in rows" :key="row.title" :class="{ engine: row.engine }">
      <h4>{{ row.title }}</h4>
      <ul>
        <li v-for="[name, note, wide] in row.cells" :key="name" :style="{ flexGrow: wide ?? 1 }">
          <b>{{ name }}</b> <span>{{ note }}</span>
        </li>
      </ul>
    </section>
  </div>
</template>

<style scoped>
.map {
  display: grid;
  gap: 14px;
  margin: 24px 0;
  font-size: 14px;
  line-height: 1.4;
}
h4 {
  margin: 0 0 6px;
  font-size: 13px;
  font-weight: 600;
  color: var(--vp-c-text-2);
}
ul {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin: 0;
  padding: 0;
  list-style: none;
}
li {
  flex: 1 1 96px;
  margin: 0;
  padding: 9px 11px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 9px;
}
b,
span {
  display: block;
}
span {
  color: var(--vp-c-text-2);
}
.engine ul {
  padding: 8px;
  border-radius: 12px;
  background: var(--m-field);
}
.engine li {
  flex-basis: 130px;
  border: 0;
  color: #fff;
}
.engine span {
  color: #fff;
}
/* The site gives every following item a margin on top. */
li + li {
  margin-top: 0;
}
</style>
