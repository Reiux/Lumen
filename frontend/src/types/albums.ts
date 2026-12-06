export interface TrackedAlbum {
  accountEmail: string
  name: string
  albumKey: string
  createdAt: number
  lastUsedAt: number
  missingOnRemote: boolean
}

export type AlbumSyncPhase = 'scanning' | 'hashing' | 'attaching' | 'complete'

export interface AlbumSyncProgress {
  folderPath: string
  albumName: string
  phase: AlbumSyncPhase
  scannedFiles: number
  totalFiles: number
  matchedCached: number
  attachedCount: number
  currentFile: string
}

export interface AlbumSyncResult {
  folderPath: string
  albumName: string
  resolvedAlbumKey: string
  totalScanned: number
  matchedCached: number
  unmatchedNotUploaded: number
  attachedCount: number
  cancelled: boolean
  missingOnRemote: boolean
}
