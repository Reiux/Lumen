const AUTH_HEADER_RE = /\b(Proxy-Authorization|Authorization|X-Auth-Token)\s*:\s*(?:(?:Bearer|Basic)\s+)?[^\r\n,;]+/gi
const COOKIE_HEADER_RE = /\b(Set-Cookie|Cookie)\s*:\s*[^\r\n]+/gi
const BEARER_RE = /\bBearer\s+[A-Za-z0-9._~+/=-]+/gi
const GOOGLE_TOKEN_RE = /(?:oauth2_4|aas_et)\/[A-Za-z0-9._~+/=-]+|ya29\.[A-Za-z0-9._~+/=-]+|(?<![A-Za-z0-9])1\/\/[A-Za-z0-9._~+/=-]+/gi
const COOKIE_KV_RE = /\b(__Secure-[A-Za-z0-9_-]+|__Host-[A-Za-z0-9_-]+|SAPISID|APISID|HSID|SSID|SID|NID|LSID|SIDCC)\s*=\s*[^\s;&,"']+/gi
const KV_SECRET_EQ_RE = /\b(oauth_token|access_token|refresh_token|id_token|Token|MasterToken|auth|password|passwd|secret|api_key|androidId)\s*=\s*[^\s&;,"']+/gi
const KV_SECRET_COLON_RE = /\b(oauth_token|access_token|refresh_token|id_token|password|passwd|secret|api_key|MasterToken|androidId)\s*:\s*[^\s,;]+/gi
const URL_USERINFO_RE = /\b(https?|socks[45]h?):\/\/[^/\s@]+@/gi
const EMAIL_RE = /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g
const LINUX_HOME_RE = /\/home\/[^/\s:;"']+/gi
const MAC_USERS_RE = /\/Users\/[^/\s:;"']+/gi
const WIN_USERS_BS_RE = /([A-Za-z]:\\Users\\)[^\\/\s:;"']+/gi
const WIN_USERS_FS_RE = /([A-Za-z]:\/Users\/)[^\\/\s:;"']+/gi

const NEXT_PATH_LOOKAHEAD = ' (?=(?:https?:\\/\\/|socks[45]h?:\\/\\/|file:\\/\\/|\\/\\/|\\\\\\\\|\\/|[A-Za-z]:[/\\\\]))'
const FS_PATH_BODY = `(?:(?!${NEXT_PATH_LOOKAHEAD})[^\\r\\n:"*?<>|;])+`
const URL_PATH_BODY = `\\/(?:(?!${NEXT_PATH_LOOKAHEAD})[^\\r\\n"'<>|?#;])+`

const UNIFIED_PATH_RE = new RegExp(
  [
    // 1. file:// URLs
    `\\bfile:\\/\\/\\/?(?:[A-Za-z]:[/\\\\])?${FS_PATH_BODY}`,
    // 2. http(s)/socks URLs (optional path so path-less URLs are not captured by UNC/Unix branches)
    `\\b((?:https?|socks[45]h?):\\/\\/[^/\\s?#]+)(${URL_PATH_BODY})?`,
    // 3. UNC paths (\\server\share\... or //server/share/...)
    `(?<!:)(?:\\\\\\\\|\\/\\/)[^\\r\\n/\\\\:"*?<>|\\s]+[/\\\\]${FS_PATH_BODY}`,
    // 4. Windows drive paths (C:\... or C:/...)
    `\\b[A-Za-z]:[/\\\\]${FS_PATH_BODY}`,
    // 5. Unix absolute paths (/home/..., /Users/..., /...) not embedded in words or URL schemes
    `(?<![:/A-Za-z0-9_.+-])\\/${FS_PATH_BODY}`,
  ].join('|'),
  'gi',
)

const EXT_SEGMENT_RE = /^([^\r\n;]*?(?:\.[A-Za-z0-9]{1,10})+)(?=[\s),;.]|$)([\s\S]*)$/
const URL_NO_EXT_RE = /^([^\s),;]+)([\s\S]*)$/
const FS_NO_EXT_RE = /^([^),;]+)([\s\S]*)$/

export function anonymizeIdentifier(prefix: string, raw?: string, preserveExt = false): string {
  if (!raw) return ''
  let ext = ''
  if (preserveExt) {
    const dotIndex = raw.lastIndexOf('.')
    ext = dotIndex !== -1 ? raw.substring(dotIndex) : ''
  }
  let hash = 0
  for (let i = 0; i < raw.length; i++) {
    hash = (hash * 31 + raw.charCodeAt(i)) >>> 0
  }
  const hex = hash.toString(16).padStart(4, '0').slice(-4)
  return `${prefix}_${hex}${ext}`
}

export function anonymizeFileName(fileName?: string): string {
  return anonymizeIdentifier('media', fileName, true)
}

function splitSegmentAndTrailing(tail: string, isUrl: boolean): [string, string] {
  const extMatch = EXT_SEGMENT_RE.exec(tail)
  if (extMatch) {
    return [extMatch[1], extMatch[2]]
  }
  const fallbackMatch = (isUrl ? URL_NO_EXT_RE : FS_NO_EXT_RE).exec(tail)
  if (fallbackMatch) {
    return [fallbackMatch[1], fallbackMatch[2]]
  }
  return [tail, '']
}

function redactPathSegment(rawPath: string, isUrl: boolean): string {
  const lastSep = Math.max(rawPath.lastIndexOf('/'), rawPath.lastIndexOf('\\'))
  const tail = lastSep !== -1 ? rawPath.slice(lastSep + 1) : rawPath
  if (!tail) {
    return rawPath === '/' ? '/' : '[redacted]/'
  }
  const [base, trailing] = splitSegmentAndTrailing(tail, isUrl)
  if (!base) {
    return `[redacted]${trailing}`
  }
  return `${anonymizeFileName(base)}${trailing}`
}

export function sanitizeUserMessage(msg?: string, fileName?: string): string {
  if (!msg) return ''
  let sanitized = msg
  // Redact auth/cookie headers, bearer tokens, Google tokens, cookie pairs, and key/value secrets first
  sanitized = sanitized.replace(AUTH_HEADER_RE, '$1: [redacted]')
  sanitized = sanitized.replace(COOKIE_HEADER_RE, '$1: [redacted]')
  sanitized = sanitized.replace(BEARER_RE, 'Bearer [redacted]')
  sanitized = sanitized.replace(GOOGLE_TOKEN_RE, '[redacted-token]')
  sanitized = sanitized.replace(COOKIE_KV_RE, '$1=[redacted]')
  sanitized = sanitized.replace(KV_SECRET_EQ_RE, '$1=[redacted]')
  sanitized = sanitized.replace(KV_SECRET_COLON_RE, '$1: [redacted]')
  // Redact URL userinfo before email redaction so user@host is handled as credentials
  sanitized = sanitized.replace(URL_USERINFO_RE, '$1://[redacted]@')
  // Redact email addresses before path redaction so trailing domains do not extend greedy filename matches
  sanitized = sanitized.replace(EMAIL_RE, (email) =>
    anonymizeIdentifier('account', email.toLowerCase(), false),
  )
  // Redact file:// URLs, http(s)/socks URL paths, UNC paths, Windows drive paths, and Unix absolute paths
  sanitized = sanitized.replace(UNIFIED_PATH_RE, (match, urlAuthority?: string, urlPath?: string) => {
    if (urlAuthority) {
      if (!urlPath) return match
      const redacted = redactPathSegment(urlPath, true)
      return `${urlAuthority}/${redacted.startsWith('/') ? redacted.slice(1) : redacted}`
    }
    return redactPathSegment(match, false)
  })
  // Defense-in-depth parity with diagnostics::redact_sensitive_text for user home directories
  sanitized = sanitized.replace(LINUX_HOME_RE, '/home/[redacted]')
  sanitized = sanitized.replace(MAC_USERS_RE, '/Users/[redacted]')
  sanitized = sanitized.replace(WIN_USERS_BS_RE, '$1[redacted]')
  sanitized = sanitized.replace(WIN_USERS_FS_RE, '$1[redacted]')
  // Unconditionally mask every standalone occurrence of fileName even if masked already appeared
  if (fileName) {
    const masked = anonymizeFileName(fileName)
    sanitized = sanitized.replaceAll(fileName, masked)
  }
  return sanitized
}
