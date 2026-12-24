import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { i18n } from '../i18n'
import UpdateAvailableModal from './UpdateAvailableModal.vue'
import { UpdateInfo } from '../../bindings/app/core/models'
import type { UpdateDownloadProgress } from '../types/updater'

const eventHandlers: Record<string, Array<(ev: { data: unknown }) => void>> = {}

const {
  mockGetUpdateReleaseInfo,
  mockGetReleaseNotes,
  mockDownloadUpdate,
  mockCancelUpdateDownload,
  mockInstallDownloadedUpdate,
} = vi.hoisted(() => ({
  mockGetUpdateReleaseInfo: vi.fn(),
  mockGetReleaseNotes: vi.fn(),
  mockDownloadUpdate: vi.fn(),
  mockCancelUpdateDownload: vi.fn(),
  mockInstallDownloadedUpdate: vi.fn(),
}))

vi.mock('../../bindings/app/core', () => ({
  ConfigManager: {
    GetUpdateReleaseInfo: mockGetUpdateReleaseInfo,
    GetReleaseNotes: mockGetReleaseNotes,
    DownloadUpdate: mockDownloadUpdate,
    CancelUpdateDownload: mockCancelUpdateDownload,
    InstallDownloadedUpdate: mockInstallDownloadedUpdate,
  },
}))

vi.mock('@wailsio/runtime', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@wailsio/runtime')>()
  return {
    ...actual,
    Browser: { OpenURL: vi.fn().mockResolvedValue(undefined) },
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
  }
})

function emitEvent(name: string, data: unknown) {
  for (const cb of eventHandlers[name] || []) {
    cb({ data })
  }
}

const sampleUpdateInfo = new UpdateInfo({
  currentVersion: '2.1.1',
  latestVersion: '2.2.0',
  hasUpdate: true,
  releaseUrl: 'https://github.com/Reiux/Lumen/releases/tag/v2.2.0',
  releaseNotes: '## Highlights\n- Verified updater',
  publishedAt: '2026-12-01T00:00:00Z',
})

describe('UpdateAvailableModal', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    for (const k of Object.keys(eventHandlers)) {
      delete eventHandlers[k]
    }
    mockGetUpdateReleaseInfo.mockResolvedValue({
      tag: 'v2.2.0',
      releaseNotes: '## Highlights\n- Verified updater',
      publishedAt: '2026-12-01T00:00:00Z',
      releaseUrl: 'https://github.com/Reiux/Lumen/releases/tag/v2.2.0',
      assetName: 'Lumen-2.2.0-x86_64.AppImage',
      assetSize: 19_293_798,
      checksumAvailable: true,
      sha256Preview: '8f4c1a9b02e7…3d6e10a4',
      unsupportedReason: null,
    })
    mockGetReleaseNotes.mockResolvedValue('## Highlights\n- Verified updater')
    mockCancelUpdateDownload.mockResolvedValue(undefined)
    mockInstallDownloadedUpdate.mockResolvedValue({
      action: 'restarting',
      shouldExit: true,
      message: 'Installing update...',
      targetPath: '/tmp/Lumen-2.2.0-x86_64.AppImage',
    })
  })

  it('renders idle state with checksum badge and Download & Install CTA, then transitions through downloading -> verified -> install', async () => {
    let resolveDownload!: (v: unknown) => void
    mockDownloadUpdate.mockImplementationOnce(
      () =>
        new Promise((res) => {
          resolveDownload = res
        }),
    )

    const wrapper = mount(UpdateAvailableModal, {
      props: {
        modelValue: true,
        updateInfo: sampleUpdateInfo,
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(wrapper.find('[data-updater-package-badge="true"]').exists()).toBe(true)
    const downloadBtn = wrapper.findAll('button').find((b) => b.text().includes('Download & Install'))
    expect(downloadBtn).toBeTruthy()

    await downloadBtn!.trigger('click')
    await flushPromises()

    const progressPayload: UpdateDownloadProgress = {
      tag: 'v2.2.0',
      assetName: 'Lumen-2.2.0-x86_64.AppImage',
      phase: 'downloading',
      downloadedBytes: 10_485_760,
      totalBytes: 19_293_798,
      percent: 54,
      message: null,
    }
    emitEvent('updater:progress', progressPayload)
    await flushPromises()

    const progressPanel = wrapper.find('[data-updater-progress="true"]')
    expect(progressPanel.exists()).toBe(true)
    expect(progressPanel.text()).toContain('54%')
    expect(progressPanel.find('md-progress-indicator').exists()).toBe(true)

    const cancelBtn = wrapper.findAll('button').find((b) => b.text().includes('Cancel'))
    expect(cancelBtn).toBeTruthy()
    await cancelBtn!.trigger('click')
    expect(mockCancelUpdateDownload).toHaveBeenCalledTimes(1)

    // Complete download and verify SHA-256 verified state
    resolveDownload({
      tag: 'v2.2.0',
      assetName: 'Lumen-2.2.0-x86_64.AppImage',
      sha256: '8f4c1a9b02e75c8899a1b2c3d4e5f60718293a4b5c6d7e8f901234563d6e10a4',
      bytesDownloaded: 19_293_798,
    })
    await flushPromises()

    const verifiedPanel = wrapper.find('[data-updater-verified="true"]')
    expect(verifiedPanel.exists()).toBe(true)
    expect(verifiedPanel.text()).toContain('SHA-256 Verified')

    const installBtn = wrapper.findAll('button').find((b) => b.text().includes('Install & Restart'))
    expect(installBtn).toBeTruthy()
    await installBtn!.trigger('click')
    await flushPromises()

    expect(mockInstallDownloadedUpdate).toHaveBeenCalledTimes(1)
    wrapper.unmount()
  })

  it('fails closed when checksumAvailable is false and hides Download & Install', async () => {
    mockGetUpdateReleaseInfo.mockResolvedValueOnce({
      tag: 'v2.2.0',
      releaseNotes: '## Release',
      publishedAt: '2026-12-01T00:00:00Z',
      releaseUrl: 'https://github.com/Reiux/Lumen/releases/tag/v2.2.0',
      assetName: 'Lumen-2.2.0-x86_64.AppImage',
      assetSize: 19_293_798,
      checksumAvailable: false,
      sha256Preview: null,
      unsupportedReason: 'No SHA-256 checksum published for this release.',
    })

    const wrapper = mount(UpdateAvailableModal, {
      props: {
        modelValue: true,
        updateInfo: sampleUpdateInfo,
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(wrapper.find('[data-updater-checksum-missing="true"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('No SHA-256 checksum published for this release.')
    expect(wrapper.findAll('button').some((b) => b.text().includes('Download & Install'))).toBe(false)
    expect(wrapper.findAll('button').some((b) => b.text().includes('Download on GitHub'))).toBe(true)

    wrapper.unmount()
  })

  it('shows error banner and manual GitHub fallback when DownloadUpdate fails', async () => {
    mockDownloadUpdate.mockRejectedValueOnce(new Error('SHA-256 mismatch detected'))

    const wrapper = mount(UpdateAvailableModal, {
      props: {
        modelValue: true,
        updateInfo: sampleUpdateInfo,
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    const downloadBtn = wrapper.findAll('button').find((b) => b.text().includes('Download & Install'))
    await downloadBtn!.trigger('click')
    await flushPromises()

    const errorPanel = wrapper.find('[data-updater-error="true"]')
    expect(errorPanel.exists()).toBe(true)
    expect(errorPanel.text()).toContain('SHA-256 mismatch detected')
    expect(wrapper.findAll('button').some((b) => b.text().includes('Download manually on GitHub'))).toBe(true)

    wrapper.unmount()
  })

  it('replaces Install & Restart with Done when InstallDownloadedUpdate succeeds with !shouldExit', async () => {
    mockDownloadUpdate.mockResolvedValueOnce({
      tag: 'v2.2.0',
      assetName: 'Lumen-2.2.0-x86_64.AppImage',
      sha256: '8f4c1a9b02e75c8899a1b2c3d4e5f60718293a4b5c6d7e8f901234563d6e10a4',
      bytesDownloaded: 19_293_798,
    })
    mockInstallDownloadedUpdate.mockResolvedValueOnce({
      action: 'revealed_in_folder',
      shouldExit: false,
      message: 'Update ready at /tmp/Lumen-2.2.0-x86_64.AppImage',
      targetPath: '/tmp/Lumen-2.2.0-x86_64.AppImage',
    })

    const wrapper = mount(UpdateAvailableModal, {
      props: {
        modelValue: true,
        updateInfo: sampleUpdateInfo,
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    const downloadBtn = wrapper.findAll('button').find((b) => b.text().includes('Download & Install'))
    await downloadBtn!.trigger('click')
    await flushPromises()

    const installBtn = wrapper.findAll('button').find((b) => b.text().includes('Install & Restart'))
    expect(installBtn).toBeTruthy()
    await installBtn!.trigger('click')
    await flushPromises()

    expect(mockInstallDownloadedUpdate).toHaveBeenCalledTimes(1)
    expect(wrapper.findAll('button').some((b) => b.text().includes('Install & Restart'))).toBe(false)

    const doneBtn = wrapper.findAll('button').find((b) => b.text().includes('Done'))
    expect(doneBtn).toBeTruthy()
    await doneBtn!.trigger('click')
    await flushPromises()

    expect(mockInstallDownloadedUpdate).toHaveBeenCalledTimes(1)
    expect(wrapper.emitted('update:modelValue')).toEqual([[false]])

    wrapper.unmount()
  })

  it('shows translated updater.notesLoadFailed when release notes fail with empty error', async () => {
    mockGetUpdateReleaseInfo.mockRejectedValueOnce(new Error(''))
    mockGetReleaseNotes.mockRejectedValueOnce(new Error(''))

    const wrapper = mount(UpdateAvailableModal, {
      props: {
        modelValue: true,
        updateInfo: new UpdateInfo({
          currentVersion: '2.1.1',
          latestVersion: '2.9.0',
          hasUpdate: true,
          releaseNotes: '',
        }),
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()
    expect(wrapper.text()).not.toContain('updater.notesLoadFailed')
    expect(wrapper.text()).toMatch(/failed to load release notes/i)

    wrapper.unmount()
  })
})
