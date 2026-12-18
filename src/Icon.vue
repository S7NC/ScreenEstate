<script setup lang="ts">
defineProps<{ name: string; size?: number }>();
const paths: Record<string, string> = {
  home: "m3 10 9-7 9 7v11h-7v-7h-4v7H3z",
  grid: "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
  changes: "M4 7h15m-4-4 4 4-4 4M20 17H5m4-4-4 4 4 4",
  send: "m22 2-7 20-4-9-9-4z M22 2 11 13",
  settings: "M4 6h16M4 12h16M4 18h16M8 3v6M16 9v6M10 15v6",
  arrow: "M5 12h14m-5-5 5 5-5 5",
  refresh:
    "M20 7v5h-5M4 17v-5h5M6 7a7 7 0 0 1 11-2l3 3M4 16l3 3a7 7 0 0 0 11-2",
  link: "M10 13a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-2 2M14 11a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l2-2",
  search: "M21 21l-5-5M18 10a8 8 0 1 1-16 0 8 8 0 0 1 16 0",
  check: "m5 12 4 4L19 6",
  external: "M14 3h7v7M21 3 10 14M10 3H3v18h18v-7",
  lock: "M5 10h14v11H5z M8 10V6a4 4 0 0 1 8 0v4",
  clock: "M12 8v5l3 2M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0",
  close: "m6 6 12 12M6 18 18 6",
  warning: "m12 3 10 18H2zM12 9v5M12 17v1",
  bed: "M3 18V6M3 12h18v9M3 18h18M7 9h4v3H7zM13 8h7v4h-7z",
};
</script>

<template>
  <svg
    :width="size ?? 20"
    :height="size ?? 20"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.6"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <path :d="paths[name] ?? paths.home" />
  </svg>
</template>
