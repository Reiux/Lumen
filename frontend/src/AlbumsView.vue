<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { Events } from '@wailsio/runtime'
import { ConfigManager } from '../bindings/app/core'
import type { WatchedFolderConfig } from '../bindings/app/core/models'
import type {
  AlbumSyncProgress,
  TrackedAlbum,
} from './types/albums'
import M3Button from './components/ui/M3Button.vue'
import M3ButtonGroup from './components/ui/M3ButtonGroup.vue'
import M3Chip from './components/ui/M3Chip.vue'
import M3Fab from './components/ui/M3Fab.vue'
import M3Icon from './components/ui/M3Icon.vue'
import M3IconButton from './components/ui/M3IconButton.vue'
import M3LoadingIndicator from './components/ui/M3LoadingIndicator.vue'
import M3Select from './components/ui/M3Select.vue'
import M3Shape from './components/ui/M3Shape.vue'
import M3SplitButton, {
  type M3SplitButtonItemObject,
  type M3SplitButtonMenuSelectDetail,
} from './components/ui/M3SplitButton.vue'
import M3Switch from './components/ui/M3Switch.vue'
import M3TextField from './components/ui/M3TextField.vue'
import M3WavyProgress from './components/ui/M3WavyProgress.vue'
import { useDialogFocusTrap } from './utils/useDialogFocusTrap'

const { t } = useI18n()

const isLoading = ref(true)
const trackedAlbums = ref<TrackedAlbum[]>([])
const accountsList = ref<string[]>([])
const selectedAccount = ref('')
const accountFilter = ref<string>('ALL')
const watchedFolders = ref<WatchedFolderConfig[]>([])
const allAccountsChipRef = ref<{ $el?: HTMLElement & { selected?: boolean } } | null>(null)

// Live sync progress state
const isSyncing = ref(false)
const syncProgress = ref<AlbumSyncProgress | null>(null)
const activeSyncAlbumName = ref('')
const activeSyncFolderPath = ref('')
const isCancellingSync = ref(false)

// Add album modal state
const showAddModal = ref(false)
const addLinkOrKey = ref('')
const addNickname = ref('')
const addTargetAccount = ref('')
const addError = ref('')
const isSubmittingAdd = ref(false)

// Edit nickname modal state
const showEditModal = ref(false)
const editingAlbum = ref<TrackedAlbum | null>(null)
const editNicknameValue = ref('')
const isSavingNickname = ref(false)

// Relink modal state
const showRelinkModal = ref(false)
const relinkingAlbum = ref<TrackedAlbum | null>(null)
const relinkLinkOrKey = ref('')
const relinkNickname = ref('')
const relinkError = ref('')
const isSavingRelink = ref(false)

// Sync existing modal state
const showSyncModal = ref(false)
const syncTargetAlbum = ref<TrackedAlbum | null>(null)
const syncFolderPath = ref('')
const syncIncludeSubfolders = ref(false)

// Remove modal state
const showRemoveModal = ref(false)
const removingAlbum = ref<TrackedAlbum | null>(null)
const isRemovingAlbum = ref(false)

// Dialog focus trap refs
const addDialogRef = ref<HTMLElement | null>(null)
const editDialogRef = ref<HTMLElement | null>(null)
const relinkDialogRef = ref<HTMLElement | null>(null)
const syncDialogRef = ref<HTMLElement | null>(null)
const removeDialogRef = ref<HTMLElement | null>(null)

useDialogFocusTrap(() => showAddModal.value, addDialogRef, { onEscape: closeAddModal })
useDialogFocusTrap(() => showEditModal.value, editDialogRef, { onEscape: closeEditModal })
useDialogFocusTrap(() => showRelinkModal.value, relinkDialogRef, { onEscape: closeRelinkModal })
useDialogFocusTrap(() => showSyncModal.value, syncDialogRef, { onEscape: closeSyncModal })
useDialogFocusTrap(() => showRemoveModal.value, removeDialogRef, { onEscape: closeRemoveModal })

const activeAccountLabel = computed(() => {
  if (accountFilter.value !== 'ALL') return accountFilter.value
  return selectedAccount.value || accountsList.value[0] || ''
})

const accountSelectOptions = computed(() =>
  accountsList.value.map((acc) => ({
    value: acc,
    label: acc,
  })),
)

const visibleAlbums = computed(() => {
  if (accountFilter.value === 'ALL') return trackedAlbums.value
  const target = accountFilter.value.toLowerCase()
  return trackedAlbums.value.filter((a) => a.accountEmail.toLowerCase() === target)
})

const missingAlbumsCount = computed(
  () => visibleAlbums.value.filter((a) => a.missingOnRemote).length,
)

const syncProgressPercent = computed(() => {
  if (!syncProgress.value) return 0
  if (syncProgress.value.phase === 'complete') return 100
  const total = syncProgress.value.matchedCached || syncProgress.value.totalFiles
  if (total <= 0) return 0
  return Math.min(100, Math.round((syncProgress.value.attachedCount / total) * 100))
})

const syncPhaseLabel = computed(() => {
  const phase = syncProgress.value?.phase || 'scanning'
  switch (phase) {
    case 'scanning':
      return t('albums.syncPhaseScanning')
    case 'hashing':
      return t('albums.syncPhaseHashing')
    case 'attaching':
      return t('albums.syncPhaseAttaching')
    case 'complete':
      return t('albums.syncPhaseComplete')
    default:
      return t('albums.syncPhaseScanning')
  }
})

function onAllAccountsChipUpdate(sel: boolean) {
  accountFilter.value = 'ALL'
  if (!sel) {
    void nextTick(() => {
      const el = allAccountsChipRef.value?.$el
      if (el) el.selected = true
    })
  }
}

function onAccountChipUpdate(acc: string, sel: boolean) {
  if (sel) {
    accountFilter.value = acc
  } else if (accountFilter.value === acc) {
    accountFilter.value = 'ALL'
  }
}

function linkedFolderForAlbum(album: TrackedAlbum): WatchedFolderConfig | undefined {
  return watchedFolders.value.find(
    (wf) =>
      wf.albumMode === 'custom' &&
      wf.albumNameOrKey &&
      wf.albumNameOrKey.trim() === album.albumKey &&
      (!wf.accountEmail || wf.accountEmail.toLowerCase() === album.accountEmail.toLowerCase()),
  )
}

function getAlbumRowMenuItems(album: TrackedAlbum): M3SplitButtonItemObject[] {
  if (album.missingOnRemote) {
    return [
      { label: t('albums.editNickname'), icon: 'edit', value: 'edit' },
      { label: t('albums.remove'), icon: 'delete', value: 'remove', destructive: true },
    ]
  }
  return [
    { label: t('albums.editNickname'), icon: 'edit', value: 'edit' },
    { label: t('albums.relink'), icon: 'link', value: 'relink' },
    { label: t('albums.remove'), icon: 'delete', value: 'remove', destructive: true },
  ]
}

function onAlbumMenuSelect(album: TrackedAlbum, detail: M3SplitButtonMenuSelectDetail) {
  switch (detail.value) {
    case 'edit':
      openEditModal(album)
      break
    case 'relink':
      openRelinkModal(album)
      break
    case 'remove':
      openRemoveModal(album)
      break
  }
}

function folderBasename(path: string): string {
  if (!path) return ''
  const trimmed = path.replace(/[/\\]+$/, '')
  const parts = trimmed.split(/[/\\]/)
  return parts[parts.length - 1] || path
}

function truncateKey(key: string): string {
  if (!key) return ''
  if (key.length <= 22) return key
  return `${key.slice(0, 12)}…${key.slice(-8)}`
}

function formatRelativeTime(unixSec: number): string {
  if (!unixSec || unixSec <= 0) return t('albums.neverUsed')
  const diffSec = Math.max(0, Math.floor(Date.now() / 1000) - unixSec)
  if (diffSec < 60) return t('albums.justNow')
  const mins = Math.floor(diffSec / 60)
  if (mins < 60) return t('albums.minutesAgo', { count: mins })
  const hrs = Math.floor(mins / 60)
  if (hrs < 24) return t('albums.hoursAgo', { count: hrs })
  const days = Math.floor(hrs / 24)
  return t('albums.daysAgo', { count: days })
}

async function loadData() {
  try {
    isLoading.value = true
    const [accounts, albums, folders] = await Promise.all([
      ConfigManager.GetAccounts(),
      ConfigManager.GetTrackedAlbums(),
      ConfigManager.GetWatchedFolderConfigs(),
    ])
    selectedAccount.value = accounts?.selected || ''
    const list = (accounts?.accounts || []).map((a) => a.email)
    if (selectedAccount.value && !list.includes(selectedAccount.value)) {
      list.push(selectedAccount.value)
    }
    accountsList.value = list
    trackedAlbums.value = albums || []
    watchedFolders.value = folders || []

    if (accountFilter.value !== 'ALL' && !list.includes(accountFilter.value)) {
      accountFilter.value = 'ALL'
    }
  } catch (err) {
    console.error('Failed to load tracked albums:', err)
  } finally {
    isLoading.value = false
  }
}

function openAddModal() {
  addLinkOrKey.value = ''
  addNickname.value = ''
  addError.value = ''
  addTargetAccount.value = activeAccountLabel.value || accountsList.value[0] || ''
  showAddModal.value = true
}

function closeAddModal() {
  if (isSubmittingAdd.value) return
  showAddModal.value = false
}

async function submitAddAlbum() {
  const acct = addTargetAccount.value || selectedAccount.value || ''
  if (!acct) {
    addError.value = t('albums.toastNeedAccount')
    return
  }
  if (!addLinkOrKey.value.trim()) return
  addError.value = ''
  isSubmittingAdd.value = true
  try {
    const created = await ConfigManager.AddTrackedAlbum(
      acct,
      addLinkOrKey.value.trim(),
      addNickname.value.trim() || undefined,
    )
    toast.success(t('albums.toastAdded', { name: created.name || created.albumKey }))
    showAddModal.value = false
    await loadData()
  } catch (err) {
    addError.value = err instanceof Error ? err.message : String(err)
  } finally {
    isSubmittingAdd.value = false
  }
}

function openEditModal(album: TrackedAlbum) {
  editingAlbum.value = album
  editNicknameValue.value = album.name === album.albumKey ? '' : album.name
  showEditModal.value = true
}

function closeEditModal() {
  if (isSavingNickname.value) return
  showEditModal.value = false
  editingAlbum.value = null
}

async function saveNickname() {
  if (!editingAlbum.value) return
  isSavingNickname.value = true
  try {
    await ConfigManager.SetAlbumNickname(
      editingAlbum.value.accountEmail,
      editingAlbum.value.albumKey,
      editNicknameValue.value.trim(),
    )
    toast.success(t('albums.toastNicknameSaved'))
    showEditModal.value = false
    editingAlbum.value = null
    await loadData()
  } catch (err) {
    toast.error(t('albums.toastActionFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  } finally {
    isSavingNickname.value = false
  }
}

function openRelinkModal(album: TrackedAlbum) {
  relinkingAlbum.value = album
  relinkLinkOrKey.value = ''
  relinkNickname.value = album.name === album.albumKey ? '' : album.name
  relinkError.value = ''
  showRelinkModal.value = true
}

function closeRelinkModal() {
  if (isSavingRelink.value) return
  showRelinkModal.value = false
  relinkingAlbum.value = null
}

async function saveRelink() {
  if (!relinkingAlbum.value || !relinkLinkOrKey.value.trim()) return
  relinkError.value = ''
  isSavingRelink.value = true
  try {
    const updated = await ConfigManager.RelinkAlbum(
      relinkingAlbum.value.accountEmail,
      relinkingAlbum.value.albumKey,
      relinkLinkOrKey.value.trim(),
      relinkNickname.value.trim() || undefined,
    )
    toast.success(t('albums.toastRelinked', { name: updated.name || updated.albumKey }))
    showRelinkModal.value = false
    relinkingAlbum.value = null
    await loadData()
  } catch (err) {
    relinkError.value = err instanceof Error ? err.message : String(err)
  } finally {
    isSavingRelink.value = false
  }
}

function openSyncModal(album: TrackedAlbum) {
  syncTargetAlbum.value = album
  const matchingFolder = linkedFolderForAlbum(album)
  const fallbackFolder = watchedFolders.value.find(
    (wf) => !wf.accountEmail || wf.accountEmail.toLowerCase() === album.accountEmail.toLowerCase(),
  )
  syncFolderPath.value = matchingFolder?.path || fallbackFolder?.path || ''
  syncIncludeSubfolders.value = matchingFolder ? matchingFolder.includeSubfolders : false
  showSyncModal.value = true
}

function closeSyncModal() {
  showSyncModal.value = false
  syncTargetAlbum.value = null
}

async function pickSyncFolder() {
  try {
    const picked = await ConfigManager.PickUploadFolder()
    if (picked && picked.trim()) {
      syncFolderPath.value = picked.trim()
    }
  } catch (err) {
    toast.error(t('albums.toastActionFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  }
}

async function startAlbumSync() {
  if (!syncTargetAlbum.value || !syncFolderPath.value.trim() || isSyncing.value) return
  const album = syncTargetAlbum.value
  const folder = syncFolderPath.value.trim()
  const includeSubs = syncIncludeSubfolders.value
  showSyncModal.value = false
  syncTargetAlbum.value = null

  isSyncing.value = true
  isCancellingSync.value = false
  activeSyncAlbumName.value = album.name || album.albumKey
  activeSyncFolderPath.value = folder
  syncProgress.value = {
    folderPath: folder,
    albumName: album.name || album.albumKey,
    phase: 'scanning',
    scannedFiles: 0,
    totalFiles: 0,
    matchedCached: 0,
    attachedCount: 0,
    currentFile: '',
  }

  try {
    const res = await ConfigManager.SyncFolderToAlbum(
      folder,
      album.albumKey,
      album.accountEmail,
      includeSubs,
    )
    if (res.cancelled) {
      toast.info(t('albums.toastSyncCancelled'))
    } else if (res.missingOnRemote) {
      toast.error(t('albums.toastSyncMissing404', { album: res.albumName || album.name }))
    } else if (res.attachedCount > 0) {
      toast.success(
        t('albums.toastSyncSuccess', {
          attached: res.attachedCount,
          album: res.albumName || album.name,
        }),
      )
    } else {
      toast.info(t('albums.toastSyncNoCached', { scanned: res.totalScanned }))
    }
    await loadData()
  } catch (err) {
    toast.error(t('albums.toastActionFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  } finally {
    isSyncing.value = false
    isCancellingSync.value = false
    syncProgress.value = null
  }
}

async function cancelSync() {
  isCancellingSync.value = true
  try {
    await ConfigManager.CancelAlbumSync()
  } catch (err) {
    console.error('Failed to cancel album sync:', err)
  }
}

function openRemoveModal(album: TrackedAlbum) {
  removingAlbum.value = album
  showRemoveModal.value = true
}

function closeRemoveModal() {
  if (isRemovingAlbum.value) return
  showRemoveModal.value = false
  removingAlbum.value = null
}

async function confirmRemoveAlbum() {
  if (!removingAlbum.value) return
  isRemovingAlbum.value = true
  try {
    const removedName = removingAlbum.value.name || removingAlbum.value.albumKey
    await ConfigManager.RemoveTrackedAlbum(
      removingAlbum.value.accountEmail,
      removingAlbum.value.albumKey,
    )
    toast.success(t('albums.toastRemoved', { name: removedName }))
    showRemoveModal.value = false
    removingAlbum.value = null
    await loadData()
  } catch (err) {
    toast.error(t('albums.toastActionFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  } finally {
    isRemovingAlbum.value = false
  }
}

let unlistenSyncProgress: (() => void) | null = null

onMounted(() => {
  void loadData()
  unlistenSyncProgress = Events.On('album-sync:progress', (ev: { data: AlbumSyncProgress }) => {
    if (ev?.data && isSyncing.value) {
      syncProgress.value = ev.data
    }
  })
})

onUnmounted(() => {
  if (unlistenSyncProgress) {
    unlistenSyncProgress()
    unlistenSyncProgress = null
  }
})
</script>

<template>
  <div class="flex flex-col gap-6 max-w-4xl mx-auto px-4 pt-6 pb-12 w-full min-h-full">
    <!-- M3E Header -->
    <div class="flex flex-col sm:flex-row items-start sm:items-center justify-between gap-4">
      <div class="flex items-center gap-4 min-w-0">
        <M3Shape
          name="flower"
          hover-name="very-sunny"
          :size="48"
          tone="primary"
        >
          <M3Icon
            name="photo_library"
            :size="24"
            :filled="true"
          />
        </M3Shape>
        <div class="min-w-0">
          <h1 class="m3-headline-large text-[var(--md-sys-color-on-surface)] leading-tight">
            {{ t('albums.title') }}
          </h1>
          <p class="m3-body-medium mt-0.5">
            {{ t('albums.subtitle') }}
          </p>
        </div>
      </div>

      <M3Fab
        variant="extended"
        color="primary-container"
        icon="add"
        :label="t('albums.addAlbum')"
        :aria-label="t('albums.addAlbum')"
        class="shrink-0"
        @click="openAddModal()"
      />
    </div>

    <!-- Per-Account Indicator & Filter Chips -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="inline-flex items-center gap-2 rounded-full bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-1.5 m3-label-medium text-[var(--md-sys-color-on-surface)] max-w-full">
        <M3Icon
          name="account_circle"
          :size="18"
          class="shrink-0 text-[var(--md-sys-color-primary)]"
        />
        <span class="truncate">
          {{ activeAccountLabel ? t('albums.activeAccount', { account: activeAccountLabel }) : t('albums.noAccountSelected') }}
        </span>
      </div>

      <div
        v-if="accountsList.length > 1"
        role="group"
        :aria-label="t('albums.accountLabel')"
        class="flex flex-wrap items-center gap-1.5 max-w-full"
      >
        <M3Chip
          ref="allAccountsChipRef"
          variant="filter"
          :selected="accountFilter === 'ALL'"
          :aria-label="t('albums.allAccounts')"
          @update:selected="onAllAccountsChipUpdate"
        >
          {{ t('albums.allAccounts') }}
        </M3Chip>
        <M3Chip
          v-for="acc in accountsList"
          :key="acc"
          variant="filter"
          :selected="accountFilter === acc"
          :aria-label="acc"
          @update:selected="(sel) => onAccountChipUpdate(acc, sel)"
        >
          <span class="max-w-[180px] truncate">{{ acc }}</span>
        </M3Chip>
      </div>
    </div>

    <!-- Missing-Album 404 Recovery Banner -->
    <div
      v-if="missingAlbumsCount > 0"
      role="alert"
      data-missing-album-banner="true"
      class="flex items-start gap-3.5 rounded-[var(--md-sys-shape-corner-large-increased)] bg-[var(--md-sys-color-error-container)] p-4 text-[var(--md-sys-color-on-error-container)]"
    >
      <M3Icon
        name="broken_image"
        :filled="true"
        :size="22"
        class="shrink-0 mt-0.5 text-[var(--md-sys-color-on-error-container)]"
      />
      <div class="flex flex-col gap-1 min-w-0">
        <span class="m3-title-medium text-[var(--md-sys-color-on-error-container)]">
          {{ t('albums.missingBannerTitle', missingAlbumsCount) }}
        </span>
        <p class="m3-body-medium leading-relaxed !text-[var(--md-sys-color-on-error-container)]">
          {{ t('albums.missingBannerDesc') }}
        </p>
      </div>
    </div>

    <!-- Live Sync Existing Progress Card -->
    <div
      v-if="isSyncing && syncProgress"
      data-album-sync-progress="true"
      class="flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-large-increased)] bg-[var(--md-sys-color-surface-container-high)] p-5"
    >
      <div class="flex items-start justify-between gap-3">
        <div class="flex items-center gap-3 min-w-0">
          <M3Shape
            name="sunny"
            :size="44"
            :tone="syncProgress.phase === 'complete' ? 'tertiary' : 'primary'"
            :interactive="false"
          >
            <M3Icon
              v-if="syncProgress.phase === 'complete'"
              name="check"
              :size="20"
            />
            <M3LoadingIndicator
              v-else
              size="xs"
            />
          </M3Shape>
          <div class="flex flex-col min-w-0">
            <span class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate">
              {{ t('albums.syncingTitle', { album: activeSyncAlbumName }) }}
            </span>
            <span class="m3-mono m3-body-small text-[var(--md-sys-color-on-surface-variant)] truncate">
              {{ activeSyncFolderPath }}
            </span>
          </div>
        </div>

        <M3Button
          variant="outlined"
          size="xs"
          icon="close"
          :disabled="isCancellingSync"
          @click="cancelSync"
        >
          {{ t('albums.cancelSync') }}
        </M3Button>
      </div>

      <M3WavyProgress
        :value="syncProgressPercent"
        :max="100"
        :indeterminate="syncProgress.phase === 'scanning' || syncProgress.phase === 'hashing'"
      />

      <div class="flex flex-wrap items-center justify-between gap-2 m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
        <span class="rounded-full bg-[var(--md-sys-color-tertiary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-tertiary-container)]">
          {{ syncPhaseLabel }}
        </span>
        <span class="tabular-nums">
          {{
            t('albums.syncProgressCounts', {
              scanned: syncProgress.scannedFiles,
              total: syncProgress.totalFiles,
              matched: syncProgress.matchedCached,
              attached: syncProgress.attachedCount,
            })
          }}
        </span>
      </div>
    </div>

    <!-- Loading State -->
    <div
      v-if="isLoading"
      class="flex flex-col items-center justify-center gap-3 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-low)] p-12"
    >
      <M3LoadingIndicator size="md" />
    </div>

    <!-- Empty State -->
    <div
      v-else-if="visibleAlbums.length === 0"
      class="flex flex-col items-center justify-center gap-3 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-low)] p-12 text-center"
    >
      <M3Shape
        name="puffy"
        hover-name="sunny"
        :size="64"
        tone="secondary"
      >
        <M3Icon
          name="photo_library"
          :size="28"
        />
      </M3Shape>
      <div class="flex flex-col gap-1 max-w-sm">
        <h2 class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
          {{ t('albums.emptyTitle') }}
        </h2>
        <p class="m3-body-medium leading-relaxed">
          {{ t('albums.emptySubtitle') }}
        </p>
      </div>
      <M3Button
        variant="filled"
        size="s"
        icon="add"
        class="mt-2"
        @click="openAddModal()"
      >
        {{ t('albums.addAlbum') }}
      </M3Button>
    </div>

    <!-- Tracked Albums Segmented List -->
    <div
      v-else
      class="flex flex-col gap-1"
    >
      <div
        v-for="album in visibleAlbums"
        :key="`${album.accountEmail}::${album.albumKey}`"
        data-tracked-album-row="true"
        class="group flex flex-col sm:flex-row sm:items-center justify-between gap-3.5 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-large-increased)] last:rounded-b-[var(--md-sys-shape-corner-large-increased)] p-4 sm:p-5 transition-colors duration-[var(--md-sys-motion-duration-effects-fast)] ease-[var(--md-sys-motion-easing-fast-effects)]"
        :class="
          album.missingOnRemote
            ? 'bg-[var(--md-sys-color-surface-container-high)]'
            : 'bg-[var(--md-sys-color-surface-container)]'
        "
      >
        <div class="flex items-start sm:items-center gap-3.5 min-w-0 flex-1">
          <M3Shape
            :name="album.missingOnRemote ? 'soft-boom' : '6-sided-cookie'"
            :hover-name="album.missingOnRemote ? undefined : 'very-sunny'"
            :size="44"
            :tone="album.missingOnRemote ? 'error' : 'primary'"
          >
            <M3Icon
              :name="album.missingOnRemote ? 'link_off' : 'photo_album'"
              :filled="true"
              :size="20"
            />
          </M3Shape>

          <div class="flex flex-col gap-1 min-w-0 flex-1">
            <div class="flex items-center gap-2 flex-wrap">
              <span class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate max-w-full">
                {{ album.name || album.albumKey }}
              </span>

              <span
                v-if="album.missingOnRemote"
                class="rounded-full bg-[var(--md-sys-color-error-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-error-container)]"
              >
                {{ t('albums.missingBadge') }}
              </span>

              <span
                v-if="linkedFolderForAlbum(album)"
                class="inline-flex items-center gap-1 rounded-full bg-[var(--md-sys-color-tertiary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-tertiary-container)] max-w-[200px]"
                :title="linkedFolderForAlbum(album)!.path"
              >
                <M3Icon
                  name="folder"
                  :size="14"
                  :filled="true"
                  class="shrink-0"
                />
                <span class="truncate">{{ folderBasename(linkedFolderForAlbum(album)!.path) }}</span>
              </span>

              <span class="rounded-full bg-[var(--md-sys-color-surface-container-highest)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-surface-variant)] truncate max-w-[200px]">
                {{ album.accountEmail }}
              </span>
            </div>

            <div class="flex flex-wrap items-center gap-x-3 gap-y-1 m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
              <span
                class="m3-mono truncate max-w-[240px]"
                :title="album.albumKey"
              >
                {{ truncateKey(album.albumKey) }}
              </span>
              <span>•</span>
              <span>{{ t('albums.lastUsed', { time: formatRelativeTime(album.lastUsedAt) }) }}</span>
            </div>
          </div>
        </div>

        <!-- Per-Row M3E Split Button -->
        <M3SplitButton
          class="shrink-0 self-start sm:self-center"
          :variant="album.missingOnRemote ? 'filled' : 'tonal'"
          size="s"
          :label="album.missingOnRemote ? t('albums.relink') : t('albums.syncExisting')"
          :icon="album.missingOnRemote ? 'link' : 'sync'"
          :menu-label="album.name || album.albumKey"
          :disabled="!album.missingOnRemote && isSyncing"
          :items="getAlbumRowMenuItems(album)"
          @action="album.missingOnRemote ? openRelinkModal(album) : openSyncModal(album)"
          @menu-select="(detail) => onAlbumMenuSelect(album, detail)"
        />
      </div>
    </div>

    <!-- Modal 1: Add Album -->
    <Teleport to="body">
      <Transition name="m3-dialog-modal">
        <div
          v-if="showAddModal"
          class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
          @click.self="closeAddModal"
        >
          <div
            ref="addDialogRef"
            tabindex="-1"
            class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col gap-5 w-full max-w-lg rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] p-6 outline-none overflow-hidden focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
            role="dialog"
            aria-modal="true"
            aria-labelledby="add-album-modal-title"
          >
            <div class="flex items-start justify-between gap-3 shrink-0">
              <div class="flex items-center gap-3.5 min-w-0">
                <M3Shape
                  name="9-sided-cookie"
                  :size="48"
                  tone="primary"
                >
                  <M3Icon
                    name="add_photo_alternate"
                    :filled="true"
                    :size="24"
                  />
                </M3Shape>
                <h2
                  id="add-album-modal-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                >
                  {{ t('albums.addModalTitle') }}
                </h2>
              </div>
              <M3IconButton
                icon="close"
                variant="standard"
                size="s"
                :disabled="isSubmittingAdd"
                :aria-label="t('albums.close')"
                :title="t('albums.close')"
                class="shrink-0"
                @click="closeAddModal"
              />
            </div>

            <!-- Account selector when multiple accounts exist -->
            <div
              v-if="accountsList.length > 1"
              class="flex items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] px-4 py-2.5 shrink-0"
            >
              <span class="m3-label-large text-[var(--md-sys-color-on-surface)]">
                {{ t('albums.accountLabel') }}
              </span>
              <M3Select
                v-model="addTargetAccount"
                :options="accountSelectOptions"
                :aria-label="t('albums.accountLabel')"
                surface-tone="highest"
              />
            </div>

            <!-- Body -->
            <div class="m3-dialog-body flex-1 min-h-0 overflow-y-auto pr-1">
              <div class="flex flex-col gap-3.5 py-1">
                <M3TextField
                  id="add-album-key-input"
                  v-model="addLinkOrKey"
                  :label="t('albums.linkOrKeyLabel')"
                  :placeholder="t('albums.linkOrKeyPlaceholder')"
                  :supporting-text="t('albums.linkOrKeyHelp')"
                  :error-text="addError || undefined"
                  leading-icon="link"
                  autofocus
                  @keydown.enter="submitAddAlbum"
                />
                <M3TextField
                  id="add-album-nickname-input"
                  v-model="addNickname"
                  :label="t('albums.nicknameLabel')"
                  :placeholder="t('albums.nicknamePlaceholder')"
                  leading-icon="label"
                  @keydown.enter="submitAddAlbum"
                />
              </div>
            </div>

            <!-- Footer -->
            <div class="flex items-center justify-end pt-1 shrink-0">
              <M3ButtonGroup class="flex-wrap justify-end">
                <M3Button
                  variant="text"
                  size="s"
                  :disabled="isSubmittingAdd"
                  @click="closeAddModal"
                >
                  {{ t('albums.cancel') }}
                </M3Button>
                <M3Button
                  variant="filled"
                  size="s"
                  :loading="isSubmittingAdd"
                  :disabled="!addLinkOrKey.trim()"
                  @click="submitAddAlbum"
                >
                  {{ isSubmittingAdd ? t('albums.adding') : t('albums.saveAlbum') }}
                </M3Button>
              </M3ButtonGroup>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>

    <!-- Modal 2: Edit Nickname -->
    <Teleport to="body">
      <Transition name="m3-dialog-modal">
        <div
          v-if="showEditModal && editingAlbum"
          class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
          @click.self="closeEditModal"
        >
          <div
            ref="editDialogRef"
            tabindex="-1"
            class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col gap-5 w-full max-w-md rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] p-6 outline-none overflow-hidden focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
            role="dialog"
            aria-modal="true"
            aria-labelledby="edit-nickname-modal-title"
          >
            <div class="flex items-start justify-between gap-3 shrink-0">
              <div class="flex items-center gap-3.5 min-w-0">
                <M3Shape
                  name="pentagon"
                  :size="48"
                  tone="secondary"
                >
                  <M3Icon
                    name="edit"
                    :filled="true"
                    :size="22"
                  />
                </M3Shape>
                <div class="flex flex-col min-w-0">
                  <h2
                    id="edit-nickname-modal-title"
                    class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                  >
                    {{ t('albums.editModalTitle') }}
                  </h2>
                  <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('albums.editModalSubtitle') }}
                  </p>
                </div>
              </div>
              <M3IconButton
                icon="close"
                variant="standard"
                size="s"
                :disabled="isSavingNickname"
                :aria-label="t('albums.close')"
                :title="t('albums.close')"
                class="shrink-0"
                @click="closeEditModal"
              />
            </div>

            <div class="m3-dialog-body flex-1 min-h-0 overflow-y-auto py-1">
              <M3TextField
                id="edit-album-nickname-input"
                v-model="editNicknameValue"
                :label="t('albums.nicknameLabel')"
                :placeholder="t('albums.nicknamePlaceholder')"
                leading-icon="label"
                autofocus
                @keydown.enter="saveNickname"
              />
            </div>

            <div class="flex items-center justify-end pt-1 shrink-0">
              <M3ButtonGroup class="flex-wrap justify-end">
                <M3Button
                  variant="text"
                  size="s"
                  :disabled="isSavingNickname"
                  @click="closeEditModal"
                >
                  {{ t('albums.cancel') }}
                </M3Button>
                <M3Button
                  variant="filled"
                  size="s"
                  :loading="isSavingNickname"
                  @click="saveNickname"
                >
                  {{ t('albums.saveNickname') }}
                </M3Button>
              </M3ButtonGroup>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>

    <!-- Modal 3: Relink Album -->
    <Teleport to="body">
      <Transition name="m3-dialog-modal">
        <div
          v-if="showRelinkModal && relinkingAlbum"
          class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
          @click.self="closeRelinkModal"
        >
          <div
            ref="relinkDialogRef"
            tabindex="-1"
            class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col gap-5 w-full max-w-md rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] p-6 outline-none overflow-hidden focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
            role="dialog"
            aria-modal="true"
            aria-labelledby="relink-album-modal-title"
          >
            <div class="flex items-start justify-between gap-3 shrink-0">
              <div class="flex items-center gap-3.5 min-w-0">
                <M3Shape
                  name="4-leaf-clover"
                  :size="48"
                  tone="tertiary"
                >
                  <M3Icon
                    name="link"
                    :filled="true"
                    :size="24"
                  />
                </M3Shape>
                <div class="flex flex-col min-w-0">
                  <h2
                    id="relink-album-modal-title"
                    class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                  >
                    {{ t('albums.relinkModalTitle') }}
                  </h2>
                </div>
              </div>
              <M3IconButton
                icon="close"
                variant="standard"
                size="s"
                :disabled="isSavingRelink"
                :aria-label="t('albums.close')"
                :title="t('albums.close')"
                class="shrink-0"
                @click="closeRelinkModal"
              />
            </div>

            <div class="m3-dialog-body flex-1 min-h-0 overflow-y-auto flex flex-col gap-4 py-1 pr-1">
              <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] leading-relaxed">
                {{ t('albums.relinkModalSubtitle', { name: relinkingAlbum.name || relinkingAlbum.albumKey }) }}
              </p>

              <div class="flex flex-col gap-3.5">
                <M3TextField
                  id="relink-album-key-input"
                  v-model="relinkLinkOrKey"
                  :label="t('albums.newLinkLabel')"
                  :placeholder="t('albums.newLinkPlaceholder')"
                  :error-text="relinkError || undefined"
                  leading-icon="link"
                  autofocus
                  @keydown.enter="saveRelink"
                />
                <M3TextField
                  id="relink-album-nickname-input"
                  v-model="relinkNickname"
                  :label="t('albums.newNicknameLabel')"
                  :placeholder="t('albums.nicknamePlaceholder')"
                  leading-icon="label"
                  @keydown.enter="saveRelink"
                />
              </div>
            </div>

            <div class="flex items-center justify-end pt-1 shrink-0">
              <M3ButtonGroup class="flex-wrap justify-end">
                <M3Button
                  variant="text"
                  size="s"
                  :disabled="isSavingRelink"
                  @click="closeRelinkModal"
                >
                  {{ t('albums.cancel') }}
                </M3Button>
                <M3Button
                  variant="filled"
                  size="s"
                  icon="link"
                  :loading="isSavingRelink"
                  :disabled="!relinkLinkOrKey.trim()"
                  @click="saveRelink"
                >
                  {{ t('albums.saveRelink') }}
                </M3Button>
              </M3ButtonGroup>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>

    <!-- Modal 4: Sync Existing Photos -->
    <Teleport to="body">
      <Transition name="m3-dialog-modal">
        <div
          v-if="showSyncModal && syncTargetAlbum"
          class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
          @click.self="closeSyncModal"
        >
          <div
            ref="syncDialogRef"
            tabindex="-1"
            class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col gap-4 w-full max-w-lg rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] p-6 outline-none overflow-hidden focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
            role="dialog"
            aria-modal="true"
            aria-labelledby="sync-album-modal-title"
          >
            <div class="flex items-start justify-between gap-3 shrink-0">
              <div class="flex items-center gap-3.5 min-w-0">
                <M3Shape
                  name="soft-burst"
                  :size="48"
                  tone="primary"
                >
                  <M3Icon
                    name="sync"
                    :filled="true"
                    :size="24"
                  />
                </M3Shape>
                <div class="flex flex-col min-w-0">
                  <h2
                    id="sync-album-modal-title"
                    class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                  >
                    {{ t('albums.syncModalTitle') }}
                  </h2>
                  <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] truncate">
                    {{ t('albums.syncModalSubtitle', { name: syncTargetAlbum.name || syncTargetAlbum.albumKey }) }}
                  </p>
                </div>
              </div>
              <M3IconButton
                icon="close"
                variant="standard"
                size="s"
                :aria-label="t('albums.close')"
                :title="t('albums.close')"
                class="shrink-0"
                @click="closeSyncModal"
              />
            </div>

            <div class="m3-dialog-body flex-1 min-h-0 overflow-y-auto flex flex-col gap-4 pr-1">
              <!-- Zero re-upload info callout (tertiary-container highlight) -->
              <div class="flex items-start gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-tertiary-container)] px-4 py-3 text-[var(--md-sys-color-on-tertiary-container)]">
                <M3Icon
                  name="bolt"
                  :filled="true"
                  :size="20"
                  class="shrink-0 mt-0.5"
                />
                <p class="m3-body-medium leading-relaxed !text-[var(--md-sys-color-on-tertiary-container)]">
                  {{ t('albums.syncZeroReuploadNote') }}
                </p>
              </div>

              <!-- Quick-select from configured watched folders -->
              <div
                v-if="watchedFolders.length > 0"
                class="flex flex-col gap-2"
              >
                <span class="m3-label-medium text-[var(--md-sys-color-on-surface-variant)]">
                  {{ t('albums.watchedFoldersQuickPick') }}
                </span>
                <div
                  role="group"
                  :aria-label="t('albums.watchedFoldersQuickPick')"
                  class="flex flex-wrap gap-1.5"
                >
                  <M3Chip
                    v-for="wf in watchedFolders"
                    :key="wf.path"
                    variant="filter"
                    :selected="syncFolderPath === wf.path"
                    icon="folder"
                    :aria-label="folderBasename(wf.path)"
                    @update:selected="syncFolderPath = wf.path; syncIncludeSubfolders = wf.includeSubfolders"
                  >
                    <span class="max-w-[180px] truncate">{{ folderBasename(wf.path) }}</span>
                  </M3Chip>
                </div>
              </div>

              <!-- Selected Folder Row + Picker -->
              <div class="flex items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-3.5">
                <div class="flex flex-col min-w-0 flex-1">
                  <span class="m3-label-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('albums.selectedFolderLabel') }}
                  </span>
                  <span
                    class="m3-mono m3-body-medium truncate mt-0.5"
                    :class="syncFolderPath ? 'text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
                    :title="syncFolderPath"
                  >
                    {{ syncFolderPath || t('albums.noFolderChosen') }}
                  </span>
                </div>
                <M3Button
                  variant="tonal"
                  size="s"
                  icon="folder_open"
                  class="shrink-0"
                  @click="pickSyncFolder"
                >
                  {{ t('albums.chooseFolderBtn') }}
                </M3Button>
              </div>

              <!-- Include Subfolders Switch -->
              <div class="flex items-center justify-between gap-4 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] px-4 py-3">
                <label
                  for="sync-include-subfolders-switch"
                  class="m3-title-medium text-[var(--md-sys-color-on-surface)] cursor-pointer"
                >
                  {{ t('albums.includeSubfolders') }}
                </label>
                <M3Switch
                  id="sync-include-subfolders-switch"
                  :model-value="syncIncludeSubfolders"
                  :aria-label="t('albums.includeSubfolders')"
                  @update:model-value="syncIncludeSubfolders = $event"
                />
              </div>
            </div>

            <div class="flex items-center justify-end pt-1 shrink-0">
              <M3ButtonGroup class="flex-wrap justify-end">
                <M3Button
                  variant="text"
                  size="s"
                  @click="closeSyncModal"
                >
                  {{ t('albums.cancel') }}
                </M3Button>
                <M3Button
                  variant="filled"
                  size="s"
                  icon="sync"
                  :disabled="!syncFolderPath.trim()"
                  @click="startAlbumSync"
                >
                  {{ t('albums.startSync') }}
                </M3Button>
              </M3ButtonGroup>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>

    <!-- Modal 5: Remove Tracked Album Confirmation -->
    <Teleport to="body">
      <Transition name="m3-dialog-modal">
        <div
          v-if="showRemoveModal && removingAlbum"
          class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
          @click.self="closeRemoveModal"
        >
          <div
            ref="removeDialogRef"
            tabindex="-1"
            class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col gap-5 w-full max-w-[420px] rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] p-6 outline-none overflow-hidden focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="remove-album-modal-title"
          >
            <div class="flex flex-col items-center text-center gap-3 flex-1 min-h-0 overflow-y-auto justify-center sm:justify-start">
              <M3Shape
                name="soft-boom"
                :size="56"
                tone="error"
              >
                <M3Icon
                  name="delete"
                  :filled="true"
                  :size="26"
                />
              </M3Shape>
              <div class="flex flex-col gap-1.5">
                <h2
                  id="remove-album-modal-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                >
                  {{ t('albums.removeModalTitle') }}
                </h2>
                <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] leading-relaxed">
                  {{ t('albums.removeModalDesc', { name: removingAlbum.name || removingAlbum.albumKey }) }}
                </p>
              </div>
            </div>

            <div class="flex items-center justify-end pt-1 shrink-0">
              <M3ButtonGroup class="flex-wrap justify-end">
                <M3Button
                  variant="text"
                  size="s"
                  :disabled="isRemovingAlbum"
                  @click="closeRemoveModal"
                >
                  {{ t('albums.cancel') }}
                </M3Button>
                <M3Button
                  variant="filled"
                  destructive
                  size="s"
                  :loading="isRemovingAlbum"
                  @click="confirmRemoveAlbum"
                >
                  {{ t('albums.confirmRemove') }}
                </M3Button>
              </M3ButtonGroup>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
  </div>
</template>
