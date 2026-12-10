import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createI18n } from 'vue-i18n'
import FreeUpSpaceModal from './FreeUpSpaceModal.vue'
import type { FreeUpSpaceResult, ReclaimableSpaceScan } from '../types/cache'

const {
  mockScanReclaimableSpace,
  mockFreeUpSpace,
} = vi.hoisted(() => ({
  mockScanReclaimableSpace: vi.fn(),
  mockFreeUpSpace: vi.fn(),
}))

vi.mock('../../bindings/app/core', () => ({
  ConfigManager: {
    ScanReclaimableSpace: mockScanReclaimableSpace,
    FreeUpSpace: mockFreeUpSpace,
  },
}))

function createTestI18n() {
  return createI18n({
    legacy: false,
    locale: 'en',
    messages: {
      en: {
        freeUpSpace: {
          title: 'Free Up Space',
          close: 'Close',
          safeTrashTitle: 'Moved safely to OS Trash',
          safeTrashDesc: 'Files are never permanently deleted and only SHA-1 verified backups for this account are eligible.',
          scanning: 'Scanning folder...',
          scanError: 'Failed to scan folder',
          retry: 'Retry',
          reclaimableFilesStat: 'Reclaimable files',
          reclaimableSizeStat: 'Space to reclaim',
          skippedUnverifiedStat: 'Skipped unverified',
          selectAll: 'Select All',
          deselectAll: 'Deselect All',
          selectedSummary: '{selected} of {total} files selected',
          emptyTitle: 'No reclaimable files found',
          emptyDesc: 'All files in this folder are either not backed up yet or unverified.',
          emptySkippedNote: '{count} unverified files were safely left untouched.',
          moveToTrash: 'Move {count} Files to Trash',
          cancel: 'Cancel',
          done: 'Done',
          actionError: 'Could not move files to Trash',
          resultTitle: 'Moved to Trash',
          resultPartialTitle: 'Moved to Trash with warnings',
          resultSubtitle: 'Moved {count} files to Trash, freeing {bytes}.',
          resultSkipped: '{count} files were skipped.',
          resultErrorsTitle: '{count} errors occurred',
        },
      },
    },
  })
}

const sampleScan: ReclaimableSpaceScan = {
  folderPath: '/home/user/Photos',
  accountEmail: 'user@gmail.com',
  files: [
    {
      path: '/home/user/Photos/IMG_001.jpg',
      fileName: 'IMG_001.jpg',
      sizeBytes: 2_097_152,
      sha1B64: 'sha-1',
      mediaKey: 'media-1',
    },
    {
      path: '/home/user/Photos/IMG_002.jpg',
      fileName: 'IMG_002.jpg',
      sizeBytes: 1_048_576,
      sha1B64: 'sha-2',
      mediaKey: 'media-2',
    },
    {
      path: '/home/user/Photos/sub/VID_003.mp4',
      fileName: 'VID_003.mp4',
      sizeBytes: 5_242_880,
      sha1B64: 'sha-3',
      mediaKey: 'media-3',
    },
  ],
  totalBytes: 8_388_608,
  skippedUnverified: 4,
}

describe('FreeUpSpaceModal', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('runs dry-run scan on open, displays safe-trash callout, stats, and selects all files by default', async () => {
    mockScanReclaimableSpace.mockResolvedValueOnce(sampleScan)

    const wrapper = mount(FreeUpSpaceModal, {
      props: {
        modelValue: true,
        folderPath: '/home/user/Photos',
        accountEmail: 'user@gmail.com',
        includeSubfolders: true,
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(mockScanReclaimableSpace).toHaveBeenCalledWith(
      '/home/user/Photos',
      'user@gmail.com',
      true,
    )
    expect(wrapper.find('md-shape').attributes('name')).toBe('clam-shell')
    expect(wrapper.find('[data-freeup-folder-pill="true"]').text()).toBe('Photos')
    expect(wrapper.find('[data-freeup-safe-callout="true"]').text()).toContain('OS Trash')
    expect(wrapper.find('[data-freeup-skipped-stat="true"]').text()).toContain('4')
    expect(wrapper.findAll('[data-freeup-file-row="true"]')).toHaveLength(3)
    expect(wrapper.find('md-checkbox[data-freeup-toggle-all="true"]').exists()).toBe(true)
    expect(wrapper.find('[data-freeup-confirm="true"]').text()).toContain('Move 3 Files to Trash')

    wrapper.unmount()
  })

  it('allows unchecking a file and passes only checked paths to FreeUpSpace, then renders result', async () => {
    mockScanReclaimableSpace.mockResolvedValueOnce(sampleScan)
    const freeResult: FreeUpSpaceResult = {
      trashedCount: 2,
      freedBytes: 7_340_032,
      skippedCount: 0,
      errors: [],
    }
    mockFreeUpSpace.mockResolvedValueOnce(freeResult)

    const wrapper = mount(FreeUpSpaceModal, {
      props: {
        modelValue: true,
        folderPath: '/home/user/Photos',
        accountEmail: 'user@gmail.com',
        includeSubfolders: true,
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    const rows = wrapper.findAll('[data-freeup-file-row="true"]')
    await rows[1].trigger('click')

    const confirmBtn = wrapper.find('[data-freeup-confirm="true"]')
    expect(confirmBtn.text()).toContain('Move 2 Files to Trash')

    await confirmBtn.trigger('click')
    await flushPromises()

    expect(mockFreeUpSpace).toHaveBeenCalledWith(
      ['/home/user/Photos/IMG_001.jpg', '/home/user/Photos/sub/VID_003.mp4'],
      'user@gmail.com',
      '/home/user/Photos',
    )
    expect(wrapper.emitted('completed')?.[0]).toEqual([freeResult])

    const resultPanel = wrapper.find('[data-freeup-result="true"]')
    expect(resultPanel.exists()).toBe(true)
    expect(resultPanel.text()).toContain('Moved 2 files to Trash, freeing 7 MB.')

    wrapper.unmount()
  })

  it('renders empty state when zero reclaimable files are found', async () => {
    mockScanReclaimableSpace.mockResolvedValueOnce({
      folderPath: '/home/user/Photos',
      accountEmail: 'user@gmail.com',
      files: [],
      totalBytes: 0,
      skippedUnverified: 2,
    })

    const wrapper = mount(FreeUpSpaceModal, {
      props: {
        modelValue: true,
        folderPath: '/home/user/Photos',
        accountEmail: 'user@gmail.com',
        includeSubfolders: false,
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(wrapper.find('[data-freeup-empty="true"]').exists()).toBe(true)
    expect(wrapper.find('[data-freeup-empty="true"]').text()).toContain('2 unverified files')
    expect(wrapper.find('[data-freeup-confirm="true"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('ignores stale scan results if closed before scan resolves', async () => {
    let resolveScan!: (v: ReclaimableSpaceScan) => void
    mockScanReclaimableSpace.mockImplementationOnce(
      () =>
        new Promise((res) => {
          resolveScan = res
        }),
    )

    const wrapper = mount(FreeUpSpaceModal, {
      props: {
        modelValue: true,
        folderPath: '/home/user/Photos',
        accountEmail: 'user@gmail.com',
        includeSubfolders: true,
      },
      global: {
        plugins: [createTestI18n()],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()
    expect(wrapper.find('[data-freeup-loading="true"]').exists()).toBe(true)

    await wrapper.setProps({ modelValue: false })
    resolveScan(sampleScan)
    await flushPromises()

    expect(wrapper.find('[data-freeup-file-row="true"]').exists()).toBe(false)
    wrapper.unmount()
  })
})
