import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import { i18n } from '../i18n'
import OnboardingWizard from './OnboardingWizard.vue'

function mountWizard(overrides: Partial<{
  modelValue: boolean
  accounts: string[]
  watchedFolders: string[]
  saver: boolean
  useQuota: boolean
  minimizeToTray: boolean
  notifyOnComplete: boolean
}> = {}) {
  return mount(OnboardingWizard, {
    props: {
      modelValue: true,
      accounts: [],
      watchedFolders: [],
      saver: false,
      useQuota: false,
      minimizeToTray: true,
      notifyOnComplete: true,
      ...overrides,
    },
    global: {
      plugins: [i18n],
      stubs: { Teleport: true },
    },
  })
}

describe('OnboardingWizard', () => {
  it('navigates all 4 steps with Next and Back and completes on Get Started', async () => {
    const wrapper = mountWizard()

    // Step 1
    expect(wrapper.find('[data-testid="onboarding-step-1"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="onboarding-unofficial-callout"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="onboarding-back-btn"]').exists()).toBe(false)
    expect((wrapper.find('[data-testid="onboarding-progress"] md-progress-indicator').element as unknown as { value: number }).value).toBe(25)
    expect(wrapper.find('md-shape').attributes('name')).toBe('very-sunny')

    // Step 1 -> 2
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    expect(wrapper.find('[data-testid="onboarding-step-2"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="onboarding-back-btn"]').exists()).toBe(true)
    expect((wrapper.find('[data-testid="onboarding-progress"] md-progress-indicator').element as unknown as { value: number }).value).toBe(50)
    expect(wrapper.find('md-shape').attributes('name')).toBe('6-sided-cookie')

    // Step 2 -> 3
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    expect(wrapper.find('[data-testid="onboarding-step-3"]').exists()).toBe(true)
    expect((wrapper.find('[data-testid="onboarding-progress"] md-progress-indicator').element as unknown as { value: number }).value).toBe(75)
    expect(wrapper.find('md-shape').attributes('name')).toBe('8-leaf-clover')

    // Step 3 -> 4
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    expect(wrapper.find('[data-testid="onboarding-step-4"]').exists()).toBe(true)
    expect((wrapper.find('[data-testid="onboarding-progress"] md-progress-indicator').element as unknown as { value: number }).value).toBe(100)
    expect(wrapper.find('[data-testid="onboarding-next-btn"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="onboarding-get-started-btn"]').exists()).toBe(true)

    // Back 4 -> 3
    await wrapper.find('[data-testid="onboarding-back-btn"]').trigger('click')
    expect(wrapper.find('[data-testid="onboarding-step-3"]').exists()).toBe(true)

    // Forward 3 -> 4 and Get Started
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-get-started-btn"]').trigger('click')

    expect(wrapper.emitted('complete')).toHaveLength(1)
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])

    wrapper.unmount()
  })

  it('emits complete and closes when clicking Skip', async () => {
    const wrapper = mountWizard()

    await wrapper.find('[data-testid="onboarding-skip-btn"]').trigger('click')

    expect(wrapper.emitted('complete')).toHaveLength(1)
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])

    wrapper.unmount()
  })

  it('emits openSignIn on Step 2 when signed out, supports Skip for now, and displays connected accounts', async () => {
    const wrapper = mountWizard({ accounts: [] })

    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    expect(wrapper.find('[data-testid="onboarding-sign-in-invite"]').exists()).toBe(true)

    await wrapper.find('[data-testid="onboarding-sign-in-btn"]').trigger('click')
    expect(wrapper.emitted('openSignIn')).toHaveLength(1)

    await wrapper.find('[data-testid="onboarding-skip-for-now-btn"]').trigger('click')
    expect(wrapper.find('[data-testid="onboarding-step-3"]').exists()).toBe(true)

    // Now test with signed-in account
    await wrapper.setProps({ accounts: ['rei@example.com'] })
    await wrapper.find('[data-testid="onboarding-back-btn"]').trigger('click')
    expect(wrapper.find('[data-testid="onboarding-accounts-connected"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('rei@example.com')

    wrapper.unmount()
  })

  it('emits pickFolder and renders watchedFolders on Step 3', async () => {
    const wrapper = mountWizard({ watchedFolders: [] })

    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    expect(wrapper.find('[data-testid="onboarding-folders-empty"]').exists()).toBe(true)

    await wrapper.find('[data-testid="onboarding-pick-folder-btn"]').trigger('click')
    expect(wrapper.emitted('pickFolder')).toHaveLength(1)

    await wrapper.setProps({ watchedFolders: ['/home/rei/Pictures/Camera', '/home/rei/Pictures/Trips'] })
    expect(wrapper.find('[data-testid="onboarding-folder-list"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('/home/rei/Pictures/Camera')
    expect(wrapper.text()).toContain('/home/rei/Pictures/Trips')

    wrapper.unmount()
  })

  it('emits updateQuality, updateMinimizeToTray, and updateNotifyOnComplete on Step 4', async () => {
    const wrapper = mountWizard({
      saver: false,
      useQuota: false,
      minimizeToTray: true,
      notifyOnComplete: false,
    })

    // Go to Step 4
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')

    // Quality selection
    await wrapper.find('[data-testid="onboarding-quality-saver"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-quality-quota"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-quality-original"]').trigger('click')

    expect(wrapper.emitted('updateQuality')).toEqual([['saver'], ['quota'], ['original']])

    // Tray & Notify switches
    await wrapper.find('[data-testid="onboarding-tray-switch"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-notify-switch"]').trigger('click')

    expect(wrapper.emitted('updateMinimizeToTray')).toEqual([[false]])
    expect(wrapper.emitted('updateNotifyOnComplete')).toEqual([[true]])

    wrapper.unmount()
  })

  it('displays accurate descriptions for Original, Storage Saver, and Original (Use Quota) on Step 4', async () => {
    const wrapper = mountWizard({
      saver: false,
      useQuota: false,
    })

    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')
    await wrapper.find('[data-testid="onboarding-next-btn"]').trigger('click')

    // Original (default device-profile upload, no quota)
    expect(wrapper.find('[data-testid="onboarding-quality-original"]').text()).toContain('Original')
    expect(wrapper.find('[data-testid="onboarding-quality-quota"]').text()).toContain('Original (Use Quota)')
    expect(wrapper.text()).toContain('Full resolution without using your Google storage quota')

    // Storage Saver
    await wrapper.setProps({ saver: true, useQuota: false })
    expect(wrapper.text()).toContain('Slightly compressed photos and videos to save storage space.')

    // Original (Use Quota)
    await wrapper.setProps({ saver: false, useQuota: true })
    expect(wrapper.text()).toContain('Full resolution, counting toward your Google storage quota.')

    wrapper.unmount()
  })
})
