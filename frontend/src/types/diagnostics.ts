export type DiagnosticStatus = 'passed' | 'warning' | 'failed' | 'not_applicable'

export interface DiagnosticCheckResult {
  id: string
  name: string
  description: string
  status: DiagnosticStatus
  details: string
  durationMs: number
}

export interface DiagnosticsReport {
  appVersion: string
  os: string
  arch: string
  generatedAt: string
  checks: DiagnosticCheckResult[]
  passedCount: number
  warningCount: number
  failedCount: number
}
