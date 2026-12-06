import { describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { i18n } from './i18n'
import SettingsPanel from './SettingsPanel.vue'
import settingsPanelSource from './SettingsPanel.vue?raw'

const { mockSetContextMenuEnabled, mockSetTimestampSource } = vi.hoisted(() => ({
  mockSetContextMenuEnabled: vi.fn().mockResolvedValue(undefined),
  mockSetTimestampSource: vi.fn().mockResolvedValue(undefined),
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

    wrapper.unmount()
  })
})
