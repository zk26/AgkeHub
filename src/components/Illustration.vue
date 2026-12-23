<script setup lang="ts">
// 主题化装饰插画：小尺寸（侧栏底部）用随主题变化的贴纸，大尺寸（空状态等）用随主题变色的 SVG
import { computed } from "vue";
import { useTheme } from "../stores/theme";
import stickerNeon from "../assets/art/sticker-neon.png";
import stickerFuture from "../assets/art/sticker-future.png";
import stickerKmi from "../assets/art/sticker-kmi.png";
import stickerTech from "../assets/art/sticker-tech.png";
import stickerFire from "../assets/art/sticker-fire.png";
import stickerForest from "../assets/art/sticker-forest.png";
import stickerGold from "../assets/art/sticker-gold.png";
import stickerMinimal from "../assets/art/sticker-minimal.png";
import stickerWidget from "../assets/art/sticker-widget-girl.jpg";

const props = defineProps<{ compact?: boolean; art?: string }>();

// 显式指定 art 时优先；否则小尺寸贴纸跟随当前主题
const THEME_STICKERS: Record<string, string> = {
  deep: stickerNeon, // 深空紫紫
  fire: stickerFire, // 暖橙火 / 暖棕夜
  ember: stickerFire,
  cute: stickerKmi, // 草莓奶油
  tech: stickerTech, // 深夜夜蓝（科技电路）
  minimal: stickerMinimal, // 素灰简约
  forest: stickerForest, // 静谧森绿
  gold: stickerGold, // 黑金轻奢
};
const STICKERS: Record<string, string> = {
  neon: stickerNeon,
  future: stickerFuture,
  kmi: stickerKmi,
  tech: stickerTech,
  fire: stickerFire,
  forest: stickerForest,
  gold: stickerGold,
  minimal: stickerMinimal,
  widget: stickerWidget,
};

const { theme } = useTheme();
const stickerSrc = computed(() => {
  if (props.art) return STICKERS[props.art] ?? stickerNeon;
  return THEME_STICKERS[theme.value] ?? stickerNeon;
});
</script>

<template>
  <!-- 小尺寸：透明贴纸（侧栏底部 / 弹窗装饰） -->
  <div v-if="compact" class="art-sticker">
    <img :src="stickerSrc" alt="" draggable="false" />
  </div>
  <!-- 大尺寸：主题化 SVG 插画（空状态等） -->
  <svg
    v-else
    :width="210"
    :height="150"
    viewBox="0 0 210 150"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    aria-hidden="true"
  >
    <defs>
      <linearGradient id="ill-grad" x1="0" y1="0" x2="210" y2="150" gradientUnits="userSpaceOnUse">
        <stop offset="0" stop-color="var(--accent)" />
        <stop offset="1" stop-color="var(--accent-2)" />
      </linearGradient>
      <linearGradient id="ill-grad-soft" x1="0" y1="0" x2="210" y2="150" gradientUnits="userSpaceOnUse">
        <stop offset="0" stop-color="var(--accent)" stop-opacity="0.35" />
        <stop offset="1" stop-color="var(--accent-2)" stop-opacity="0.15" />
      </linearGradient>
    </defs>

    <!-- 背景光环 -->
    <circle cx="105" cy="78" r="62" fill="url(#ill-grad-soft)" opacity="0.55" />
    <circle cx="105" cy="78" r="44" fill="none" stroke="url(#ill-grad)" stroke-opacity="0.28" stroke-dasharray="3 6" />

    <!-- 星点 -->
    <circle cx="36" cy="38" r="3" fill="var(--accent)" opacity="0.7" />
    <circle cx="178" cy="52" r="2.4" fill="var(--accent-2)" opacity="0.75" />
    <circle cx="62" cy="122" r="2.4" fill="var(--accent-2)" opacity="0.6" />
    <path d="M172 108 l3.2 6.4 6.4 3.2 -6.4 3.2 -3.2 6.4 -3.2 -6.4 -6.4 -3.2 6.4 -3.2z" fill="var(--accent)" opacity="0.55" />
    <path d="M30 84 l2.3 4.6 4.6 2.3 -4.6 2.3 -2.3 4.6 -2.3 -4.6 -4.6 -2.3 4.6 -2.3z" fill="var(--accent-2)" opacity="0.5" />

    <!-- 余额卡片堆 -->
    <g>
      <rect x="58" y="74" width="70" height="44" rx="9" fill="url(#ill-grad)" opacity="0.28" />
      <rect x="64" y="66" width="76" height="46" rx="9" fill="url(#ill-grad)" opacity="0.6" />
      <rect x="70" y="56" width="84" height="50" rx="10" fill="var(--bg-1)" stroke="url(#ill-grad)" stroke-width="2.4" />
      <rect x="78" y="64" width="26" height="12" rx="6" fill="url(#ill-grad)" opacity="0.85" />
      <rect x="78" y="84" width="46" height="6" rx="3" fill="var(--accent)" opacity="0.55" />
      <rect x="78" y="94" width="60" height="6" rx="3" fill="var(--accent-2)" opacity="0.4" />
      <text x="128" y="76" text-anchor="middle" font-size="11" font-weight="700" fill="var(--accent-text)">◈</text>
    </g>

    <!-- 小火箭 -->
    <g transform="translate(150 34) rotate(38)">
      <path d="M0 -14 C 7 -6, 7 6, 0 16 C -7 6, -7 -6, 0 -14 Z" fill="url(#ill-grad)" />
      <circle cx="0" cy="-2" r="3.4" fill="var(--bg-1)" />
      <path d="M-5.5 8 L -10 18 L -2.5 13.5 Z" fill="var(--accent-2)" />
      <path d="M5.5 8 L 10 18 L 2.5 13.5 Z" fill="var(--accent-2)" />
      <path d="M0 16 C 3 20, -3 20, 0 16" fill="var(--accent)" opacity="0.8" />
    </g>

    <!-- 虚线轨迹 -->
    <path d="M46 118 Q 92 92 138 46" stroke="url(#ill-grad)" stroke-opacity="0.35" stroke-width="1.6" stroke-dasharray="4 6" fill="none" />
  </svg>
</template>

<style scoped>
.art-sticker {
  width: 120px;
  height: 84px;
  display: flex;
  align-items: center;
  justify-content: center;
}
.art-sticker img {
  max-width: 100%;
  max-height: 100%;
  object-fit: contain;
  filter: drop-shadow(0 4px 10px var(--accent-shadow, rgba(0, 0, 0, 0.12)));
  user-select: none;
}
</style>
