package org.soulbeet.media

import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import java.util.Locale

/**
 * Returns true when both URLs use `http` or `https`, contain no userinfo, share the exact same
 * origin (scheme, canonical lowercased host, and effective port), and [targetUrl] points to
 * `<server_base_path>/api/navidrome-proxy` (exact or followed by `/`) without encoded separator
 * sequences (`%2e`, `%2f`, `%5c`). The parsed URL is checked, so dot segments are resolved first.
 *
 * Matches `client_core::subsonic::is_soulbeet_proxy_url`: both run the cases in
 * `lib/client-core/src/fixtures/soulbeet_proxy_url_cases.tsv`.
 */
fun isSoulbeetProxyUrl(targetUrl: String, serverBaseUrl: String): Boolean {
    val target = targetUrl.trim().toHttpUrlOrNull() ?: return false
    val base = serverBaseUrl.trim().toHttpUrlOrNull() ?: return false
    if (target.scheme != "http" && target.scheme != "https") return false
    if (base.scheme != "http" && base.scheme != "https") return false
    if (target.encodedUsername.isNotEmpty() || target.encodedPassword.isNotEmpty()) return false
    if (base.encodedUsername.isNotEmpty() || base.encodedPassword.isNotEmpty()) return false
    if (target.scheme != base.scheme || target.host != base.host || target.port != base.port) {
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
