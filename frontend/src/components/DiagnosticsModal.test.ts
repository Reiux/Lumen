import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { i18n } from '../i18n'
import type { DiagnosticsReport } from '../types/diagnostics'
import DiagnosticsModal from './DiagnosticsModal.vue'

const {
  mockRunDiagnostics,
  mockFormatDiagnosticsReport,
  mockClipboardSetText,
  mockToastSuccess,
  mockToastError,
} = vi.hoisted(() => ({
  mockRunDiagnostics: vi.fn(),
  mockFormatDiagnosticsReport: vi.fn(),
  mockClipboardSetText: vi.fn(),
  mockToastSuccess: vi.fn(),
  mockToastError: vi.fn(),
}))

vi.mock('../../bindings/app/core', () => ({
  ConfigManager: {
    RunDiagnostics: mockRunDiagnostics,
    FormatDiagnosticsReport: mockFormatDiagnosticsReport,
  },
}))

vi.mock('@wailsio/runtime', () => ({
  Clipboard: {
    SetText: mockClipboardSetText,
  },
}))

vi.mock('vue-sonner', () => ({
  toast: {
    success: mockToastSuccess,
    error: mockToastError,
  },
}))

function makeSampleReport(overrides: Partial<DiagnosticsReport> = {}): DiagnosticsReport {
  return {
    appVersion: '2.3.0',
    os: 'linux',
    arch: 'x86_64',
    generatedAt: '2026-12-01T00:00:00Z',
    passedCount: 1,
    warningCount: 1,
    failedCount: 1,
    checks: [
      {
        id: 'api_connectivity',
        name: 'Google Photos API',
        description: 'Checks reachability of Google Photos endpoints.',
        status: 'passed',
        details: 'HTTPS 200 OK',
        durationMs: 42,
      },
      {
        id: 'disk_space',
        name: 'Local Cache Space',
        description: 'Checks free disk space for hash cache.',
        status: 'warning',
        details: '1.8 GiB free on cache volume',
        durationMs: 7,
      },
      {
        id: 'auth_token',
        name: 'Account Credentials',
        description: 'Verifies stored OAuth token.',
        status: 'failed',
        details: 'Token expired or missing',
        durationMs: 15,
      },
      {
        id: 'tray_service',
        name: 'System Tray',
        description: 'Checks desktop status notifier.',
        status: 'not_applicable',
        details: 'Headless environment',
        durationMs: 0,
      },
    ],
    ...overrides,
  }
}

describe('DiagnosticsModal', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mockClipboardSetText.mockResolvedValue(undefined)
  })

  afterEach(() => {
    vi.restoreAllMocks()
  })

  it('auto-runs diagnostics on open and renders passed, warning, failed, and not_applicable checks with latency', async () => {
    const sample = makeSampleReport()
    mockRunDiagnostics.mockResolvedValueOnce(sample)

    const wrapper = mount(DiagnosticsModal, {
      props: {
        modelValue: true,
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(mockRunDiagnostics).toHaveBeenCalledTimes(1)
    expect(wrapper.find('[data-testid="diagnostics-summary-env"]').text()).toContain('v2.3.0 • linux/x86_64')

    const passedCheck = wrapper.find('[data-testid="diagnostic-check-api_connectivity"]')
    expect(passedCheck.exists()).toBe(true)
    expect(passedCheck.find('[data-status="passed"]').exists()).toBe(true)
    expect(passedCheck.text()).toContain('Google Photos API')
    expect(passedCheck.text()).toContain('HTTPS 200 OK')
    expect(passedCheck.find('[data-testid="diagnostic-latency"]').text()).toBe('42 ms')

    const warningCheck = wrapper.find('[data-testid="diagnostic-check-disk_space"]')
    expect(warningCheck.find('[data-status="warning"]').exists()).toBe(true)
    expect(warningCheck.find('[data-testid="diagnostic-latency"]').text()).toBe('7 ms')

    const failedCheck = wrapper.find('[data-testid="diagnostic-check-auth_token"]')
    expect(failedCheck.find('[data-status="failed"]').exists()).toBe(true)
    expect(failedCheck.find('[data-testid="diagnostic-latency"]').text()).toBe('15 ms')

    const naCheck = wrapper.find('[data-testid="diagnostic-check-tray_service"]')
    expect(naCheck.find('[data-status="not_applicable"]').exists()).toBe(true)
    expect(naCheck.find('[data-testid="diagnostic-latency"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('re-runs diagnostics when clicking Run Diagnostics button', async () => {
    const firstReport = makeSampleReport()
    const secondReport = makeSampleReport({
      passedCount: 2,
      failedCount: 0,
      checks: [
        {
          id: 'api_connectivity',
          name: 'Google Photos API',
          description: 'Checks reachability of Google Photos endpoints.',
          status: 'passed',
          details: 'HTTPS 200 OK (retry)',
          durationMs: 19,
        },
      ],
    })

    mockRunDiagnostics
      .mockResolvedValueOnce(firstReport)
      .mockResolvedValueOnce(secondReport)

    const wrapper = mount(DiagnosticsModal, {
      props: {
        modelValue: true,
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()
    expect(wrapper.text()).toContain('HTTPS 200 OK')

    await wrapper.find('[data-testid="diagnostics-run-btn"]').trigger('click')
    await flushPromises()

    expect(mockRunDiagnostics).toHaveBeenCalledTimes(2)
    expect(wrapper.text()).toContain('HTTPS 200 OK (retry)')
    expect(wrapper.text()).toContain('19 ms')

    wrapper.unmount()
  })

  it('formats and copies redacted report via Clipboard.SetText with navigator.clipboard fallback', async () => {
    const sample = makeSampleReport()
    mockRunDiagnostics.mockResolvedValueOnce(sample)
    mockFormatDiagnosticsReport.mockResolvedValue('REDACTED REPORT TEXT')

    const wrapper = mount(DiagnosticsModal, {
      props: {
        modelValue: true,
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    const copyBtn = wrapper.find('[data-testid="diagnostics-copy-btn"]')
    expect((copyBtn.element as HTMLButtonElement).disabled).toBe(false)
    await copyBtn.trigger('click')
    await flushPromises()

    expect(mockFormatDiagnosticsReport).toHaveBeenCalledWith(sample)
    expect(mockClipboardSetText).toHaveBeenCalledWith('REDACTED REPORT TEXT')
    expect(mockToastSuccess).toHaveBeenCalledTimes(1)

    // Verify navigator.clipboard fallback when Wails Clipboard rejects
    const writeTextMock = vi.fn().mockResolvedValue(undefined)
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: writeTextMock },
      configurable: true,
    })
    mockClipboardSetText.mockRejectedValueOnce(new Error('Wails clipboard unavailable'))

    await copyBtn.trigger('click')
    await flushPromises()

    expect(writeTextMock).toHaveBeenCalledWith('REDACTED REPORT TEXT')
    expect(mockToastSuccess).toHaveBeenCalledTimes(2)

    wrapper.unmount()
  })

  it('respects autoRun=false and emits update:modelValue(false) on close', async () => {
    const wrapper = mount(DiagnosticsModal, {
      props: {
        modelValue: true,
        autoRun: false,
      },
      global: {
        plugins: [i18n],
        stubs: { Teleport: true },
      },
    })

    await flushPromises()

    expect(mockRunDiagnostics).not.toHaveBeenCalled()
    expect(wrapper.find('[data-testid="diagnostics-idle"]').exists()).toBe(true)
    const copyBtn = wrapper.find('[data-testid="diagnostics-copy-btn"]')
    expect((copyBtn.element as HTMLButtonElement).disabled).toBe(true)

    await wrapper.find('[data-testid="diagnostics-close-btn"]').trigger('click')
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([false])

    wrapper.unmount()
  })
})
