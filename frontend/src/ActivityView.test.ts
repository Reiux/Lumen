import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { i18n } from './i18n'
import ActivityView from './ActivityView.vue'
import type { BackupHistoryItem, BackupRunSummary } from './types/history'

const {
  mockGetBackupHistory,
  mockGetBackupRunItems,
  mockGetProblemLogs,
  mockDeleteBackupRun,
  mockClearBackupHistory,
  mockClearProblemLogs,
  mockRetryRunFailures,
  mockRetryHistoryItem,
  mockRevealInFolder,
  mockToastSuccess,
  mockToastError,
  mockToastWarning,
} = vi.hoisted(() => ({
  mockGetBackupHistory: vi.fn(),
  mockGetBackupRunItems: vi.fn(),
  mockGetProblemLogs: vi.fn(),
  mockDeleteBackupRun: vi.fn(),
  mockClearBackupHistory: vi.fn(),
  mockClearProblemLogs: vi.fn(),
  mockRetryRunFailures: vi.fn(),
  mockRetryHistoryItem: vi.fn(),
  mockRevealInFolder: vi.fn(),
  mockToastSuccess: vi.fn(),
  mockToastError: vi.fn(),
  mockToastWarning: vi.fn(),
}))

vi.mock('vue-sonner', () => ({
  toast: {
    success: mockToastSuccess,
    error: mockToastError,
    warning: mockToastWarning,
  },
}))

vi.mock('../bindings/app/core', () => ({
  ConfigManager: {
    GetBackupHistory: mockGetBackupHistory,
    GetBackupRunItems: mockGetBackupRunItems,
    GetProblemLogs: mockGetProblemLogs,
    DeleteBackupRun: mockDeleteBackupRun,
    ClearBackupHistory: mockClearBackupHistory,
    ClearProblemLogs: mockClearProblemLogs,
    RetryRunFailures: mockRetryRunFailures,
    RetryHistoryItem: mockRetryHistoryItem,
    RevealInFolder: mockRevealInFolder,
  },
}))

const sampleRuns: BackupRunSummary[] = [
  {
    id: 'run-2',
    accountEmail: 'clara.oswald@gmail.com',
    albumName: 'Summer Trip',
    source: 'manual',
    status: 'PARTIAL',
    totalCount: 5,
    uploadedCount: 3,
    skippedCount: 1,
    failedCount: 1,
    totalBytes: 24_000_000,
    durationMs: 12_000,
    startedAt: new Date(Date.now() - 120_000).toISOString(),
    startedAtMs: Date.now() - 120_000,
    finishedAt: new Date(Date.now() - 108_000).toISOString(),
    finishedAtMs: Date.now() - 108_000,
  },
  {
    id: 'run-1',
    accountEmail: 'clara.oswald@gmail.com',
    albumName: '',
    source: 'watched',
    status: 'COMPLETED',
    totalCount: 10,
    uploadedCount: 10,
    skippedCount: 0,
    failedCount: 0,
    totalBytes: 42_000_000,
    durationMs: 25_000,
    startedAt: new Date(Date.now() - 3_600_000).toISOString(),
    startedAtMs: Date.now() - 3_600_000,
    finishedAt: new Date(Date.now() - 3_575_000).toISOString(),
    finishedAtMs: Date.now() - 3_575_000,
  },
]

const sampleItemsRun2: BackupHistoryItem[] = [
  {
    id: 1,
    runId: 'run-2',
    accountEmail: 'clara.oswald@gmail.com',
    filePath: '/photos/bad_file.raw',
    fileName: 'bad_file.raw',
    status: 'FAILED',
    mediaKey: '',
    errorMessage: 'Network timeout during upload',
    skipReason: '',
    albumName: 'Summer Trip',
    sizeBytes: 12_000_000,
    durationMs: 500,
    timestamp: new Date().toISOString(),
    timestampMs: Date.now(),
  },
  {
    id: 2,
    runId: 'run-2',
    accountEmail: 'clara.oswald@gmail.com',
    filePath: '/photos/good_file.jpg',
    fileName: 'good_file.jpg',
    status: 'UPLOADED',
    mediaKey: 'AF1QipKey2',
    errorMessage: '',
    skipReason: '',
    albumName: 'Summer Trip',
    sizeBytes: 4_000_000,
    durationMs: 250,
    timestamp: new Date().toISOString(),
    timestampMs: Date.now(),
  },
]

describe('ActivityView', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    mockGetBackupHistory.mockResolvedValue({
      runs: sampleRuns,
      totalRuns: 2,
      totalUploaded: 13,
      totalSkipped: 1,
      totalFailed: 1,
    })
    mockGetBackupRunItems.mockResolvedValue({
      items: sampleItemsRun2,
      totalItems: 2,
    })
    mockGetProblemLogs.mockResolvedValue([
      {
        id: 'prob-1',
        timestamp: new Date().toISOString(),
        level: 'ERROR',
        category: 'Upload',
        runId: 'run-2',
        fileName: 'bad_file.raw',
        filePath: '/photos/bad_file.raw',
        reasonCode: 'NETWORK_TIMEOUT',
        userMessage: 'Network timeout during upload',
      },
    ])
    mockDeleteBackupRun.mockResolvedValue(true)
    mockClearBackupHistory.mockResolvedValue(2)
    mockClearProblemLogs.mockResolvedValue(undefined)
    mockRetryRunFailures.mockResolvedValue(1)
    mockRetryHistoryItem.mockResolvedValue(undefined)
    mockRevealInFolder.mockResolvedValue(undefined)
  })

  it('renders persisted history runs, summary counters, and has zero nested buttons', async () => {
    const wrapper = mount(ActivityView, {
      props: {
        sessionProcessedCount: 3,
        sessionSkippedCount: 1,
      },
      global: {
        plugins: [i18n],
      },
    })

    await flushPromises()

    expect(wrapper.text()).toContain('Summer Trip')
    expect(wrapper.text()).toContain('Watched folder')
    expect(wrapper.text()).toContain('13 files')
    expect(wrapper.text()).toContain('1 problem found')
    expect(wrapper.text()).toContain('Network timeout')
    expect(wrapper.text()).not.toContain('NETWORK_TIMEOUT')
    expect(wrapper.find('md-search-bar').exists()).toBe(true)
    expect(wrapper.findAll('md-chip[variant="filter"]').length).toBe(4)
    expect(wrapper.findAll('button button').length).toBe(0)

    wrapper.unmount()
  })

  it('filters by search input and status filter chips', async () => {
    vi.useFakeTimers()
    const wrapper = mount(ActivityView, {
      global: {
        plugins: [i18n],
      },
    })

    await flushPromises()
    mockGetBackupHistory.mockClear()

    // Click Failed status filter chip (<M3Chip variant="filter">)
    const failedChip = wrapper
      .findAll('md-chip[variant="filter"]')
      .find((c) => c.attributes('label') === 'Failed')
    expect(failedChip).toBeTruthy()
    await failedChip!.trigger('click')
    await flushPromises()

    expect(mockGetBackupHistory).toHaveBeenCalledWith(
      expect.objectContaining({ statusFilter: 'FAILED' }),
    )

    // Type search query (debounced 200ms)
    mockGetBackupHistory.mockClear()
    const searchInput = wrapper.find('#activity-history-search')
    await searchInput.setValue('bad_file')
    vi.advanceTimersByTime(250)
    await flushPromises()

    expect(mockGetBackupHistory).toHaveBeenCalledWith(
      expect.objectContaining({ search: 'bad_file', statusFilter: 'FAILED' }),
    )

    vi.useRealTimers()
    wrapper.unmount()
  })

  it('expands a batch to load items and triggers Retry Failed, per-item Retry, Reveal in folder, and Delete run', async () => {
    const wrapper = mount(ActivityView, {
      global: {
        plugins: [i18n],
      },
    })

    await flushPromises()

    // Expand first run
    const toggles = wrapper.findAll('[data-run-toggle]')
    expect(toggles.length).toBe(2)
    await toggles[0].trigger('click')
    await flushPromises()

    expect(mockGetBackupRunItems).toHaveBeenCalledWith(
      'run-2',
      expect.objectContaining({ statusFilter: 'ALL' }),
    )
    expect(wrapper.text()).toContain('bad_file.raw')
    expect(wrapper.text()).toContain('good_file.jpg')
    expect(wrapper.findAll('button button').length).toBe(0)

    // Click Retry failed on the batch
    const retryFailedBtn = wrapper.findAll('button').find((b) => b.text().includes('Retry failed'))
    expect(retryFailedBtn).toBeTruthy()
    await retryFailedBtn!.trigger('click')
    await flushPromises()

    expect(mockRetryRunFailures).toHaveBeenCalledWith('run-2')
    expect(wrapper.emitted('retry-started')).toBeTruthy()

    // Click per-item Retry on bad_file.raw inside expanded run
    const itemRetryBtn = wrapper.find('[data-history-item] button[aria-label*="bad_file.raw"]')
    expect(itemRetryBtn.exists()).toBe(true)
    await itemRetryBtn.trigger('click')
    await flushPromises()

    expect(mockRetryHistoryItem).toHaveBeenCalledWith('/photos/bad_file.raw', 'clara.oswald@gmail.com')

    // Click Reveal in folder inside expanded run
    const revealBtns = wrapper.findAll('[data-history-item] button[aria-label*="Reveal"]')
    expect(revealBtns.length).toBeGreaterThan(0)
    await revealBtns[0].trigger('click')
    await flushPromises()

    expect(mockRevealInFolder).toHaveBeenCalledWith('/photos/bad_file.raw')

    // Click Delete backup run (M3IconButton)
    const deleteBtns = wrapper.findAll('md-icon-button[aria-label="Delete backup run"]')
    expect(deleteBtns.length).toBe(2)
    expect(deleteBtns[0].attributes('icon')).toBe('delete_outline')
    expect(deleteBtns[0].attributes('variant')).toBe('standard')
    expect(deleteBtns[0].attributes('size')).toBe('s')
    await deleteBtns[0].trigger('click')
    await flushPromises()

    expect(mockDeleteBackupRun).toHaveBeenCalledWith('run-2')

    wrapper.unmount()
  })

  it('clears problems and clears backup history', async () => {
    const wrapper = mount(ActivityView, {
      global: {
        plugins: [i18n],
      },
    })

    await flushPromises()

    const clearButtons = wrapper.findAll('button').filter((b) => b.text().trim() === 'Clear')
    expect(clearButtons.length).toBe(2)

    await clearButtons[0].trigger('click')
    await flushPromises()
    expect(mockClearProblemLogs).toHaveBeenCalledTimes(1)

    await clearButtons[1].trigger('click')
    await flushPromises()
    expect(mockClearBackupHistory).toHaveBeenCalledTimes(1)
    expect(wrapper.emitted('history-cleared')).toBeTruthy()

    wrapper.unmount()
  })

  it('preserves real userMessage and suggestedAction for FILE_UNREADABLE, RATE_LIMITED, and NETWORK_TIMEOUT when mockState.enabled is false', async () => {
    mockGetProblemLogs.mockResolvedValueOnce([
      {
        id: 'real-1',
        timestamp: new Date().toISOString(),
        level: 'ERROR',
        category: 'Upload',
        runId: 'run-2',
        fileName: 'corrupt.heic',
        filePath: '/photos/corrupt.heic',
        reasonCode: 'FILE_UNREADABLE',
        userMessage: 'Real permission denied reading file',
        suggestedAction: 'Check file permissions on disk',
      },
      {
        id: 'real-2',
        timestamp: new Date().toISOString(),
        level: 'ERROR',
        category: 'Upload',
        runId: 'run-2',
        fileName: 'clip.mp4',
        filePath: '/photos/clip.mp4',
        reasonCode: 'RATE_LIMITED',
        userMessage: 'Real HTTP 429 throttle from API',
        suggestedAction: 'Wait 60 seconds before retrying',
      },
      {
        id: 'real-3',
        timestamp: new Date().toISOString(),
        level: 'WARN',
        category: 'Upload',
        runId: 'run-2',
        fileName: 'photo.jpg',
        filePath: '/photos/photo.jpg',
        reasonCode: 'NETWORK_TIMEOUT',
        userMessage: 'Real socket read timed out after 30s',
        suggestedAction: 'Verify your internet connection and retry',
      },
    ])

    const wrapper = mount(ActivityView, {
      global: {
        plugins: [i18n],
      },
    })

    await flushPromises()

    const text = wrapper.text()
    expect(text).toContain('Real permission denied reading file')
    expect(text).toContain('Check file permissions on disk')
    expect(text).toContain('Wait 60 seconds before retrying')
    expect(text).toContain('Real socket read timed out after 30s')
    expect(text).toContain('Verify your internet connection and retry')

    // Mock strings must NOT appear when mockState.enabled is false
    expect(text).not.toContain('Unrecognized codec header or invalid EXIF stream.')
    expect(text).not.toContain('Resource temporarily locked by another local process.')
    expect(text).not.toContain('Close other applications accessing this file and retry.')

    wrapper.unmount()
  })

  it('displays prob.accountEmail on problem cards and passes it to RetryHistoryItem even when runs does not contain runId', async () => {
    mockGetBackupHistory.mockResolvedValueOnce({
      runs: [],
      totalRuns: 0,
      totalUploaded: 0,
      totalSkipped: 0,
      totalFailed: 0,
    })
    mockGetProblemLogs.mockResolvedValueOnce([
      {
        id: 'prob-acct-1',
        timestamp: new Date().toISOString(),
        level: 'ERROR',
        category: 'Upload',
        runId: 'missing-run-99',
        accountEmail: 'owner.two@example.com',
        fileName: 'orphan_photo.jpg',
        filePath: '/photos/orphan_photo.jpg',
        reasonCode: 'SERVER_ERROR',
        userMessage: 'Temporary upload failure',
      },
    ])

    const wrapper = mount(ActivityView, {
      global: {
        plugins: [i18n],
      },
    })

    await flushPromises()

    expect(wrapper.text()).toContain('owner.two@example.com')

    const retryBtn = wrapper.find('button[aria-label^="Retry backing up orphan_photo.jpg"]')
    expect(retryBtn.exists()).toBe(true)
    await retryBtn.trigger('click')
    await flushPromises()

    expect(mockRetryHistoryItem).toHaveBeenCalledTimes(1)
    expect(mockRetryHistoryItem).toHaveBeenCalledWith('/photos/orphan_photo.jpg', 'owner.two@example.com')
    expect(mockToastWarning).not.toHaveBeenCalled()

    wrapper.unmount()
  })

  it('falls back to matching run accountEmail when prob.accountEmail is empty', async () => {
    mockGetProblemLogs.mockResolvedValueOnce([
      {
        id: 'prob-fallback-1',
        timestamp: new Date().toISOString(),
        level: 'ERROR',
        category: 'Upload',
        runId: 'run-2',
        accountEmail: '   ',
        fileName: 'fallback_photo.jpg',
        filePath: '/photos/fallback_photo.jpg',
        reasonCode: 'NETWORK_TIMEOUT',
        userMessage: 'Timed out',
      },
    ])

    const wrapper = mount(ActivityView, {
      global: {
        plugins: [i18n],
      },
    })

    await flushPromises()

    const retryBtn = wrapper.find('button[aria-label^="Retry backing up fallback_photo.jpg"]')
    expect(retryBtn.exists()).toBe(true)
    await retryBtn.trigger('click')
    await flushPromises()

    expect(mockRetryHistoryItem).toHaveBeenCalledTimes(1)
    expect(mockRetryHistoryItem).toHaveBeenCalledWith('/photos/fallback_photo.jpg', 'clara.oswald@gmail.com')
    expect(mockToastWarning).not.toHaveBeenCalled()

    wrapper.unmount()
  })

  it('blocks problem card retry and shows warning toast when owning account cannot be resolved', async () => {
    mockGetBackupHistory.mockResolvedValueOnce({
      runs: [
        {
          ...sampleRuns[0],
          id: '',
          accountEmail: 'should-not-match-empty-run-id@example.com',
        },
      ],
      totalRuns: 1,
      totalUploaded: 0,
      totalSkipped: 0,
      totalFailed: 0,
    })
    mockGetProblemLogs.mockResolvedValueOnce([
      {
        id: 'prob-no-acct-1',
        timestamp: new Date().toISOString(),
        level: 'ERROR',
        category: 'Upload',
        runId: 'unknown-run',
        fileName: 'mystery_a.jpg',
        filePath: '/photos/mystery_a.jpg',
        reasonCode: 'SERVER_ERROR',
        userMessage: 'Failed without account',
      },
      {
        id: 'prob-no-acct-2',
        timestamp: new Date().toISOString(),
        level: 'ERROR',
        category: 'Upload',
        runId: '',
        accountEmail: '   ',
        fileName: 'mystery_b.jpg',
        filePath: '/photos/mystery_b.jpg',
        reasonCode: 'SERVER_ERROR',
        userMessage: 'Failed with blank runId and account',
      },
    ])

    const wrapper = mount(ActivityView, {
      global: {
        plugins: [i18n],
      },
    })

    await flushPromises()

    const retryA = wrapper.find('button[aria-label^="Retry backing up mystery_a.jpg"]')
    const retryB = wrapper.find('button[aria-label^="Retry backing up mystery_b.jpg"]')
    expect(retryA.exists()).toBe(true)
    expect(retryB.exists()).toBe(true)

    await retryA.trigger('click')
    await flushPromises()
    await retryB.trigger('click')
    await flushPromises()

    expect(mockRetryHistoryItem).not.toHaveBeenCalled()
    expect(mockToastWarning).toHaveBeenCalledTimes(2)
    expect(mockToastWarning).toHaveBeenCalledWith(i18n.global.t('activity.retryMissingAccount'))

    wrapper.unmount()
  })
})
