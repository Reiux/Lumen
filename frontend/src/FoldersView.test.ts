import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { i18n } from './i18n'
import FoldersView from './FoldersView.vue'
import { WatchedFolderConfig } from '../bindings/app/core/models'

const {
  mockGetSettings,
  mockGetAccounts,
  mockGetWatchedFolderConfigs,
  mockGetTrackedAlbums,
  mockGetInotifyError,
  mockGetAlbumNicknames,
  mockGetRecentAlbums,
  mockUpdateWatchedFolderConfig,
  mockPickWatchedFolder,
  mockCountFolderBacklog,
  mockAddWatchedFolderWithAccount,
  mockStartWatchedFolderUpload,
} = vi.hoisted(() => ({
  mockGetSettings: vi.fn(),
  mockGetAccounts: vi.fn(),
  mockGetWatchedFolderConfigs: vi.fn(),
  mockGetTrackedAlbums: vi.fn(),
  mockGetInotifyError: vi.fn(),
  mockGetAlbumNicknames: vi.fn(),
  mockGetRecentAlbums: vi.fn(),
  mockUpdateWatchedFolderConfig: vi.fn(),
  mockPickWatchedFolder: vi.fn(),
  mockCountFolderBacklog: vi.fn(),
  mockAddWatchedFolderWithAccount: vi.fn(),
  mockStartWatchedFolderUpload: vi.fn(),
}))

vi.mock('../bindings/app/core', () => ({
  ConfigManager: {
    GetSettings: mockGetSettings,
    GetAccounts: mockGetAccounts,
    GetWatchedFolderConfigs: mockGetWatchedFolderConfigs,
    GetTrackedAlbums: mockGetTrackedAlbums,
    GetInotifyError: mockGetInotifyError,
    GetAlbumNicknames: mockGetAlbumNicknames,
    GetRecentAlbums: mockGetRecentAlbums,
    UpdateWatchedFolderConfig: mockUpdateWatchedFolderConfig,
    PickWatchedFolder: mockPickWatchedFolder,
    CountFolderBacklog: mockCountFolderBacklog,
    AddWatchedFolderWithAccount: mockAddWatchedFolderWithAccount,
    StartWatchedFolderUpload: mockStartWatchedFolderUpload,
  },
}))

vi.mock('@wailsio/runtime', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@wailsio/runtime')>()
  return {
    ...actual,
    Events: {
      On: vi.fn(() => () => {}),
      Emit: vi.fn(),
    },
  }
})

function baseFolderConfig(overrides: Partial<WatchedFolderConfig> = {}) {
  return new WatchedFolderConfig({
    path: '/home/rei/Pictures/Camera',
    accountEmail: 'clara.oswald@gmail.com',
    enabled: true,
    includeSubfolders: false,
    albumMode: 'none',
    albumNameOrKey: '',
    mediaFilter: 'all',
    excludePatterns: [],
    includeExtensions: [],
    minFileSizeBytes: null,
    maxFileSizeBytes: null,
    deleteAfterBackup: false,
    ...overrides,
  })
}

describe('FoldersView rules and backlog upload', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mockGetSettings.mockResolvedValue({
      watchFoldersEnabled: true,
      pairLivePhotos: true,
    })
    mockGetAccounts.mockResolvedValue({
      accounts: [{ email: 'clara.oswald@gmail.com', needsTokenBinding: false }],
      selected: 'clara.oswald@gmail.com',
    })
    mockGetWatchedFolderConfigs.mockResolvedValue([baseFolderConfig()])
    mockGetTrackedAlbums.mockResolvedValue([])
    mockGetInotifyError.mockResolvedValue('')
    mockGetAlbumNicknames.mockResolvedValue({})
    mockGetRecentAlbums.mockResolvedValue([])
    mockUpdateWatchedFolderConfig.mockResolvedValue(undefined)
    mockAddWatchedFolderWithAccount.mockResolvedValue(undefined)
    mockStartWatchedFolderUpload.mockResolvedValue(undefined)
  })

  it('normalizes includeExtensions on save and rejects invalid or oversized entries', async () => {
    const wrapper = mount(FoldersView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    const input = wrapper.find('input[id^="include-extensions-"]')
    expect(input.exists()).toBe(true)

    // Invalid entry blocks save and shows inline error (setValue dispatches change in jsdom)
    await input.setValue('..jpg, ok')
    await flushPromises()
    expect(mockUpdateWatchedFolderConfig).not.toHaveBeenCalled()
    expect(wrapper.text()).toMatch(/ASCII letters or numbers/i)

    // Valid mixed-case/dot/duplicate entries normalize cleanly
    await input.setValue(' .JPG , mp4, jpg , .HeIc ')
    await flushPromises()
    expect(mockUpdateWatchedFolderConfig).toHaveBeenCalledTimes(1)
    const saved = mockUpdateWatchedFolderConfig.mock.calls[0][0] as WatchedFolderConfig
    expect(saved.includeExtensions).toEqual(['jpg', 'mp4', 'heic'])

    // >32 unique entries rejected
    const tooMany = Array.from({ length: 33 }, (_, i) => `e${i}`).join(', ')
    mockUpdateWatchedFolderConfig.mockClear()
    await input.setValue(tooMany)
    await flushPromises()
    expect(mockUpdateWatchedFolderConfig).not.toHaveBeenCalled()
    expect(wrapper.text()).toContain('32')

    wrapper.unmount()
  })

  it('shows non-blocking Live Photo mismatch warning only when pairLivePhotos is enabled', async () => {
    const wrapper = mount(FoldersView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    const input = wrapper.find('input[id^="include-extensions-"]')

    // heic without mov -> warning shown, saving still allowed
    await input.setValue('heic')
    await flushPromises()
    expect(wrapper.find('[data-testid="live-photo-ext-warning"]').exists()).toBe(true)
    expect(mockUpdateWatchedFolderConfig).toHaveBeenCalledTimes(1)

    // mov without photo extension -> warning shown
    await input.setValue('mov')
    await flushPromises()
    expect(wrapper.find('[data-testid="live-photo-ext-warning"]').exists()).toBe(true)

    // heic + mov -> warning hidden
    await input.setValue('heic, mov')
    await flushPromises()
    expect(wrapper.find('[data-testid="live-photo-ext-warning"]').exists()).toBe(false)

    wrapper.unmount()

    // pairLivePhotos = false -> warning never shown even for heic only
    mockGetSettings.mockResolvedValueOnce({
      watchFoldersEnabled: true,
      pairLivePhotos: false,
    })
    const wrapperOff = mount(FoldersView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()
    const inputOff = wrapperOff.find('input[id^="include-extensions-"]')
    await inputOff.setValue('heic')
    await flushPromises()
    expect(wrapperOff.find('[data-testid="live-photo-ext-warning"]').exists()).toBe(false)
    wrapperOff.unmount()
  })

  it('uses StartWatchedFolderUpload instead of emitting uploadFolder on confirmBacklog(true)', async () => {
    mockPickWatchedFolder.mockResolvedValue('/home/rei/Pictures/NewBacklog')
    mockCountFolderBacklog.mockResolvedValue(42)

    const wrapper = mount(FoldersView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    const addBtn = wrapper.find('md-fab')
    expect(addBtn.exists()).toBe(true)
    await addBtn.trigger('click')
    await flushPromises()

    const confirmBtn = wrapper.findAll('button').find((b) => b.text().includes('Back Up & Watch'))
    expect(confirmBtn).toBeTruthy()
    await confirmBtn!.trigger('click')
    await flushPromises()

    expect(mockAddWatchedFolderWithAccount).toHaveBeenCalledWith(
      '/home/rei/Pictures/NewBacklog',
      'clara.oswald@gmail.com',
    )
    expect(mockStartWatchedFolderUpload).toHaveBeenCalledWith('/home/rei/Pictures/NewBacklog')
    expect(wrapper.emitted('uploadFolder')).toBeUndefined()

    wrapper.unmount()
  })
})
