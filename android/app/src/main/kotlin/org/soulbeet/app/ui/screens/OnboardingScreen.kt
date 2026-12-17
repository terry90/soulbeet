package org.soulbeet.app.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.soulbeet.app.data.DevicePairingUiState
import org.soulbeet.app.data.NativeOidcUiState
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.SoulbeetPixelLogo
import java.net.URI
import java.util.Locale

@Composable
fun OnboardingScreen(
    initialServerUrl: String,
    isConnecting: Boolean,
    errorMessage: String?,
    pairingState: DevicePairingUiState = DevicePairingUiState(),
    oidcState: NativeOidcUiState = NativeOidcUiState(),
    hasPendingSharedLink: Boolean = false,
    onServerUrlChanged: (String) -> Unit = {},
    onOpenQrScanner: (startManual: Boolean) -> Unit = {},
    onDismissQrScanner: () -> Unit = {},
    onQrScanned: (String) -> Unit = {},
    onRedeemManualCode: (serverUrl: String, code: String) -> Unit = { _, _ -> },
    onConfirmCleartextQr: () -> Unit = {},
    onDismissCleartextQr: () -> Unit = {},
    onStartSsoSignIn: (serverUrl: String) -> Unit = {},
    onConnectPassword: (serverUrl: String, username: String, password: String) -> Unit,
    onConnectToken: (serverUrl: String, token: String, isBearer: Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current

    var serverUrl by rememberSaveable { mutableStateOf(initialServerUrl) }
    var username by rememberSaveable { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var showPassword by remember { mutableStateOf(false) }
    var token by remember { mutableStateOf("") }
    var tokenIsBearer by rememberSaveable { mutableStateOf(true) }
    var passwordSectionExpanded by rememberSaveable { mutableStateOf(false) }
    var advancedTokenExpanded by rememberSaveable { mutableStateOf(false) }
    var startScannerManual by rememberSaveable { mutableStateOf(false) }

    LaunchedEffect(serverUrl) {
        val trimmed = serverUrl.trim()
        if (trimmed.length >= 8 && (trimmed.startsWith("http://", true) || trimmed.startsWith("https://", true))) {
            delay(450L)
            onServerUrlChanged(trimmed)
        }
    }

    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedBorderColor = colors.leafSolid,
        unfocusedBorderColor = colors.borderDefault,
        focusedTextColor = colors.textPrimary,
        unfocusedTextColor = colors.textPrimary,
        focusedContainerColor = colors.surfaceLow,
        unfocusedContainerColor = colors.surfaceLow,
        focusedLabelColor = colors.leafText,
        unfocusedLabelColor = colors.textMuted,
        cursorColor = colors.leafSolid,
    )

    val combinedError = errorMessage?.takeIf { it.isNotBlank() }
        ?: oidcState.error?.takeIf { it.isNotBlank() }
    val busy = isConnecting || oidcState.isExchanging || pairingState.isRedeeming

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(colors.canvas)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 24.dp, vertical = 28.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        Spacer(modifier = Modifier.height(6.dp))

        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            SoulbeetPixelLogo(size = 64.dp)
            Text(
                text = "Welcome to Soulbeet",
                style = type.display,
                color = colors.textPrimary,
            )
            Text(
                text = "Connect to your home music server to play your songs and save favorites for offline listening.",
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }

        if (hasPendingSharedLink) {
            Surface(
                color = colors.accentSurface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.4f)),
            ) {
                Text(
                    text = "Sign in to open the music link you just shared.",
                    style = type.bodySm,
                    color = colors.accentText,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                )
            }
        }

        // Primary Household Front Door: Scan QR Code + Manual Pairing Code
        Surface(
            color = colors.surface,
            shape = SoulbeetShapes.lg,
            border = BorderStroke(1.dp, colors.borderSubtle),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    text = "Link from Your Computer",
                    style = type.titleMd,
                    color = colors.textPrimary,
                )
                Text(
                    text = "Open Settings > Account & Apps on your computer and choose Link a Device.",
                    style = type.bodySm,
                    color = colors.textSecondary,
                )

                Button(
                    onClick = {
                        startScannerManual = false
                        onOpenQrScanner(false)
                    },
                    enabled = !busy,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.leafSolid,
                        contentColor = colors.leafInk,
                    ),
                    shape = SoulbeetShapes.full,
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.QrCodeScanner,
                        contentDescription = null,
                        modifier = Modifier.size(20.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(text = "Scan QR Code", style = type.body)
                }

                OutlinedButton(
                    onClick = {
                        startScannerManual = true
                        onOpenQrScanner(true)
                    },
                    enabled = !busy,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Keyboard,
                        contentDescription = null,
                        tint = colors.textPrimary,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(
                        text = "Enter Pairing Code",
                        style = type.bodySm,
                        color = colors.textPrimary,
                    )
                }
            }
        }

        // Direct Server & SSO Sign-In Card
        Surface(
            color = colors.surface,
            shape = SoulbeetShapes.lg,
            border = BorderStroke(1.dp, colors.borderSubtle),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Text(
                    text = "Sign in with Server Address",
                    style = type.titleMd,
                    color = colors.textPrimary,
                )

                OutlinedTextField(
                    value = serverUrl,
                    onValueChange = { serverUrl = it },
                    label = { Text("Server Address") },
                    placeholder = { Text("https://music.example.com", color = colors.textDisabled) },
                    singleLine = true,
                    colors = fieldColors,
                    shape = SoulbeetShapes.sm,
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Uri,
                        imeAction = ImeAction.Done,
                    ),
                    modifier = Modifier.fillMaxWidth(),
                )

                if (isCleartextNonPrivateUrl(serverUrl)) {
                    Surface(
                        color = colors.goldSurface,
                        shape = SoulbeetShapes.sm,
                        border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.45f)),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Warning,
                                contentDescription = null,
                                tint = colors.gold,
                                modifier = Modifier.size(16.dp),
                            )
                            Text(
                                text = "Unencrypted HTTP address outside your local network. Prefer HTTPS when connecting remotely.",
                                style = type.bodySm,
                                color = colors.gold,
                            )
                        }
                    }
                }

                // Native SSO button: highlighted automatically when server advertises SSO,
                // or available once a server URL is entered.
                val ssoProvider = oidcState.ssoProviderName
                val showSsoButton = !ssoProvider.isNullOrBlank() || serverUrl.trim().startsWith("http", true)
                if (showSsoButton) {
                    OutlinedButton(
                        onClick = { onStartSsoSignIn(serverUrl) },
                        enabled = !busy && !oidcState.isAwaitingBrowser && serverUrl.isNotBlank(),
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(
                            1.dp,
                            if (!ssoProvider.isNullOrBlank()) colors.leafText.copy(alpha = 0.55f) else colors.borderDefault,
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 50.dp),
                    ) {
                        if (oidcState.isAwaitingBrowser || oidcState.isExchanging) {
                            CircularProgressIndicator(
                                color = colors.leafText,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(Modifier.width(8.dp))
                            Text(
                                text = if (oidcState.isExchanging) "Finishing sign-in..." else "Waiting for browser...",
                                style = type.bodySm,
                                color = colors.textPrimary,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Filled.Key,
                                contentDescription = null,
                                tint = if (!ssoProvider.isNullOrBlank()) colors.leafText else colors.textSecondary,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(Modifier.width(8.dp))
                            Text(
                                text = if (!ssoProvider.isNullOrBlank()) {
                                    "Continue with $ssoProvider"
                                } else {
                                    "Sign in with Browser"
                                },
                                style = type.body,
                                color = if (!ssoProvider.isNullOrBlank()) colors.leafText else colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }

                HorizontalDivider(color = colors.borderSubtle)

                // Secondary collapsible Password Sign-In section
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 44.dp)
                        .clip(SoulbeetShapes.sm)
                        .clickable { passwordSectionExpanded = !passwordSectionExpanded }
                        .padding(vertical = 4.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "Sign in with password",
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                    Icon(
                        imageVector = if (passwordSectionExpanded) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore,
                        contentDescription = if (passwordSectionExpanded) "Collapse password sign-in" else "Expand password sign-in",
                        tint = colors.textMuted,
                    )
                }

                AnimatedVisibility(visible = passwordSectionExpanded) {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        OutlinedTextField(
                            value = username,
                            onValueChange = { username = it },
                            label = { Text("Username") },
                            singleLine = true,
                            colors = fieldColors,
                            shape = SoulbeetShapes.sm,
                            keyboardOptions = KeyboardOptions(
                                capitalization = KeyboardCapitalization.None,
                                autoCorrectEnabled = false,
                                imeAction = ImeAction.Next,
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        )
                        OutlinedTextField(
                            value = password,
                            onValueChange = { password = it },
                            label = { Text("Password") },
                            singleLine = true,
                            visualTransformation = if (showPassword) {
                                VisualTransformation.None
                            } else {
                                PasswordVisualTransformation()
                            },
                            trailingIcon = {
                                IconButton(onClick = { showPassword = !showPassword }) {
                                    Icon(
                                        imageVector = if (showPassword) {
                                            Icons.Filled.VisibilityOff
                                        } else {
                                            Icons.Filled.Visibility
                                        },
                                        contentDescription = if (showPassword) {
                                            "Hide password"
                                        } else {
                                            "Show password"
                                        },
                                        tint = colors.textMuted,
                                    )
                                }
                            },
                            colors = fieldColors,
                            shape = SoulbeetShapes.sm,
                            keyboardOptions = KeyboardOptions(
                                capitalization = KeyboardCapitalization.None,
                                autoCorrectEnabled = false,
                                keyboardType = KeyboardType.Password,
                                imeAction = ImeAction.Done,
                            ),
                            keyboardActions = KeyboardActions(
                                onDone = { onConnectPassword(serverUrl, username, password) },
                            ),
                            modifier = Modifier.fillMaxWidth(),
                        )

                        Button(
                            onClick = { onConnectPassword(serverUrl, username, password) },
                            enabled = !busy && serverUrl.isNotBlank() && username.isNotBlank() && password.isNotEmpty(),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = colors.leafSolid,
                                contentColor = colors.leafInk,
                            ),
                            shape = SoulbeetShapes.full,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp),
                        ) {
                            if (isConnecting) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(20.dp),
                                    strokeWidth = 2.dp,
                                    color = colors.leafInk,
                                )
                            } else {
                                Text(text = "Sign In", style = type.body)
                            }
                        }

                        TextButton(
                            onClick = { advancedTokenExpanded = !advancedTokenExpanded },
                            modifier = Modifier.align(Alignment.End),
                        ) {
                            Text(
                                text = if (advancedTokenExpanded) "Hide manual access key" else "Use manual access key",
                                style = type.bodySm,
                                color = colors.textMuted,
                            )
                        }

                        AnimatedVisibility(visible = advancedTokenExpanded) {
                            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    listOf(true to "Access Key", false to "Session Cookie").forEach { (isBearerOpt, label) ->
                                        val selected = tokenIsBearer == isBearerOpt
                                        Surface(
                                            onClick = { tokenIsBearer = isBearerOpt },
                                            color = if (selected) colors.leafSurface else colors.surfaceLow,
                                            shape = SoulbeetShapes.full,
                                            border = BorderStroke(
                                                1.dp,
                                                if (selected) colors.leafText.copy(alpha = 0.5f) else colors.borderSubtle,
                                            ),
                                            modifier = Modifier
                                                .weight(1f)
                                                .heightIn(min = 44.dp),
                                        ) {
                                            Box(
                                                contentAlignment = Alignment.Center,
                                                modifier = Modifier.padding(horizontal = 10.dp),
                                            ) {
                                                Text(
                                                    text = label,
                                                    style = type.monoXs,
                                                    color = if (selected) colors.leafText else colors.textSecondary,
                                                )
                                            }
                                        }
                                    }
                                }

                                OutlinedTextField(
                                    value = token,
                                    onValueChange = { token = it },
                                    label = { Text(if (tokenIsBearer) "Access Key" else "Session Cookie") },
                                    singleLine = true,
                                    colors = fieldColors,
                                    shape = SoulbeetShapes.sm,
                                    keyboardOptions = KeyboardOptions(
                                        capitalization = KeyboardCapitalization.None,
                                        autoCorrectEnabled = false,
                                        imeAction = ImeAction.Done,
                                    ),
                                    keyboardActions = KeyboardActions(
                                        onDone = { onConnectToken(serverUrl, token, tokenIsBearer) },
                                    ),
                                    modifier = Modifier.fillMaxWidth(),
                                )

                                OutlinedButton(
                                    onClick = { onConnectToken(serverUrl, token, tokenIsBearer) },
                                    enabled = !busy && serverUrl.isNotBlank() && token.isNotBlank(),
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.borderDefault),
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = 48.dp),
                                ) {
                                    Text("Connect with Key", style = type.bodySm, color = colors.textPrimary)
                                }
                            }
                        }
                    }
                }

                if (!combinedError.isNullOrBlank()) {
                    Surface(
                        color = colors.crimsonSurface,
                        shape = SoulbeetShapes.sm,
                    ) {
                        Text(
                            text = combinedError,
                            style = type.bodySm,
                            color = colors.crimsonText,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(12.dp),
                        )
                    }
                }
            }
        }
    }

    if (pairingState.isSheetOpen) {
        QrScannerSheet(
            pairingState = pairingState,
            initialServerUrl = serverUrl,
            startInManualMode = startScannerManual,
            onDismiss = onDismissQrScanner,
            onQrScanned = onQrScanned,
            onSubmitManualCode = onRedeemManualCode,
            onConfirmCleartextQr = onConfirmCleartextQr,
            onDismissCleartextQr = onDismissCleartextQr,
        )
    }
}

internal fun isCleartextNonPrivateUrl(rawUrl: String): Boolean {
    val trimmed = rawUrl.trim()
    if (!trimmed.startsWith("http://", ignoreCase = true)) return false
    val host = runCatching { URI(trimmed).host }
        .getOrNull()
        ?.trim()
        ?.trimStart('[')
        ?.trimEnd(']')
        ?.lowercase(Locale.ROOT)
        ?: trimmed.substring(7)
            .substringBefore('/')
            .substringBefore('?')
            .substringBefore('#')
            .substringAfterLast('@')
            .let { authority ->
                if (authority.startsWith("[")) {
                    authority.substringAfter('[').substringBefore(']')
                } else {
                    authority.substringBefore(':')
                }
            }
            .trim()
            .lowercase(Locale.ROOT)
    if (host.isEmpty()) return false
    if (host == "localhost" ||
        host == "::1" ||
        host.endsWith(".local") ||
        host.endsWith(".lan") ||
        host.endsWith(".home") ||
        host.endsWith(".internal") ||
        host.endsWith(".ts.net")
    ) {
        return false
    }
    val ipv4 = parseStrictIpv4Octets(host)
    if (ipv4 != null) {
        val (o0, o1) = ipv4[0] to ipv4[1]
        val isPrivateIpv4 = o0 == 10 ||
            o0 == 127 ||
            (o0 == 192 && o1 == 168) ||
            (o0 == 172 && o1 in 16..31) ||
            (o0 == 100 && o1 in 64..127)
        if (isPrivateIpv4) {
            return false
        }
    }
    return true
}

private fun parseStrictIpv4Octets(host: String): IntArray? {
    val parts = host.split('.')
    if (parts.size != 4) return null
    val octets = IntArray(4)
    for (i in 0..3) {
        val part = parts[i]
        if (part.isEmpty() || part.length > 3 || !part.all { it in '0'..'9' }) return null
        val value = part.toIntOrNull() ?: return null
        if (value !in 0..255) return null
        octets[i] = value
    }
    return octets
}
