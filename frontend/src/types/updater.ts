export interface UpdateReleaseInfo {
  tag: string
  releaseNotes: string
  publishedAt: string
  releaseUrl: string
  assetName: string | null
  assetSize: number
  checksumAvailable: boolean
  sha256Preview: string | null
  unsupportedReason: string | null
}

export interface DownloadedUpdateInfo {
  tag: string
  assetName: string
  sha256: string
  bytesDownloaded: number
}

export type UpdateDownloadPhase = 'downloading' | 'verifying' | 'verified'

export interface UpdateDownloadProgress {
  tag: string
  assetName: string
  phase: UpdateDownloadPhase
  downloadedBytes: number
  totalBytes: number
  percent: number
  message: string | null
}

export type UpdateInstallAction =
  | 'installer_launched'
  | 'restarting'
  | 'opened_package'
  | 'revealed_in_folder'

export interface UpdateInstallResult {
  action: UpdateInstallAction
  shouldExit: boolean
  message: string
  targetPath: string
}
