import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createI18n } from 'vue-i18n'
import CacheInspectorModal from './CacheInspectorModal.vue'
import type { HashCacheEntry } from '../types/cache'

const {
  mockSearchHashEntries,
  mockDeleteHashEntries,
  mockClearHashCache,
} = vi.hoisted(() => ({
  mockSearchHashEntries: vi.fn(),
  mockDeleteHashEntries: vi.fn(),
  mockClearHashCache: vi.fn(),
}))

vi.mock('../../bindings/app/core', () => ({
  ConfigManager: {
    SearchHashEntries: mockSearchHashEntries,
    DeleteHashEntries: mockDeleteHashEntries,
    ClearHashCache: mockClearHashCache,
  },
}))

function createTestI18n() {
  return createI18n({
    legacy: false,
    locale: 'en',
    messages: {
      en: {
        cacheInspector: {
          title: 'Local Hash Cache',
          totalBadge: '{count} cached',
          close: 'Close',
          searchLabel: 'Search cached files',
          searchPlaceholder: 'Filter by filename, path, or SHA-1',
          clearSearch: 'Clear search',
          selectedCount: '{count} selected',
          clearSelection: 'Clear',
          removeSelected: 'Remove Selected ({count})',
          loading: 'Loading cached entries...',
          loadError: 'Failed to load cache entries',
          retry: 'Retry',
          emptyTitle: 'No cached hashes',
          emptyDesc: 'Backed up files for this account will appear here.',
          emptySearchTitle: 'No matching entries',
          emptySearchDesc: 'Try a different search filter.',
          selectEntry: 'Select {name}',
          evict: 'Evict entry',
          evictEntry: 'Evict {name}',
          unknownPath: 'Unknown path',
          previousPage: 'Previous',
          nextPage: 'Next',
          pageIndicator: 'Page {page} of {totalPages}',
          clearAll: 'Clear All',
          clearAllConfirmPrompt: 'Clear the entire local hash cache for all accounts?',
          cancel: 'Cancel',
          confirmClearAll: 'Confirm Clear All',
          actionError: 'Cache update failed',
        },
      },
    },
  })
}

function makeEntries(count: number, startIdx = 1): HashCacheEntry[] {
  return Array.from({ length: count }, (_, idx) => {
    const n = startIdx + idx
    return {
      accountEmail: 'user@gmail.com',
      sha1B64: `sha-${n}`,
      mediaKey: `media-${n}`,
      fileSize: 1024 * n,
      mtime: 1700000000 + n,
      createdAt: 1700000100 + n,
      filePath: `/home/user/Photos/IMG_${String(n).padStart(3, '0')}.jpg`,
    }
  })
}

describe('CacheInspectorModal', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    vi.useFakeTimers()
    mockDeleteHashEntries.mockResolvedValue(1)
    mockClearHashCache.mockResolvedValue(3)
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('loads initial page on open and displays total badge and entries', async () => {
    mockSearchHashEntries.mockResolvedValueOnce({
      entries: makeEntries(2),
      totalCount: 2,
    })

    const wrapper = mount(CacheInspectorModal, {
      props: {
        modelValue: true,
        accountEmail: 'user@gmail.com',
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(mockSearchHashEntries).toHaveBeenCalledWith('user@gmail.com', '', 25, 0)
    expect(wrapper.find('md-shape').attributes('name')).toBe('puffy-diamond')
    expect(wrapper.find('md-search-bar').exists()).toBe(true)
    expect(wrapper.find('[data-cache-total-badge="true"]').text()).toBe('2 cached')
    expect(wrapper.findAll('[data-cache-row="true"]')).toHaveLength(2)
    expect(wrapper.findAll('md-checkbox[data-cache-checkbox="true"]')).toHaveLength(2)
    expect(wrapper.text()).toContain('IMG_001.jpg')
    expect(wrapper.text()).toContain('IMG_002.jpg')

    wrapper.unmount()
  })

  it('debounces search queries and supports clearing search', async () => {
    mockSearchHashEntries
      .mockResolvedValueOnce({ entries: makeEntries(2), totalCount: 2 })
      .mockResolvedValueOnce({ entries: makeEntries(1, 99), totalCount: 1 })
      .mockResolvedValueOnce({ entries: makeEntries(2), totalCount: 2 })

    const wrapper = mount(CacheInspectorModal, {
      props: {
        modelValue: true,
        accountEmail: 'user@gmail.com',
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    const input = wrapper.find('#cache-inspector-search')
    await input.setValue('vacation')

    expect(mockSearchHashEntries).toHaveBeenCalledTimes(1)

    await vi.advanceTimersByTimeAsync(250)
    await flushPromises()

    expect(mockSearchHashEntries).toHaveBeenNthCalledWith(2, 'user@gmail.com', 'vacation', 25, 0)
    expect(wrapper.text()).toContain('IMG_099.jpg')

    const clearBtn = wrapper.find('md-icon-button[aria-label="Clear search"]')
    expect(clearBtn.exists()).toBe(true)
    await clearBtn.trigger('click')
    await flushPromises()

    expect(mockSearchHashEntries).toHaveBeenNthCalledWith(3, 'user@gmail.com', '', 25, 0)

    wrapper.unmount()
  })

  it('paginates forward and backward using offset = page * 25', async () => {
    mockSearchHashEntries
      .mockResolvedValueOnce({ entries: makeEntries(25, 1), totalCount: 60 })
      .mockResolvedValueOnce({ entries: makeEntries(25, 26), totalCount: 60 })
      .mockResolvedValueOnce({ entries: makeEntries(25, 1), totalCount: 60 })

    const wrapper = mount(CacheInspectorModal, {
      props: {
        modelValue: true,
        accountEmail: 'user@gmail.com',
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(wrapper.find('[data-cache-page-indicator="true"]').text()).toBe('Page 1 of 3')
    const prevBtn = wrapper.find('[data-cache-prev="true"]')
    const nextBtn = wrapper.find('[data-cache-next="true"]')
    expect((prevBtn.element as HTMLButtonElement).disabled).toBe(true)
    expect((nextBtn.element as HTMLButtonElement).disabled).toBe(false)

    await nextBtn.trigger('click')
    await flushPromises()

    expect(mockSearchHashEntries).toHaveBeenNthCalledWith(2, 'user@gmail.com', '', 25, 25)
    expect(wrapper.find('[data-cache-page-indicator="true"]').text()).toBe('Page 2 of 3')

    await prevBtn.trigger('click')
    await flushPromises()

    expect(mockSearchHashEntries).toHaveBeenNthCalledWith(3, 'user@gmail.com', '', 25, 0)
    expect(wrapper.find('[data-cache-page-indicator="true"]').text()).toBe('Page 1 of 3')

    wrapper.unmount()
  })

  it('supports selective multi-row removal and emits changed', async () => {
    mockSearchHashEntries
      .mockResolvedValueOnce({ entries: makeEntries(3, 1), totalCount: 3 })
      .mockResolvedValueOnce({ entries: makeEntries(1, 3), totalCount: 1 })

    const wrapper = mount(CacheInspectorModal, {
      props: {
        modelValue: true,
        accountEmail: 'user@gmail.com',
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(wrapper.find('[data-cache-selection-bar="true"]').exists()).toBe(false)

    const checkboxes = wrapper.findAll('[data-cache-checkbox="true"]')
    await checkboxes[0].trigger('click')
    await checkboxes[1].trigger('click')

    const selectionBar = wrapper.find('[data-cache-selection-bar="true"]')
    expect(selectionBar.exists()).toBe(true)
    expect(selectionBar.text()).toContain('2 selected')

    const removeBtn = wrapper.find('[data-cache-remove-selected="true"]')
    expect(removeBtn.text()).toContain('Remove Selected (2)')
    await removeBtn.trigger('click')
    await flushPromises()

    expect(mockDeleteHashEntries).toHaveBeenCalledWith('user@gmail.com', ['sha-1', 'sha-2'])
    expect(wrapper.emitted('changed')).toHaveLength(1)
    expect(mockSearchHashEntries).toHaveBeenCalledTimes(2)
    expect(wrapper.find('[data-cache-selection-bar="true"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('requires two-step inline confirmation before calling ClearHashCache', async () => {
    mockSearchHashEntries.mockResolvedValueOnce({
      entries: makeEntries(2, 1),
      totalCount: 2,
    })

    const wrapper = mount(CacheInspectorModal, {
      props: {
        modelValue: true,
        accountEmail: 'user@gmail.com',
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    const clearAllBtn = wrapper.find('[data-cache-clear-all-btn="true"]')
    await clearAllBtn.trigger('click')

    expect(mockClearHashCache).not.toHaveBeenCalled()
    expect(wrapper.find('[data-cache-clear-confirm="true"]').exists()).toBe(true)

    const confirmBtn = wrapper.find('[data-cache-confirm-clear-btn="true"]')
    await confirmBtn.trigger('click')
    await flushPromises()

    expect(mockClearHashCache).toHaveBeenCalledTimes(1)
    expect(wrapper.emitted('changed')).toHaveLength(1)
    expect(wrapper.find('[data-cache-empty="true"]').exists()).toBe(true)
    expect(wrapper.find('[data-cache-total-badge="true"]').text()).toBe('0 cached')

    wrapper.unmount()
  })
})
