package org.soulbeet.app.data

import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import java.util.Locale

/**
 * Returns true when both URLs use `http` or `https`, contain no userinfo, share the exact same
 * origin (scheme, canonical lowercased host, and effective port), and [targetUrl] points to
 * `<server_base_path>/api/navidrome-proxy` (exact or followed by `/`) without path traversal or
 * encoded separator sequences (`..`, `%2e`, `%2f`, `%5c`, `\`).
 *
 * Matches `client_core::subsonic::is_soulbeet_proxy_url`.
 */
internal fun isSoulbeetProxyUrl(targetUrl: String, serverBaseUrl: String): Boolean {
    val rawTarget = targetUrl.trim()
    val rawBase = serverBaseUrl.trim()
    val target = rawTarget.toHttpUrlOrNull() ?: return false
    val base = rawBase.toHttpUrlOrNull() ?: return false
    if (target.scheme != "http" && target.scheme != "https") return false
    if (base.scheme != "http" && base.scheme != "https") return false
    if (target.encodedUsername.isNotEmpty() || target.encodedPassword.isNotEmpty()) return false
    if (base.encodedUsername.isNotEmpty() || base.encodedPassword.isNotEmpty()) return false
    if (extractRawAuthority(rawTarget).contains('@') || extractRawAuthority(rawBase).contains('@')) {
        return false
    }
    if (target.scheme != base.scheme || target.host != base.host || target.port != base.port) {
        return false
    }
    val rawTargetPath = extractRawPath(rawTarget)
    val lowerRawTargetPath = rawTargetPath.lowercase(Locale.ROOT)
    if (
        rawTargetPath.contains('\\') ||
        rawTargetPath.split('/').any { it == ".." } ||
        lowerRawTargetPath.contains("%2e") ||
        lowerRawTargetPath.contains("%2f") ||
        lowerRawTargetPath.contains("%5c")
    ) {
        return false
    }
    val targetPath = target.encodedPath
    val lowerTargetPath = targetPath.lowercase(Locale.ROOT)
    if (
        lowerTargetPath.contains("%2e") ||
        lowerTargetPath.contains("%2f") ||
        lowerTargetPath.contains("%5c")
    ) {
        return false
    }
    val basePath = base.encodedPath.trimEnd('/')
    val expectedPrefix = "$basePath/api/navidrome-proxy"
    return targetPath == expectedPrefix || targetPath.startsWith("$expectedPrefix/")
}

private fun extractRawAuthority(rawUrl: String): String {
    val schemeEnd = rawUrl.indexOf("://")
    if (schemeEnd < 0) return ""
    val authorityStart = schemeEnd + 3
    val end = rawUrl.indexOfAny(charArrayOf('/', '\\', '?', '#'), startIndex = authorityStart)
    return if (end < 0) rawUrl.substring(authorityStart) else rawUrl.substring(authorityStart, end)
}

private fun extractRawPath(rawUrl: String): String {
    val schemeEnd = rawUrl.indexOf("://")
    if (schemeEnd < 0) return ""
    val authorityStart = schemeEnd + 3
    val queryOrFrag = rawUrl.indexOfAny(charArrayOf('?', '#'), startIndex = authorityStart)
    val pathStart = rawUrl.indexOfAny(charArrayOf('/', '\\'), startIndex = authorityStart)
    if (pathStart < 0 || (queryOrFrag in 0 until pathStart)) return "/"
    return if (queryOrFrag < 0) {
        rawUrl.substring(pathStart)
    } else {
        rawUrl.substring(pathStart, queryOrFrag)
    }
}
