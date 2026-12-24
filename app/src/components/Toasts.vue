<script setup lang="ts">
import Icon from "./Icon.vue";
import { dismiss, store } from "../store";
</script>

<template>
  <div class="toasts">
    <div v-for="t in store.toasts" :key="t.id" class="toast" :class="t.kind">
      <span>{{ t.text }}</span>
      <button class="ghost" title="Dismiss" @click="dismiss(t.id)"><Icon name="close" :size="14" /></button>
    </div>
  </div>
</template>

<style scoped>
.toasts {
  position: fixed;
  right: 16px;
  bottom: 16px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  z-index: 10;
  max-width: 420px;
}

.toast {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 10px 8px 10px 14px;
  border-radius: 8px;
  background: color-mix(in srgb, var(--danger) 8%, var(--panel));
  border: 1px solid var(--danger-line);
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.4);
}

.toast.info {
  background: color-mix(in srgb, var(--teal) 6%, var(--panel));
  border-color: color-mix(in srgb, var(--teal) 45%, transparent);
}

.toast span {
  flex: 1;
  padding-top: 3px;
}

.toast button {
  padding: 4px;
}
</style>
