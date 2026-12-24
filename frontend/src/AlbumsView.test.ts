import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { i18n } from './i18n'
import AlbumsView from './AlbumsView.vue'
import type { AlbumSyncProgress, TrackedAlbum } from './types/albums'

const eventHandlers: Record<string, Array<(ev: { data: unknown }) => void>> = {}

const {
  mockGetAccounts,
  mockGetTrackedAlbums,
  mockGetWatchedFolderConfigs,
  mockAddTrackedAlbum,
  mockSetAlbumNickname,
  mockRemoveTrackedAlbum,
  mockRelinkAlbum,
  mockSyncFolderToAlbum,
  mockCancelAlbumSync,
  mockPickUploadFolder,
} = vi.hoisted(() => ({
  mockGetAccounts: vi.fn(),
  mockGetTrackedAlbums: vi.fn(),
  mockGetWatchedFolderConfigs: vi.fn(),
  mockAddTrackedAlbum: vi.fn(),
  mockSetAlbumNickname: vi.fn(),
  mockRemoveTrackedAlbum: vi.fn(),
  mockRelinkAlbum: vi.fn(),
  mockSyncFolderToAlbum: vi.fn(),
  mockCancelAlbumSync: vi.fn(),
  mockPickUploadFolder: vi.fn(),
}))

vi.mock('../bindings/app/core', () => ({
  ConfigManager: {
    GetAccounts: mockGetAccounts,
    GetTrackedAlbums: mockGetTrackedAlbums,
    GetWatchedFolderConfigs: mockGetWatchedFolderConfigs,
    AddTrackedAlbum: mockAddTrackedAlbum,
    SetAlbumNickname: mockSetAlbumNickname,
    RemoveTrackedAlbum: mockRemoveTrackedAlbum,
    RelinkAlbum: mockRelinkAlbum,
    SyncFolderToAlbum: mockSyncFolderToAlbum,
    CancelAlbumSync: mockCancelAlbumSync,
    PickUploadFolder: mockPickUploadFolder,
  },
}))

vi.mock('@wailsio/runtime', () => ({
  Browser: { OpenURL: vi.fn() },
  Events: {
    On: vi.fn((name: string, cb: (ev: { data: unknown }) => void) => {
      if (!eventHandlers[name]) eventHandlers[name] = []
      eventHandlers[name].push(cb)
      return () => {
        eventHandlers[name] = (eventHandlers[name] || []).filter((fn) => fn !== cb)
      }
    }),
    Emit: vi.fn(),
  },
}))

function emitEvent(name: string, data: unknown) {
  for (const cb of eventHandlers[name] || []) {
    cb({ data })
  }
}

const sampleAlbums: TrackedAlbum[] = [
  {
    accountEmail: 'clara.oswald@gmail.com',
    name: 'Family Vacation 2026',
    albumKey: 'AF1QipFamilyVacation2026Key123456',
    createdAt: 1700000000,
    lastUsedAt: Math.floor(Date.now() / 1000) - 300,
    missingOnRemote: false,
  },
  {
    accountEmail: 'clara.oswald@gmail.com',
    name: 'Old Screenshots',
    albumKey: 'AF1QipOldScreenshots404Key999999',
    createdAt: 1700000000,
    lastUsedAt: Math.floor(Date.now() / 1000) - 7200,
    missingOnRemote: true,
  },
  {
    accountEmail: 'second@example.com',
    name: 'Japan Trip',
    albumKey: 'AF1QipJapanTripKey777777',
    createdAt: 1700000000,
    lastUsedAt: Math.floor(Date.now() / 1000) - 86400,
    missingOnRemote: false,
  },
]

describe('AlbumsView', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    for (const k of Object.keys(eventHandlers)) {
      delete eventHandlers[k]
    }
    mockGetAccounts.mockResolvedValue({
      accounts: [
        { email: 'clara.oswald@gmail.com', needsTokenBinding: false },
        { email: 'second@example.com', needsTokenBinding: false },
      ],
      selected: 'clara.oswald@gmail.com',
    })
    mockGetTrackedAlbums.mockResolvedValue(sampleAlbums)
    mockGetWatchedFolderConfigs.mockResolvedValue([
      {
        path: '/home/rei/Pictures/Vacation',
        accountEmail: 'clara.oswald@gmail.com',
        enabled: true,
        includeSubfolders: true,
        albumMode: 'custom',
        albumNameOrKey: 'AF1QipFamilyVacation2026Key123456',
      },
    ])
    mockAddTrackedAlbum.mockResolvedValue({
      accountEmail: 'clara.oswald@gmail.com',
      name: 'New Album',
      albumKey: 'AF1QipNewAlbumKey999',
      createdAt: 1700000000,
      lastUsedAt: 1700000000,
      missingOnRemote: false,
    })
    mockSetAlbumNickname.mockResolvedValue(undefined)
    mockRemoveTrackedAlbum.mockResolvedValue(true)
    mockRelinkAlbum.mockResolvedValue({
      accountEmail: 'clara.oswald@gmail.com',
      name: 'Restored Screenshots',
      albumKey: 'AF1QipRestoredKey111',
      createdAt: 1700000000,
      lastUsedAt: 1700000000,
      missingOnRemote: false,
    })
    mockSyncFolderToAlbum.mockResolvedValue({
      folderPath: '/home/rei/Pictures/Vacation',
      albumName: 'Family Vacation 2026',
      resolvedAlbumKey: 'AF1QipFamilyVacation2026Key123456',
      totalScanned: 12,
      matchedCached: 8,
      unmatchedNotUploaded: 4,
      attachedCount: 8,
      cancelled: false,
      missingOnRemote: false,
    })
    mockCancelAlbumSync.mockResolvedValue(undefined)
    mockPickUploadFolder.mockResolvedValue('/home/rei/Pictures/Picked')
  })

  it('renders tracked albums, 404 warning banner, and filters by account via M3Chip', async () => {
    const wrapper = mount(AlbumsView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    expect(wrapper.text()).toContain('Family Vacation 2026')
    expect(wrapper.text()).toContain('Old Screenshots')
    expect(wrapper.text()).toContain('Japan Trip')
    expect(wrapper.text()).toContain('Vacation')
    expect(wrapper.find('[data-missing-album-banner="true"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('Missing on Google Photos')

    // Filter to second@example.com using M3Chip variant="filter"
    const filterChip = wrapper.findAll('md-chip').find((c) => c.text().trim() === 'second@example.com')
    expect(filterChip).toBeTruthy()
    expect(filterChip!.attributes('variant')).toBe('filter')
    await filterChip!.trigger('click')
    await flushPromises()

    expect(wrapper.text()).toContain('Japan Trip')
    expect(wrapper.text()).not.toContain('Family Vacation 2026')
    expect(wrapper.find('[data-missing-album-banner="true"]').exists()).toBe(false)

    // Switch back to All accounts
    const allChip = wrapper.findAll('md-chip').find((c) => c.text().trim() === 'All accounts')
    expect(allChip).toBeTruthy()
    await allChip!.trigger('click')
    await flushPromises()

    expect(wrapper.text()).toContain('Family Vacation 2026')
    expect(wrapper.find('[data-missing-album-banner="true"]').exists()).toBe(true)

    wrapper.unmount()
  })

  it('supports relinking a 404 missing album and editing a nickname via M3SplitButton', async () => {
    const wrapper = mount(AlbumsView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    const rows = wrapper.findAll('[data-tracked-album-row="true"]')
    expect(rows.length).toBe(3)

    // Relink the 2nd row (Old Screenshots, missingOnRemote: true) via M3SplitButton primary action
    const relinkLeadBtn = rows[1].find('.m3e-split-button__lead')
    expect(relinkLeadBtn.exists()).toBe(true)
    expect(relinkLeadBtn.text()).toContain('Relink')
    await relinkLeadBtn.trigger('click')
    await flushPromises()

    await wrapper.find('#relink-album-key-input').setValue('https://photos.google.com/album/AF1QipRestoredKey111')
    await wrapper.find('#relink-album-nickname-input').setValue('Restored Screenshots')
    const saveRelinkBtn = wrapper.findAll('button').find((b) => b.text().includes('Relink album'))
    expect(saveRelinkBtn).toBeTruthy()
    await saveRelinkBtn!.trigger('click')
    await flushPromises()

    expect(mockRelinkAlbum).toHaveBeenCalledWith(
      'clara.oswald@gmail.com',
      'AF1QipOldScreenshots404Key999999',
      'https://photos.google.com/album/AF1QipRestoredKey111',
      'Restored Screenshots',
    )

    // Re-query rows after loadData() re-render and edit nickname on healthy 1st row via M3SplitButton menu
    const updatedRows = wrapper.findAll('[data-tracked-album-row="true"]')
    const trailToggle = updatedRows[0].find('.m3e-split-button__trail')
    expect(trailToggle.exists()).toBe(true)
    await trailToggle.trigger('click')
    await flushPromises()

    const editMenuItem = updatedRows[0]
      .findAll('[role="menuitem"]')
      .find((item) => item.text().includes('Edit nickname'))
    expect(editMenuItem).toBeTruthy()
    await editMenuItem!.trigger('click')
    await flushPromises()

    await wrapper.find('#edit-album-nickname-input').setValue('Summer 2026')
    const saveNickBtn = wrapper.findAll('button').find((b) => b.text().includes('Save'))
    expect(saveNickBtn).toBeTruthy()
    await saveNickBtn!.trigger('click')
    await flushPromises()

    expect(mockSetAlbumNickname).toHaveBeenCalledWith(
      'clara.oswald@gmail.com',
      'AF1QipFamilyVacation2026Key123456',
      'Summer 2026',
    )

    wrapper.unmount()
  })

  it('renders simplified Add Album modal without Browse Google Photos or tab switcher and adds via link/key + nickname', async () => {
    const wrapper = mount(AlbumsView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    expect(wrapper.text()).not.toContain('Browse Google Photos')

    const fab = wrapper.find('md-fab')
    expect(fab.exists()).toBe(true)
    await fab.trigger('click')
    await flushPromises()

    expect(wrapper.find('#add-album-modal-title').text()).toBe('Add Album')
    expect(wrapper.text()).not.toContain('Browse Google Photos')
    expect(wrapper.text()).not.toContain('Paste link or key')
    expect(wrapper.find('md-search-bar').exists()).toBe(false)
    expect(wrapper.find('#add-album-key-input').exists()).toBe(true)
    expect(wrapper.find('#add-album-nickname-input').exists()).toBe(true)

    // Close modal via M3IconButton and reopen
    const closeIconBtn = wrapper.find('md-icon-button[icon="close"]')
    expect(closeIconBtn.exists()).toBe(true)
    await closeIconBtn.trigger('click')
    await flushPromises()
    expect(wrapper.find('#add-album-key-input').exists()).toBe(false)

    await fab.trigger('click')
    await flushPromises()

    await wrapper.find('#add-album-key-input').setValue('https://photos.google.com/album/AF1QipNewAlbumKey999')
    await wrapper.find('#add-album-nickname-input').setValue('My New Album')
    const saveBtn = wrapper.findAll('button').find((b) => b.text().trim() === 'Add album')
    expect(saveBtn).toBeTruthy()
    await saveBtn!.trigger('click')
    await flushPromises()

    expect(mockAddTrackedAlbum).toHaveBeenCalledWith(
      'clara.oswald@gmail.com',
      'https://photos.google.com/album/AF1QipNewAlbumKey999',
      'My New Album',
    )

    wrapper.unmount()
  })

  it('triggers Sync Existing Photos via M3SplitButton and renders live progress + cancel', async () => {
    let resolveSync!: (v: unknown) => void
    mockSyncFolderToAlbum.mockImplementationOnce(
      () =>
        new Promise((res) => {
          resolveSync = res
        }),
    )

    const wrapper = mount(AlbumsView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    const rows = wrapper.findAll('[data-tracked-album-row="true"]')
    const syncLeadBtn = rows[0].find('.m3e-split-button__lead')
    expect(syncLeadBtn.exists()).toBe(true)
    expect(syncLeadBtn.text()).toContain('Sync existing')
    await syncLeadBtn.trigger('click')
    await flushPromises()

    // Quick-pick watched folder chip should be rendered as M3Chip filter
    const folderChip = wrapper.findAll('md-chip').find((c) => c.text().includes('Vacation'))
    expect(folderChip).toBeTruthy()
    expect(folderChip!.attributes('variant')).toBe('filter')

    const startSyncBtn = wrapper.findAll('button').find((b) => b.text().includes('Start sync'))
    expect(startSyncBtn).toBeTruthy()
    await startSyncBtn!.trigger('click')
    await flushPromises()

    expect(mockSyncFolderToAlbum).toHaveBeenCalledWith(
      '/home/rei/Pictures/Vacation',
      'AF1QipFamilyVacation2026Key123456',
      'clara.oswald@gmail.com',
      true,
    )

    const progressPayload: AlbumSyncProgress = {
      folderPath: '/home/rei/Pictures/Vacation',
      albumName: 'Family Vacation 2026',
      phase: 'attaching',
      scannedFiles: 12,
      totalFiles: 12,
      matchedCached: 8,
      attachedCount: 5,
      currentFile: 'IMG_005.JPG',
    }
    emitEvent('album-sync:progress', progressPayload)
    await flushPromises()

    const progressCard = wrapper.find('[data-album-sync-progress="true"]')
    expect(progressCard.exists()).toBe(true)
    expect(progressCard.text()).toContain('12 / 12')

    const cancelBtn = progressCard.findAll('button').find((b) => b.text().includes('Cancel'))
    expect(cancelBtn).toBeTruthy()
    await cancelBtn!.trigger('click')
    expect(mockCancelAlbumSync).toHaveBeenCalledTimes(1)

    resolveSync({
      folderPath: '/home/rei/Pictures/Vacation',
      albumName: 'Family Vacation 2026',
      resolvedAlbumKey: 'AF1QipFamilyVacation2026Key123456',
      totalScanned: 12,
      matchedCached: 8,
      unmatchedNotUploaded: 4,
      attachedCount: 8,
      cancelled: false,
      missingOnRemote: false,
    })
    await flushPromises()

    wrapper.unmount()
  })

  it('opens Add Album modal from Extended M3Fab and removes album via M3SplitButton menu', async () => {
    const wrapper = mount(AlbumsView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    const fab = wrapper.find('md-fab')
    expect(fab.exists()).toBe(true)
    expect(fab.attributes('variant')).toBe('extended')
    expect(fab.attributes('color')).toBe('primary-container')
    await fab.trigger('click')
    await flushPromises()

    expect(wrapper.find('#add-album-key-input').exists()).toBe(true)
    await wrapper.find('#add-album-key-input').setValue('AF1QipNewAlbumKey999')
    const saveBtn = wrapper.findAll('button').find((b) => b.text().trim() === 'Add album')
    expect(saveBtn).toBeTruthy()
    await saveBtn!.trigger('click')
    await flushPromises()

    expect(mockAddTrackedAlbum).toHaveBeenCalledWith(
      'clara.oswald@gmail.com',
      'AF1QipNewAlbumKey999',
      undefined,
    )

    // Remove first row via M3SplitButton trailing menu
    const rows = wrapper.findAll('[data-tracked-album-row="true"]')
    await rows[0].find('.m3e-split-button__trail').trigger('click')
    await flushPromises()

    const removeMenuItem = rows[0]
      .findAll('[role="menuitem"]')
      .find((item) => item.text().includes('Remove'))
    expect(removeMenuItem).toBeTruthy()
    await removeMenuItem!.trigger('click')
    await flushPromises()

    const confirmRemoveBtn = wrapper.find('[role="alertdialog"]').findAll('button').find((b) => b.text().trim() === 'Remove')
    expect(confirmRemoveBtn).toBeTruthy()
    await confirmRemoveBtn!.trigger('click')
    await flushPromises()

    expect(mockRemoveTrackedAlbum).toHaveBeenCalledWith(
      'clara.oswald@gmail.com',
      'AF1QipFamilyVacation2026Key123456',
    )

    wrapper.unmount()
  })

  it('does not pre-select another account watched folder when opening sync modal for a shared album key', async () => {
    const sharedKey = 'AF1QipSharedAlbumKey123456789'
    mockGetTrackedAlbums.mockResolvedValue([
      {
        accountEmail: 'second@example.com',
        name: 'Shared Trip',
        albumKey: sharedKey,
        createdAt: 1700000000,
        lastUsedAt: 1700000000,
        missingOnRemote: false,
      },
    ])
    mockGetWatchedFolderConfigs.mockResolvedValue([
      {
        path: '/home/rei/Pictures/AccountAFolder',
        accountEmail: 'clara.oswald@gmail.com',
        enabled: true,
        includeSubfolders: true,
        albumMode: 'custom',
        albumNameOrKey: sharedKey,
      },
    ])

    const wrapper = mount(AlbumsView, {
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })
    await flushPromises()

    const syncBtn = wrapper.findAll('button').find((b) => b.text().includes('Sync existing'))
    expect(syncBtn).toBeTruthy()
    await syncBtn!.trigger('click')
    await flushPromises()

    const dialog = wrapper.find('[role="dialog"]')
    expect(dialog.exists()).toBe(true)
    expect(dialog.text()).toContain('No folder selected yet')
    const startSyncBtn = dialog.findAll('button').find((b) => b.text().includes('Start sync'))
    expect(startSyncBtn?.attributes('disabled')).toBeDefined()

    wrapper.unmount()
  })
})
