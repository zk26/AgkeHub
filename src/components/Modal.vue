<script setup lang="ts">
defineProps<{ title: string; width?: string }>();
const emit = defineEmits<{ close: [] }>();
</script>

<template>
  <div class="modal-mask" @click.self="emit('close')">
    <div class="modal" :style="width ? { width } : undefined">
      <div class="modal-title">{{ title }}</div>
      <slot />
    </div>
  </div>
</template>
