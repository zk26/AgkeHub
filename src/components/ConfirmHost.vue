<!-- 全局主题化弹窗宿主：确认框（替代原生 confirm）+ 信息框（替代原生 alert） -->
<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import Modal from "./Modal.vue";
import {
  confirmState,
  infoState,
  resolveConfirm,
} from "../stores/ui";

const confirmBtn = ref<HTMLButtonElement | null>(null);

watch(
  confirmState,
  (v) => {
    if (v) nextTick(() => confirmBtn.value?.focus());
  },
  { flush: "post" },
);

function onConfirmKeydown(e: KeyboardEvent) {
  if (e.key === "Enter") {
    e.preventDefault();
    resolveConfirm(true);
  } else if (e.key === "Escape") {
    e.preventDefault();
    resolveConfirm(false);
  }
}
</script>

<template>
  <!-- 确认框 -->
  <Modal
    v-if="confirmState"
    :title="confirmState.title"
    width="380px"
    @close="resolveConfirm(false)"
  >
    <p class="confirm-message">{{ confirmState.message }}</p>
    <div class="modal-actions" @keydown="onConfirmKeydown">
      <button class="btn" @click="resolveConfirm(false)">取消</button>
      <button
        ref="confirmBtn"
        :class="confirmState.danger ? 'btn btn-danger' : 'btn btn-primary'"
        @click="resolveConfirm(true)"
      >
        {{ confirmState.confirmText ?? "确认" }}
      </button>
    </div>
  </Modal>

  <!-- 信息框 -->
  <Modal
    v-if="infoState"
    :title="infoState.title"
    width="520px"
    @close="infoState = null"
  >
    <pre :class="infoState.mono ? 'info-pre' : 'info-text'">{{ infoState.content }}</pre>
    <div class="modal-actions">
      <button class="btn btn-primary" @click="infoState = null">关闭</button>
    </div>
  </Modal>
</template>

<style scoped>
.confirm-message {
  margin: 4px 0 6px;
  line-height: 1.6;
  color: var(--text-1);
  word-break: break-word;
}

.info-pre {
  margin: 0;
  max-height: 420px;
  overflow: auto;
  padding: 10px 12px;
  border-radius: 8px;
  background: var(--bg-2);
  border: 1px solid var(--border);
  color: var(--text-1);
  font-family: Consolas, "Courier New", monospace;
  font-size: 12px;
  line-height: 1.5;
  white-space: pre-wrap;
  word-break: break-all;
}

.info-text {
  margin: 4px 0 6px;
  line-height: 1.6;
  color: var(--text-1);
  white-space: pre-wrap;
  word-break: break-word;
}
</style>
