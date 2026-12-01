export interface HashCacheEntry {
  accountEmail: string
  sha1B64: string
  mediaKey: string
  fileSize: number
  mtime: number
  createdAt: number
  filePath: string
}

export interface HashCacheSearchResult {
  entries: HashCacheEntry[]
  totalCount: number
}

export interface ReclaimableFile {
  path: string
  fileName: string
  sizeBytes: number
  sha1B64: string
  mediaKey: string
}

export interface ReclaimableSpaceScan {
  folderPath: string
  accountEmail: string
  files: ReclaimableFile[]
  totalBytes: number
  skippedUnverified: number
}

export interface FreeUpSpaceResult {
  trashedCount: number
  freedBytes: number
  skippedCount: number
  errors: string[]
}
