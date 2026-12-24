import { describe, expect, it } from 'vitest'
import { anonymizeFileName, anonymizeIdentifier, sanitizeUserMessage } from './logSanitizer'

describe('logSanitizer', () => {
  it('deterministically anonymizes identifiers and preserves file extensions', () => {
    const masked = anonymizeFileName('Vacation_2026.jpg')
    expect(masked).toMatch(/^media_[0-9a-f]{4}\.jpg$/)
    expect(anonymizeFileName('Vacation_2026.jpg')).toBe(masked)
    expect(anonymizeIdentifier('account', 'alice@example.com')).toMatch(/^account_[0-9a-f]{4}$/)
    expect(anonymizeFileName('')).toBe('')
  })

  it('redacts Bearer tokens and auth/cookie headers case-insensitively', () => {
    const bearer = sanitizeUserMessage('HTTP error with bearer AbCdEf123456._~+/=-token during sync')
    expect(bearer).not.toContain('AbCdEf123456')
    expect(bearer).toContain('Bearer [redacted]')

    const authHeader = sanitizeUserMessage('authorization: Basic dXNlcjpwYXNz, status=401')
    expect(authHeader).not.toContain('dXNlcjpwYXNz')
    expect(authHeader).toContain('authorization: [redacted]')

    const xAuth = sanitizeUserMessage('x-auth-token: super-secret-hdr-99; retry failed')
    expect(xAuth).not.toContain('super-secret-hdr-99')
    expect(xAuth).toContain('x-auth-token: [redacted]')

    const cookieHdr = sanitizeUserMessage('cookie: SID=secretSid; SAPISID=secretSapisid; NID=abc')
    expect(cookieHdr).not.toContain('secretSid')
    expect(cookieHdr).not.toContain('secretSapisid')
    expect(cookieHdr).not.toContain('NID=abc')
    expect(cookieHdr).toContain('cookie: [redacted]')

    const setCookieHdr = sanitizeUserMessage('Set-Cookie: __Secure-1PSID=tok123; Expires=Wed, 21 Oct 2026 07:28:00 GMT; HttpOnly')
    expect(setCookieHdr).not.toContain('tok123')
    expect(setCookieHdr).toContain('Set-Cookie: [redacted]')
  })

  it('redacts Google OAuth/master tokens and cookie pairs', () => {
    const msg = [
      'master=aas_et/AK1234567890._+/=-',
      'oauth=oauth2_4/0Aabcdef123456',
      'access=ya29.a0AfH6SMC_token',
      'refresh=1//0gRefreshTokenValue',
      '__Secure-3PSID=secval1; SAPISID=sapi99; SIDCC=sidcc88',
    ].join(' ')
    const out = sanitizeUserMessage(msg)
    expect(out).not.toContain('AK1234567890')
    expect(out).not.toContain('0Aabcdef123456')
    expect(out).not.toContain('a0AfH6SMC_token')
    expect(out).not.toContain('0gRefreshTokenValue')
    expect(out).not.toContain('secval1')
    expect(out).not.toContain('sapi99')
    expect(out).not.toContain('sidcc88')
    expect(out).toContain('[redacted-token]')
    expect(out).toContain('__Secure-3PSID=[redacted]')
    expect(out).toContain('SAPISID=[redacted]')
    expect(out).toContain('SIDCC=[redacted]')
  })

  it('redacts query/form and colon secrets case-insensitively', () => {
    const msg =
      'token=t1 oauth_token=t2 access_token=t3 refresh_token=t4 passwd=pw1 password=pw2 secret=s1 api_key=k1 androidid=aid1 mastertoken=mt1 id_token=idt1 auth=a1'
    const out = sanitizeUserMessage(msg)
    for (const leaked of ['t1', 't2', 't3', 't4', 'pw1', 'pw2', 's1', 'k1', 'aid1', 'mt1', 'idt1', 'a1']) {
      expect(out).not.toMatch(new RegExp(`=${leaked}\\b`))
    }

    const colon = sanitizeUserMessage('password: mySecretValue, api_key: myKey99, refresh_token: myRefresh88')
    expect(colon).not.toContain('mySecretValue')
    expect(colon).not.toContain('myKey99')
    expect(colon).not.toContain('myRefresh88')
    expect(colon).toContain('password: [redacted]')
    expect(colon).toContain('api_key: [redacted]')
    expect(colon).toContain('refresh_token: [redacted]')
  })

  it('redacts URL userinfo and full URL paths including spaces in final segment', () => {
    const out = sanitizeUserMessage(
      'GET https://alice:s3cr3t@proxy.corp:8443/u/alice/My Vacation Photo.jpg?access_token=xyz&ok=1 failed',
    )
    expect(out).not.toContain('alice')
    expect(out).not.toContain('s3cr3t')
    expect(out).not.toContain('My Vacation Photo.jpg')
    expect(out).not.toContain('=xyz')
    expect(out).toContain('https://[redacted]@proxy.corp:8443/')
    expect(out).toContain('access_token=[redacted]')
    expect(out).toMatch(/media_[0-9a-f]{4}\.jpg/)
    expect(out).toContain('failed')

    const socks = sanitizeUserMessage('socks5h://bob:hunter2@127.0.0.1:1080')
    expect(socks).not.toContain('bob')
    expect(socks).not.toContain('hunter2')
    expect(socks).toBe('socks5h://[redacted]@127.0.0.1:1080')
  })

  it('redacts UNC paths, Windows drive paths, Unix home/absolute paths, and spaces in filenames', () => {
    const unc = sanitizeUserMessage('Cannot read \\\\fileserver\\private share\\album 1\\secret video.mp4 (os error 5)')
    expect(unc).not.toContain('fileserver')
    expect(unc).not.toContain('private share')
    expect(unc).not.toContain('secret video.mp4')
    expect(unc).toMatch(/media_[0-9a-f]{4}\.mp4/)
    expect(unc).toContain('(os error 5)')

    const uncForward = sanitizeUserMessage('Cannot read //fileserver/private share/secret doc.pdf: denied')
    expect(uncForward).not.toContain('fileserver')
    expect(uncForward).not.toContain('secret doc.pdf')
    expect(uncForward).toMatch(/media_[0-9a-f]{4}\.pdf/)
    expect(uncForward).toContain(': denied')

    const win = sanitizeUserMessage('Failed reading C:\\Users\\Alice\\Pictures\\Summer Trip 2026.heic during scan')
    expect(win).not.toContain('Alice')
    expect(win).not.toContain('Summer Trip 2026.heic')
    expect(win).toMatch(/media_[0-9a-f]{4}\.heic/)
    expect(win).toContain('during scan')

    const winSlash = sanitizeUserMessage('Failed reading C:/Users/Alice/Pictures/no ext file')
    expect(winSlash).not.toContain('Alice')
    expect(winSlash).not.toContain('no ext file')
    expect(winSlash).toMatch(/media_[0-9a-f]{4}/)

    const unixHome = sanitizeUserMessage('Uploaded /home/alice/Pictures/My Holiday Photo.jpg successfully')
    expect(unixHome).not.toContain('alice')
    expect(unixHome).not.toContain('My Holiday Photo.jpg')
    expect(unixHome).toMatch(/media_[0-9a-f]{4}\.jpg/)
    expect(unixHome).toContain('successfully')

    const macUsers = sanitizeUserMessage('Uploaded /Users/bob/Desktop/private notes')
    expect(macUsers).not.toContain('bob')
    expect(macUsers).not.toContain('private notes')
    expect(macUsers).toMatch(/media_[0-9a-f]{4}/)

    const fileUrl = sanitizeUserMessage('Opened file:///home/alice/My%20Album/secret%20pic.png failed')
    expect(fileUrl).not.toContain('alice')
    expect(fileUrl).not.toContain('secret%20pic.png')
    expect(fileUrl).toMatch(/media_[0-9a-f]{4}\.png/)
  })

  it('redacts two paths on the same line separately and anonymizes emails', () => {
    const two = sanitizeUserMessage('Copied /home/alice/a.jpg to /home/bob/b photo.png for alice@example.com')
    expect(two).not.toContain('alice')
    expect(two).not.toContain('bob')
    expect(two).not.toContain('b photo.png')
    expect(two).not.toContain('alice@example.com')
    expect(two).toMatch(/media_[0-9a-f]{4}\.jpg to media_[0-9a-f]{4}\.png for account_[0-9a-f]{4}/)
  })

  it('unconditionally masks all occurrences of fileName even when masked already appears earlier', () => {
    const fileName = 'secret_photo.jpg'
    const masked = anonymizeFileName(fileName)
    const msg = `Path /home/alice/${fileName} failed; retry ${fileName} later`
    const out = sanitizeUserMessage(msg, fileName)
    expect(out).not.toContain('secret_photo.jpg')
    expect(out).not.toContain('alice')
    expect(out).toBe(`Path ${masked} failed; retry ${masked} later`)

    const preMasked = `Previous=${masked}; current=${fileName}`
    const out2 = sanitizeUserMessage(preMasked, fileName)
    expect(out2).not.toContain(fileName)
    expect(out2).toBe(`Previous=${masked}; current=${masked}`)

    const noSemicolon = `Path /home/alice/${fileName} failed retry ${fileName} later`
    const out3 = sanitizeUserMessage(noSemicolon, fileName)
    expect(out3).not.toContain(fileName)
    expect(out3).toBe(`Path ${masked} failed retry ${masked} later`)

    const tarGz = sanitizeUserMessage('Unpacked /home/alice/backup archive.tar.gz (corrupt)')
    expect(tarGz).not.toContain('alice')
    expect(tarGz).not.toContain('archive.tar.gz')
    expect(tarGz).toMatch(/Unpacked media_[0-9a-f]{4}\.gz \(corrupt\)/)
  })

  it('preserves benign MIME types without over-redacting', () => {
    expect(sanitizeUserMessage('Unsupported Content-Type: image/jpeg')).toBe('Unsupported Content-Type: image/jpeg')
  })
})
