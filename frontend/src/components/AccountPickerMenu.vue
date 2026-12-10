<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import M3Icon from './ui/M3Icon.vue'
import {
  displayNameFromEmail,
  getAvatarColor,
  getEmailInitial,
} from '../utils/avatar'

const { t } = useI18n()

interface Props {
  open: boolean
  anchorEl: HTMLElement | null
  activeAccount: string
  accounts: string[]
  customAvatar?: string | null
  disabled?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  customAvatar: null,
  disabled: false,
})

const emit = defineEmits<{
  (e: 'close'): void
  (e: 'switch-account', email: string): void
  (e: 'manage-accounts'): void
  (e: 'cycle-theme'): void
  (e: 'upload-avatar'): void
}>()

const menuRef = ref<HTMLElement | null>(null)
const menuPosition = ref<{ left: number; bottom: number; isTopAnchored: boolean }>({
  left: 88,
  bottom: 8,
  isTopAnchored: false,
})

function calculatePosition() {
  if (!props.anchorEl) return

  const triggerRect = props.anchorEl.getBoundingClientRect()
  const rail = props.anchorEl.closest('nav[data-nav-rail="true"]')
  const railRect = rail ? rail.getBoundingClientRect() : null

  const menuWidth = menuRef.value?.offsetWidth || 288
  const menuHeight = menuRef.value?.offsetHeight || 280

  let left: number
  let bottom: number
  let isTopAnchored = false

  if (railRect) {
    // Desktop / Medium+ rail mode: dock beside rail right edge, aligned with bottom trigger
    left = railRect.right + 8
    bottom = window.innerHeight - triggerRect.bottom
  } else {
    // Compact mode (< 600px): top bar avatar button -> drop down aligned with trigger's right edge
    isTopAnchored = true
    left = triggerRect.right - menuWidth
    bottom = window.innerHeight - (triggerRect.bottom + 8 + menuHeight)
  }

  // Viewport collision handling (keep at least 8px from every window edge)
  if (left + menuWidth > window.innerWidth - 8) {
    left = Math.max(8, window.innerWidth - 8 - menuWidth)
  }
  if (left < 8) {
    left = 8
  }

  // Top collision: ensure top edge of menu is at least 8px from window top
  if (window.innerHeight - bottom - menuHeight < 8) {
    bottom = Math.max(8, window.innerHeight - menuHeight - 8)
  }
  // Bottom collision: ensure bottom edge is at least 8px from window bottom
  if (bottom < 8) {
    bottom = 8
  }

  menuPosition.value = { left, bottom, isTopAnchored }
}

function getFocusableElements(): HTMLElement[] {
  if (!menuRef.value) return []
  return Array.from(
    menuRef.value.querySelectorAll<HTMLElement>(
      'button:not([disabled]), [role="button"]:not([disabled]), [tabindex="0"]:not([disabled])'
    )
  )
}

function focusFirstItem() {
  const items = getFocusableElements()
  if (items.length > 0) {
    items[0].focus()
  } else {
    menuRef.value?.focus()
  }
}

function handleKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    e.stopImmediatePropagation()
    emit('close')
    props.anchorEl?.focus()
    return
  }

  const items = getFocusableElements()
  if (items.length === 0) return
  const active = document.activeElement as HTMLElement
  const currentIndex = items.indexOf(active)

  if (e.key === 'ArrowDown') {
    e.preventDefault()
    const next = currentIndex < items.length - 1 ? currentIndex + 1 : 0
    items[next].focus()
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    const prev = currentIndex > 0 ? currentIndex - 1 : items.length - 1
    items[prev].focus()
  } else if (e.key === 'Home') {
    e.preventDefault()
    items[0].focus()
  } else if (e.key === 'End') {
    e.preventDefault()
    items[items.length - 1].focus()
  } else if (e.key === 'Tab') {
    if (e.shiftKey && currentIndex <= 0) {
      e.preventDefault()
      items[items.length - 1].focus()
    } else if (!e.shiftKey && currentIndex >= items.length - 1) {
      e.preventDefault()
      items[0].focus()
    }
  }
}

function handlePointerDown(e: MouseEvent | PointerEvent) {
  if (!props.open) return
  const target = e.target as Node | null
  if (!target) return
  if (menuRef.value?.contains(target)) return
  if (props.anchorEl?.contains(target)) return
  emit('close')
}

watch(
  () => props.open,
  async (isOpen, wasOpen) => {
    if (isOpen) {
      calculatePosition()
      await nextTick()
      calculatePosition()
      requestAnimationFrame(() => {
        calculatePosition()
        focusFirstItem()
      })
    } else if (wasOpen) {
      props.anchorEl?.focus()
    }
  },
  { flush: 'pre' }
)

function handleGlobalKeydown(e: KeyboardEvent) {
  if (!props.open) return
  if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    e.stopImmediatePropagation()
    emit('close')
    props.anchorEl?.focus()
  }
}

onMounted(() => {
  if (props.open) {
    calculatePosition()
  }
  window.addEventListener('pointerdown', handlePointerDown, true)
  window.addEventListener('keydown', handleGlobalKeydown, true)
  window.addEventListener('resize', calculatePosition)
})

onUnmounted(() => {
  window.removeEventListener('pointerdown', handlePointerDown, true)
  window.removeEventListener('keydown', handleGlobalKeydown, true)
  window.removeEventListener('resize', calculatePosition)
})
</script>

<template>
  <Teleport to="body">
    <Transition name="m3-account-overlay">
      <div
        v-if="open"
        ref="menuRef"
        class="m3-account-menu-overlay fixed z-[100] w-72 min-w-[260px] max-h-[calc(100dvh-16px)] overflow-y-auto rounded-[var(--md-sys-shape-corner-large-increased)] bg-[var(--md-sys-color-surface-container)] p-2 shadow-[var(--md-sys-elevation-level2)] text-[var(--md-sys-color-on-surface)] select-none focus:outline-none"
        :style="{
          left: `${menuPosition.left}px`,
          bottom: `${menuPosition.bottom}px`,
          transformOrigin: menuPosition.isTopAnchored ? 'top right' : 'bottom left',
        }"
        role="menu"
        :aria-label="t('accountMenu.accountMenuAria')"
        tabindex="-1"
        @keydown="handleKeydown"
      >
        <!-- Active Account Header (outer 20px - p-2 8px = 12px inner) -->
        <div
          v-if="activeAccount"
          class="flex items-center gap-3 p-2 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-high)]"
        >
          <button
            type="button"
            class="group/avatar relative size-12 shrink-0 cursor-pointer overflow-hidden rounded-full flex items-center justify-center"
            :style="{
              backgroundColor: customAvatar ? 'transparent' : getAvatarColor(activeAccount).bg,
              color: getAvatarColor(activeAccount).text,
            }"
            :title="t('accountMenu.changePhotoTitle')"
            :aria-label="t('accountMenu.changePhotoTitle')"
            @click="emit('upload-avatar')"
          >
            <img
              v-if="customAvatar"
              :src="customAvatar"
              :alt="t('accountMenu.profileAvatarAlt')"
              class="size-full object-cover"
            >
            <span
              v-else
              class="flex size-full items-center justify-center m3-title-medium"
            >
              {{ getEmailInitial(activeAccount) }}
            </span>
            <div class="m3-avatar-hover-overlay absolute inset-0 flex items-center justify-center bg-[var(--md-sys-color-inverse-surface)] opacity-0 group-hover/avatar:opacity-90">
              <M3Icon
                name="photo_camera"
                :size="18"
                class="text-[var(--md-sys-color-inverse-on-surface)]"
              />
            </div>
          </button>

          <div class="flex flex-col min-w-0 flex-1">
            <span class="truncate m3-title-medium text-[var(--md-sys-color-on-surface)]">
              {{ displayNameFromEmail(activeAccount) }}
            </span>
            <span class="truncate m3-body-medium">
              {{ activeAccount }}
            </span>
          </div>
        </div>

        <div
          v-else
          class="flex flex-col items-center gap-1.5 p-3 text-center"
        >
          <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">{{ t('accountMenu.noAccount') }}</span>
          <span class="m3-body-medium">{{ t('accountMenu.signInToBegin') }}</span>
        </div>

        <!-- Switch Account List (if accounts exist) -->
        <div
          v-if="accounts.length > 0"
          class="mt-2 flex flex-col gap-1"
        >
          <div class="px-2 py-1 m3-label-small text-[var(--md-sys-color-on-surface-variant)]">
            {{ t('accountMenu.switchAccount') }}
          </div>
          <div class="max-h-40 overflow-y-auto flex flex-col gap-1">
            <button
              v-for="opt in accounts"
              :key="opt"
              type="button"
              role="menuitem"
              :aria-selected="opt === activeAccount ? 'true' : undefined"
              :data-selected="opt === activeAccount ? 'true' : undefined"
              :disabled="disabled"
              class="m3-menu-item flex min-h-12 items-center justify-between gap-2.5 px-2.5 py-2 text-left active:scale-[0.99] disabled:opacity-38 disabled:cursor-not-allowed"
              :class="[
                !disabled && 'cursor-pointer hover:bg-[var(--md-sys-color-surface-container-highest)]',
                opt === activeAccount
                  ? 'rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-secondary-container)] m3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]'
                  : 'rounded-[var(--md-sys-shape-corner-small)] m3-body-medium text-[var(--md-sys-color-on-surface)]',
              ]"
              @click="!disabled && emit('switch-account', opt)"
            >
              <div class="flex items-center gap-2.5 min-w-0">
                <div
                  class="size-7 shrink-0 rounded-full flex items-center justify-center m3-label-small"
                  :style="{
                    backgroundColor: getAvatarColor(opt).bg,
                    color: getAvatarColor(opt).text,
                  }"
                >
                  {{ getEmailInitial(opt) }}
                </div>
                <span class="truncate">{{ opt }}</span>
              </div>
              <M3Icon
                v-if="opt === activeAccount"
                name="check"
                :size="24"
                class="shrink-0 text-[var(--md-sys-color-on-secondary-container)]"
              />
            </button>
          </div>
        </div>

        <div class="mt-2 flex flex-col gap-1">
          <!-- Quick Navigation to Accounts Page -->
          <button
            type="button"
            role="menuitem"
            class="m3-menu-item flex w-full min-h-12 items-center gap-2.5 rounded-[var(--md-sys-shape-corner-medium)] px-2.5 py-2 m3-label-large text-[var(--md-sys-color-on-surface)] hover:bg-[var(--md-sys-color-surface-container-highest)] active:scale-[0.99] cursor-pointer"
            @click="emit('manage-accounts')"
          >
            <M3Icon
              name="manage_accounts"
              :size="24"
              class="text-[var(--md-sys-color-on-surface-variant)]"
            />
            <span>{{ t('accountMenu.manageAccounts') }}</span>
          </button>

          <!-- Quick Action: Cycle Theme Palette -->
          <button
            type="button"
            role="menuitem"
            class="m3-menu-item flex w-full min-h-12 items-center justify-between rounded-[var(--md-sys-shape-corner-medium)] px-2.5 py-2 m3-label-large text-[var(--md-sys-color-on-surface)] hover:bg-[var(--md-sys-color-surface-container-highest)] active:scale-[0.99] cursor-pointer"
            :title="t('accountMenu.cycleTheme')"
            @click="emit('cycle-theme')"
          >
            <div class="flex items-center gap-2.5">
              <M3Icon
                name="palette"
                :size="24"
                class="text-[var(--md-sys-color-primary)]"
              />
              <span>{{ t('accountMenu.cycleTheme') }}</span>
            </div>
            <span class="m3-label-small text-[var(--md-sys-color-on-surface-variant)]">{{ t('accountMenu.next') }}</span>
          </button>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.m3-avatar-hover-overlay {
  transition: opacity var(--md-sys-motion-effects-fast);
}
</style>
