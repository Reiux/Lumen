<script lang="ts" setup>
import type { ToasterProps } from "vue-sonner"
import { Toaster as Sonner } from "vue-sonner"
import { resolvedIsDark } from "../../../utils/theme"

const props = defineProps<ToasterProps>()
</script>

<template>
  <Teleport to="body">
    <Sonner
      class="toaster group"
      v-bind="{ ...props, theme: props.theme ?? (resolvedIsDark ? 'dark' : 'light') }"
      :style="{
        '--normal-bg': 'var(--md-sys-color-inverse-surface)',
        '--normal-text': 'var(--md-sys-color-inverse-on-surface)',
        '--normal-border': 'transparent',
      }"
    />
  </Teleport>
</template>
