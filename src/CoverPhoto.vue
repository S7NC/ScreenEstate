<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { translate } from "./i18n";
import type { Language } from "./types";
import "./cover-photo.css";

const props = defineProps<{
  source?: string;
  preview?: string;
  title: string;
  language: Language;
  loading: boolean;
}>();
const emit = defineEmits<{ request: []; failed: [] }>();
const element = ref<HTMLElement>();
const visible = ref(false);
const broken = ref(false);
let observer: IntersectionObserver | undefined;
const placeholder = `data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="640" height="400"><rect width="640" height="400" fill="#edeee9"/><path d="m262 210 58-48 58 48v73H262Z" fill="none" stroke="#bdc3b9" stroke-width="3"/></svg>')}`;
const status = computed(() =>
  translate(
    props.language,
    !props.source
      ? "noCover"
      : props.loading || !visible.value
        ? "coverLoading"
        : "coverUnavailable",
  ),
);
watch(
  () => [props.source, visible.value, props.preview],
  () => {
    if (visible.value && props.source && !props.preview) emit("request");
  },
);
watch(
  () => props.preview,
  () => { broken.value = false; },
);
onMounted(() => {
  if (typeof IntersectionObserver === "undefined") {
    visible.value = true;
    return;
  }
  observer = new IntersectionObserver(
    (entries) => {
      if (entries.some((entry) => entry.isIntersecting)) {
        visible.value = true;
        observer?.disconnect();
      }
    },
    { rootMargin: "200px" },
  );
  observer.observe(element.value!);
});
onUnmounted(() => observer?.disconnect());
function failed() {
  if (!props.preview || broken.value) return;
  broken.value = true;
  emit("failed");
}
</script>

<template>
  <div ref="element" class="cover-photo" :aria-busy="loading">
    <img
      :src="!broken && preview ? preview : placeholder"
      :alt="preview && !broken ? title : ''"
      loading="lazy"
      @error="failed"
    />
    <span v-if="!preview || broken" class="cover-status">{{ status }}</span>
  </div>
</template>
