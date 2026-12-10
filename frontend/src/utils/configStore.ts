import { reactive } from 'vue'
import { ConfigManager } from '../../bindings/app/core'

export type TimestampSource = 'auto_metadata' | 'filename_only' | 'file_mtime'

export interface PreferencesState {
  useQuota: boolean
  saver: boolean
  autoCheckUpdates: boolean
  lastUpdateCheck: number
  notifyOnComplete: boolean
  watchFoldersEnabled: boolean
  minimizeToTray: boolean
  onboardingCompleted: boolean
  timestampSource: TimestampSource
  initialized: boolean
}

export const preferencesState = reactive<PreferencesState>({
  useQuota: false,
  saver: false,
  autoCheckUpdates: true,
  lastUpdateCheck: 0,
  notifyOnComplete: true,
  watchFoldersEnabled: false,
  minimizeToTray: false,
  onboardingCompleted: false,
  timestampSource: 'auto_metadata',
  initialized: false,
})

export async function refreshPreferences() {
  try {
    const settings = await ConfigManager.GetSettings()
    if (settings) {
      preferencesState.useQuota = !!settings.useQuota
      preferencesState.saver = !!settings.saver
      preferencesState.notifyOnComplete = settings.notifyOnComplete ?? true
      preferencesState.watchFoldersEnabled = !!settings.watchFoldersEnabled
      preferencesState.minimizeToTray = !!settings.minimizeToTray
      preferencesState.onboardingCompleted = !!settings.onboardingCompleted
      const rawSource = settings.timestampSource
      if (rawSource === 'filename_only' || rawSource === 'file_mtime') {
        preferencesState.timestampSource = rawSource
      } else if (settings.setDateFromFilename) {
        preferencesState.timestampSource = 'filename_only'
      } else {
        preferencesState.timestampSource = 'auto_metadata'
      }
    }
  } catch {
    // Ignore in tests/mock
  }

  try {
    const autoUpdates = await ConfigManager.GetAutoCheckUpdates()
    preferencesState.autoCheckUpdates = autoUpdates ?? true
  } catch {
    // Ignore in tests/mock
  }

  try {
    const ts = await ConfigManager.GetLastUpdateCheck()
    if (typeof ts === 'number' && ts >= 0) {
      preferencesState.lastUpdateCheck = ts
    }
  } catch {
    // Ignore in tests/mock
  }

  preferencesState.initialized = true
}

export async function refreshLastUpdateCheck() {
  try {
    const ts = await ConfigManager.GetLastUpdateCheck()
    if (typeof ts === 'number' && ts >= 0) {
      preferencesState.lastUpdateCheck = ts
    }
  } catch {
    // Ignore in tests/mock
  }
}

const settingSeq: Record<string, number> = {}

function nextSeq(key: string): number {
  const next = (settingSeq[key] ?? 0) + 1
  settingSeq[key] = next
  return next
}

function isLatestSeq(key: string, seq: number): boolean {
  return settingSeq[key] === seq
}

export async function setUseQuota(useQuota: boolean) {
  const seq = nextSeq('storageMode')
  const prevQuota = preferencesState.useQuota
  const prevSaver = preferencesState.saver
  preferencesState.useQuota = useQuota
  if (useQuota) {
    preferencesState.saver = false
  }
  try {
    await ConfigManager.SetUseQuota(useQuota)
  } catch (err) {
    if (isLatestSeq('storageMode', seq)) {
      preferencesState.useQuota = prevQuota
      preferencesState.saver = prevSaver
    }
    console.error('Failed to update useQuota:', err)
    throw err
  }
}

export async function setSaver(saver: boolean) {
  const seq = nextSeq('storageMode')
  const prevSaver = preferencesState.saver
  const prevQuota = preferencesState.useQuota
  preferencesState.saver = saver
  if (saver) {
    preferencesState.useQuota = false
  }
  try {
    await ConfigManager.SetSaver(saver)
  } catch (err) {
    if (isLatestSeq('storageMode', seq)) {
      preferencesState.saver = prevSaver
      preferencesState.useQuota = prevQuota
    }
    console.error('Failed to update saver:', err)
    throw err
  }
}

export async function setAutoCheckUpdates(enabled: boolean) {
  const seq = nextSeq('autoCheckUpdates')
  const prev = preferencesState.autoCheckUpdates
  preferencesState.autoCheckUpdates = enabled
  try {
    await ConfigManager.SetAutoCheckUpdates(enabled)
  } catch (err) {
    if (isLatestSeq('autoCheckUpdates', seq)) {
      preferencesState.autoCheckUpdates = prev
    }
    console.error('Failed to update autoCheckUpdates:', err)
    throw err
  }
}

export async function setNotifyOnComplete(enabled: boolean) {
  const seq = nextSeq('notifyOnComplete')
  const prev = preferencesState.notifyOnComplete
  preferencesState.notifyOnComplete = enabled
  try {
    await ConfigManager.SetNotifyOnComplete(enabled)
  } catch (err) {
    if (isLatestSeq('notifyOnComplete', seq)) {
      preferencesState.notifyOnComplete = prev
    }
    console.error('Failed to update notifyOnComplete:', err)
    throw err
  }
}

export async function setOnboardingCompleted(completed: boolean) {
  const seq = nextSeq('onboardingCompleted')
  const prev = preferencesState.onboardingCompleted
  preferencesState.onboardingCompleted = completed
  try {
    await ConfigManager.SetOnboardingCompleted(completed)
  } catch (err) {
    if (isLatestSeq('onboardingCompleted', seq)) {
      preferencesState.onboardingCompleted = prev
    }
    console.error('Failed to update onboardingCompleted:', err)
    throw err
  }
}

export async function setTimestampSource(source: TimestampSource) {
  const seq = nextSeq('timestampSource')
  const prev = preferencesState.timestampSource
  preferencesState.timestampSource = source
  try {
    await ConfigManager.SetTimestampSource(source)
  } catch (err) {
    if (isLatestSeq('timestampSource', seq)) {
      preferencesState.timestampSource = prev
    }
    console.error('Failed to update timestampSource:', err)
    throw err
  }
}

export async function setMinimizeToTray(enabled: boolean) {
  const seq = nextSeq('minimizeToTray')
  const prev = preferencesState.minimizeToTray
  preferencesState.minimizeToTray = enabled
  try {
    await ConfigManager.SetMinimizeToTray(enabled)
  } catch (err) {
    if (isLatestSeq('minimizeToTray', seq)) {
      preferencesState.minimizeToTray = prev
    }
    console.error('Failed to update minimizeToTray:', err)
    throw err
  }
}
