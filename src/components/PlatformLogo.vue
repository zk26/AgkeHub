<!-- 平台官方 Logo 头像：优先使用内置官方图标，未知平台回退为首字母色块 -->
<script setup lang="ts">
import { computed } from "vue";
import codebuddyLogo from "../assets/logos/codebuddy.svg";
import qoderLogo from "../assets/logos/qoder.png";
import traeLogo from "../assets/logos/trae.png";
import { platformAvatarClass } from "../utils/status";

const props = defineProps<{
  platformId: string;
  name: string;
  /** px，默认 34 */
  size?: number;
}>();

const LOGOS: Record<string, string> = {
  workbuddy: codebuddyLogo,
  trae: traeLogo,
  trae_enterprise: traeLogo,
  qoder: qoderLogo,
};

const src = computed(() => LOGOS[props.platformId]);
const px = computed(() => `${props.size ?? 34}px`);
</script>

<template>
  <span v-if="src" class="platform-logo" :style="{ width: px, height: px }">
    <img :src="src" :alt="name" draggable="false" />
  </span>
  <span v-else :class="platformAvatarClass(platformId)" :style="{ width: px, height: px }">
    {{ name.charAt(0) }}
  </span>
</template>

<style scoped>
.platform-logo {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  /* 统一圆形头像：非圆形 logo（如 TRAE 方形图标）裁剪为圆 */
  border-radius: 50%;
  background: #fff;
  box-shadow: var(--shadow-1);
  overflow: hidden;
}
.platform-logo img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}
</style>
