<script setup lang="ts">
import Illustration from "./Illustration.vue";

defineProps<{ title: string; desc?: string }>();
</script>

<template>
  <div class="empty empty-state">
    <Illustration />
    <div class="empty-state-title">{{ title }}</div>
    <div v-if="desc" class="muted empty-state-desc">{{ desc }}</div>
    <div class="empty-state-actions">
      <slot />
    </div>
  </div>
</template>

<style scoped>
.empty-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  padding: 40px 16px;
  text-align: center;
}
.empty-state-title {
  margin-top: 12px;
  font-size: 15px;
  font-weight: 600;
  color: var(--text-0);
}
.empty-state-desc {
  margin-top: 6px;
  max-width: 360px;
  line-height: 1.6;
}
.empty-state-actions {
  margin-top: 16px;
  display: flex;
  gap: 10px;
}
</style>
