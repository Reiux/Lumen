import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'

const emitMock = vi.fn().mockResolvedValue(undefined)
const setResizableMock = vi.fn().mockResolvedValue(undefined)
const setMinSizeMock = vi.fn().mockResolvedValue(undefined)
const centerMock = vi.fn().mockResolvedValue(undefined)
const setTitleMock = vi.fn().mockResolvedValue(undefined)
const tauriInvokeMock = vi.fn().mockResolvedValue(false)

vi.mock('@wailsio/runtime', () => ({
  Events: {
    Emit: (...args: unknown[]) => emitMock(...args),
  },
  Window: {
    SetResizable: (...args: unknown[]) => setResizableMock(...args),
    SetMinSize: (...args: unknown[]) => setMinSizeMock(...args),
    Center: (...args: unknown[]) => centerMock(...args),
    SetTitle: (...args: unknown[]) => setTitleMock(...args),
  },
}))

vi.mock('../tauri-compat/wails-runtime', () => ({
  tauriInvoke: (...args: unknown[]) => tauriInvokeMock(...args),
  Events: {
    Emit: (...args: unknown[]) => emitMock(...args),
  },
  Window: {
    SetResizable: (...args: unknown[]) => setResizableMock(...args),
    SetMinSize: (...args: unknown[]) => setMinSizeMock(...args),
    Center: (...args: unknown[]) => centerMock(...args),
    SetTitle: (...args: unknown[]) => setTitleMock(...args),
  },
}))

import AppLaunchSplash from './AppLaunchSplash.vue'
import LumenLogo from './LumenLogo.vue'

describe('AppLaunchSplash', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    emitMock.mockClear()
    setResizableMock.mockClear()
    setMinSizeMock.mockClear()
    centerMock.mockClear()
    setTitleMock.mockClear()
    tauriInvokeMock.mockReset()
    tauriInvokeMock.mockResolvedValue(false)
    delete (window as unknown as { __LUMEN_LAUNCHED__?: boolean }).__LUMEN_LAUNCHED__

    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
      return window.setTimeout(() => cb(performance.now()), 16)
    })
  })

  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  it('reveals window via app:ready before starting the logo 360 spin animation and preserves Rust window title', async () => {
    const wrapper = mount(AppLaunchSplash, {
      props: { ready: false },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    // Immediately after mount, neither app:ready nor the spin should have fired yet
    expect(wrapper.findComponent(LumenLogo).props('animated')).toBe(false)

    // Resolve is_started_minimized check and advance past Window IPC + initial double-rAF so app:ready is emitted
    await flushPromises()
    await vi.advanceTimersByTimeAsync(40)
    await flushPromises()
    expect(tauriInvokeMock).toHaveBeenCalledWith('is_started_minimized')
    expect(emitMock).toHaveBeenCalledWith('app:ready')
    expect(setTitleMock).not.toHaveBeenCalled()

    // During the post-show macOS compositor settle window, spin has not started yet
    expect(wrapper.findComponent(LumenLogo).props('animated')).toBe(false)

    // Advance past the 80ms settle + frames -> spin begins while window is visible
    await vi.advanceTimersByTimeAsync(150)
    await flushPromises()
    expect(wrapper.findComponent(LumenLogo).props('animated')).toBe(true)
    expect(setMinSizeMock).toHaveBeenCalledWith(480, 440)

    wrapper.unmount()
  })

  it('completes splash sequence after the 1200ms + 500ms timing when app becomes ready immediately', async () => {
    const wrapper = mount(AppLaunchSplash, {
      props: { ready: true },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    await flushPromises()
    // Should not finish early at 1200ms total (window prep ~150ms + 1200ms minDuration + 500ms handoffDuration = ~1850ms total)
    await vi.advanceTimersByTimeAsync(1200)
    await flushPromises()
    expect(wrapper.emitted('finish')).toBeFalsy()

    // Advance remaining time so full 1200ms + 500ms sequence completes (~1950ms total with prep)
    await vi.advanceTimersByTimeAsync(750)
    await flushPromises()
    expect(wrapper.emitted('finish')).toBeTruthy()

    wrapper.unmount()
  })

  it('immediately finishes and emits app:ready without splash timers when started minimized', async () => {
    tauriInvokeMock.mockResolvedValue(true)

    const wrapper = mount(AppLaunchSplash, {
      props: { ready: false },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    await flushPromises()

    expect(tauriInvokeMock).toHaveBeenCalledWith('is_started_minimized')
    expect(emitMock).toHaveBeenCalledWith('app:ready')
    expect(wrapper.emitted('finish')).toBeTruthy()
    expect(wrapper.findComponent(LumenLogo).exists()).toBe(false)

    wrapper.unmount()
  })

  it('falls back to compact-app-logo when rail-app-logo has zero dimensions', async () => {
    const railLogo = document.createElement('div')
    railLogo.id = 'rail-app-logo'
    railLogo.getBoundingClientRect = () => ({ left: 0, top: 0, width: 0, height: 0, right: 0, bottom: 0, x: 0, y: 0, toJSON: () => ({}) })
    document.body.appendChild(railLogo)

    const compactLogo = document.createElement('div')
    compactLogo.id = 'compact-app-logo'
    compactLogo.getBoundingClientRect = () => ({ left: 16, top: 10, width: 36, height: 36, right: 52, bottom: 46, x: 16, y: 10, toJSON: () => ({}) })
    document.body.appendChild(compactLogo)

    const wrapper = mount(AppLaunchSplash, {
      props: { ready: true },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    await flushPromises()
    await vi.advanceTimersByTimeAsync(1950)
    await flushPromises()
    expect(wrapper.emitted('finish')).toBeTruthy()

    wrapper.unmount()
    railLogo.remove()
    compactLogo.remove()
  })

  it('completes via fast 120ms crossfade when prefers-reduced-motion is reduce', async () => {
    vi.stubGlobal('matchMedia', vi.fn().mockImplementation((query: string) => ({
      matches: query === '(prefers-reduced-motion: reduce)',
      media: query,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })))

    const wrapper = mount(AppLaunchSplash, {
      props: { ready: true },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    await flushPromises()
    // Window prep (~150ms) + 120ms reduced-motion crossfade
    await vi.advanceTimersByTimeAsync(300)
    await flushPromises()
    expect(wrapper.emitted('finish')).toBeTruthy()

    wrapper.unmount()
  })
})
