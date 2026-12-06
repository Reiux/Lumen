import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { i18n } from '../i18n'
import WhatsNewModal from './WhatsNewModal.vue'

const { mockGetReleaseNotes } = vi.hoisted(() => ({
  mockGetReleaseNotes: vi.fn(),
}))

vi.mock('../../bindings/app/core', () => ({
  ConfigManager: {
    GetReleaseNotes: mockGetReleaseNotes,
  },
}))

vi.mock('@wailsio/runtime', () => ({
  Browser: { OpenURL: vi.fn().mockResolvedValue(undefined) },
}))

describe('WhatsNewModal', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  it('renders fetched release notes via M3Markdown and dismisses on Got it', async () => {
    mockGetReleaseNotes.mockResolvedValueOnce('### Release 2.2.0\n- Added **Albums Manager**')

    const wrapper = mount(WhatsNewModal, {
      props: {
        modelValue: true,
        version: '2.2.0',
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(mockGetReleaseNotes).toHaveBeenCalledWith('v2.2.0')
    expect(wrapper.text()).toContain('v2.2.0')
    expect(wrapper.text()).toContain('Albums Manager')

    const gotItBtn = wrapper.findAll('button').find((b) => b.text().trim() === 'Got it')
    expect(gotItBtn).toBeTruthy()
    await gotItBtn!.trigger('click')

    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])
    wrapper.unmount()
  })

  it('renders built-in fallback highlights when release notes are empty or offline', async () => {
    mockGetReleaseNotes.mockRejectedValueOnce(new Error('Network offline'))

    const wrapper = mount(WhatsNewModal, {
      props: {
        modelValue: true,
        version: '2.2.0',
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    const text = wrapper.text()
    expect(text).toContain('Highlights in v2.2.0')
    expect(text).toContain('Material 3 Expressive Redesign')
    expect(text).toContain('Guided First-Run Onboarding')
    expect(text).toContain('Persistent Backup Activity History')
    expect(text).toContain('Tracked Albums & Existing-Photo Sync')
    expect(text).toContain('Free Up Space')
    expect(text).not.toContain('import from Google Photos')
    wrapper.unmount()
  })
})
