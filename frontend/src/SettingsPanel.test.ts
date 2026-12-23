import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { i18n } from './i18n'
import SettingsPanel from './SettingsPanel.vue'
import settingsPanelSource from './SettingsPanel.vue?raw'

const { mockSetContextMenuEnabled, mockSetTimestampSource, mockSetTrashOnDelete } = vi.hoisted(() => ({
  mockSetContextMenuEnabled: vi.fn().mockResolvedValue(undefined),
  mockSetTimestampSource: vi.fn().mockResolvedValue(undefined),
  mockSetTrashOnDelete: vi.fn().mockResolvedValue(undefined),
}))

vi.mock('../bindings/app/core', () => ({
  ConfigManager: {
    GetSettings: vi.fn().mockResolvedValue({
      proxy: '',
      useQuota: false,
      saver: false,
      recursive: false,
      forceUpload: false,
      pairLivePhotos: false,
      skipIncompleteLivePhotos: true,
      updateExistingPhotosToLive: false,
      deleteFromHost: false,
      trashOnDelete: true,
      disableUnsupportedFilesFilter: false,
      setDateFromFilename: false,
      timestampSource: 'auto_metadata',
      excludePattern: '',
      uploadThreads: 4,
      minimizeToTray: false,
      launchOnStartup: false,
      launchOnStartupMinimized: false,
      notifyOnComplete: true,
      useLocalHashCache: true,
      uploadSpeedLimitKBps: 0,
      watchFoldersEnabled: false,
      watchedFolders: [],
      scheduleEnabled: false,
      scheduleStartHour: 1,
      scheduleEndHour: 7,
      pauseOnBattery: false,
      dryRun: false,
      locale: 'en',
    }),
    GetHashCacheCount: vi.fn().mockResolvedValue(0),
    IsTrayAvailable: vi.fn().mockResolvedValue(true),
    HasBattery: vi.fn().mockResolvedValue(false),
    IsContextMenuSupported: vi.fn().mockResolvedValue(true),
    GetContextMenuEnabled: vi.fn().mockResolvedValue(false),
    SetContextMenuEnabled: mockSetContextMenuEnabled,
    SetTimestampSource: mockSetTimestampSource,
    SetSetDateFromFilename: vi.fn().mockResolvedValue(undefined),
    SetDeleteFromHost: vi.fn().mockResolvedValue(undefined),
    SetTrashOnDelete: mockSetTrashOnDelete,
    GetAccounts: vi.fn().mockResolvedValue({ accounts: [], selected: '' }),
    GetCredentials: vi.fn().mockResolvedValue({ credentials: [], selected: '' }),
  },
}))

describe('SettingsPanel', () => {
  it('mounts and renders all settings sections without runtime errors', async () => {
    const wrapper = mount(SettingsPanel, {
      global: {
        plugins: [i18n],
        stubs: {
          Teleport: true,
        },
      },
    })

    await flushPromises()

    expect(wrapper.find('h1').text()).toBeTruthy()
    expect(wrapper.find('#section-appearance').exists()).toBe(true)
    expect(wrapper.find('#section-uploads').exists()).toBe(true)
    expect(wrapper.find('#section-performance').exists()).toBe(true)
    expect(wrapper.find('#section-background').exists()).toBe(true)
    expect(wrapper.find('#section-diagnostics').exists()).toBe(true)
    expect(wrapper.find('#section-danger').exists()).toBe(true)
    expect(wrapper.find('#exclude-pattern-input').exists()).toBe(true)
    expect(wrapper.find('[data-testid="settings-inspect-cache-btn"]').exists()).toBe(true)
    expect(wrapper.find('#timestamp-source-select').exists()).toBe(true)
    expect(wrapper.find('[data-testid="settings-run-diagnostics-btn"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('\\.tmp$|@eaDir')
    // Desktop PC (HasBattery = false) hides Pause on Battery Power
    expect(wrapper.find('#battery-pause-switch').exists()).toBe(false)
    // Context menu toggle renders when supported and persists on toggle
    const ctxSwitch = wrapper.find('#context-menu-switch')
    expect(ctxSwitch.exists()).toBe(true)
    await ctxSwitch.trigger('click')
    await flushPromises()
    expect(mockSetContextMenuEnabled).toHaveBeenCalledWith(true)

    // Replay Setup Wizard button emits replayOnboarding
    await wrapper.find('[data-testid="settings-replay-onboarding-btn"]').trigger('click')
    expect(wrapper.emitted('replayOnboarding')).toHaveLength(1)

    // Verify M3E primitives and container breakpoint fix for 1280x800
    expect(wrapper.find('md-shape[name="12-sided-cookie"]').exists()).toBe(true)
    expect(settingsPanelSource).toContain('@container (min-width: 620px)')
    expect(settingsPanelSource).not.toContain('m3-shape-scallop')
    expect(settingsPanelSource).not.toContain('shadow-sm')
    expect(settingsPanelSource).not.toContain('shadow-xs')

    // Proxy subtitle must not mention SOCKS5
    expect(wrapper.text()).not.toContain('SOCKS5')
    expect(wrapper.text()).toContain('HTTP or HTTPS')

    // Nested Trash / Recycle Bin toggle is hidden while deleteFromHost is false
    expect(wrapper.find('#trash-on-delete-switch').exists()).toBe(false)

    // Turning on deleteFromHost opens confirmation dialog showing Trash copy (default true)
    await wrapper.find('#delete-host-switch').trigger('click')
    await flushPromises()
    const trashDialog = wrapper.find('[role="alertdialog"]')
    expect(trashDialog.exists()).toBe(true)
    expect(trashDialog.text()).toMatch(/Trash/i)
    expect(trashDialog.text()).toMatch(/already in Google Photos/i)

    // Confirm enabling deleteFromHost -> nested trashOnDelete switch appears and defaults to checked
    const enableBtn = trashDialog.findAll('button').find((b) => b.text().includes('Enable deletion'))
    expect(enableBtn).toBeTruthy()
    await enableBtn!.trigger('click')
    await flushPromises()

    const trashSwitch = wrapper.find('#trash-on-delete-switch')
    expect(trashSwitch.exists()).toBe(true)
    await trashSwitch.trigger('click')
    await flushPromises()
    expect(mockSetTrashOnDelete).toHaveBeenCalledWith(false)

    // Toggle deleteFromHost off then back on -> confirmation dialog shows permanent deletion copy
    await wrapper.find('#delete-host-switch').trigger('click')
    await flushPromises()
    await wrapper.find('#delete-host-switch').trigger('click')
    await flushPromises()
    const permDialog = wrapper.find('[role="alertdialog"]')
    expect(permDialog.exists()).toBe(true)
    expect(permDialog.text()).toMatch(/permanently deleted/i)

    wrapper.unmount()
  })
})
