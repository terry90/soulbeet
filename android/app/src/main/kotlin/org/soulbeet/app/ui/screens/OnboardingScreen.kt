package org.soulbeet.app.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import org.soulbeet.app.R
import org.soulbeet.app.data.DevicePairingUiState
import org.soulbeet.app.data.FailedSignIn
import org.soulbeet.app.data.NativeOidcUiState
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.data.SignInPlace
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.SignInButton
import org.soulbeet.app.ui.components.SignInMessage
import org.soulbeet.app.ui.components.SignInMessagePlace
import org.soulbeet.app.ui.components.SignInOptionsRow
import org.soulbeet.app.ui.components.SignInStep
import org.soulbeet.app.ui.components.SoulbeetPixelLogo
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.isPublicHttpAddress

private val BrowserFailures = listOf(
    SignInFailure.SsoFailed,
    SignInFailure.SsoDenied,
    SignInFailure.SsoLinkFirst,
    SignInFailure.SsoDisabled,
    SignInFailure.BrowserStopped,
    SignInFailure.DefaultPassword,
)

private val PasswordFailures = listOf(
    SignInFailure.Credentials,
    SignInFailure.DefaultPassword,
    SignInFailure.NeedsHttps,
)

private val KeyFailures = listOf(SignInFailure.Key)

internal val PairingFailures = listOf(
    SignInFailure.CodeIncomplete,
    SignInFailure.CodeRefused,
    SignInFailure.CodeUnreadable,
    SignInFailure.DefaultPasswordToPair,
)

/**
 * The place above a sign-in button: why the last attempt failed, or a warning when [cleartext], or
 * else what [calm] says. A place with no address above it has no [cleartext].
 */
@Composable
internal fun SignInFailurePlace(
    failure: SignInFailure?,
    own: List<SignInFailure>,
    cleartext: Boolean? = null,
    calm: SignInMessage? = null,
) {
    val everywhere = listOf(
        SignInFailure.Address,
        SignInFailure.NoAnswer,
        SignInFailure.Unavailable,
        SignInFailure.Refused,
        SignInFailure.Wait(59),
        SignInFailure.Wait(900),
        SignInFailure.Wait(null),
    )
    val warning = cleartext?.let {
        SignInMessage.Warning(stringResource(R.string.android_onboarding_http_warning))
    }
    SignInMessagePlace(
        shown = failure?.let { SignInMessage.Failure(it.message()) } ?: warning.takeIf { cleartext == true } ?: calm,
        room = (own + everywhere).map { SignInMessage.Failure(it.message()) } + listOfNotNull(warning, calm),
    )
}

@Composable
fun OnboardingScreen(
    initialServerUrl: String,
    connecting: SignInPlace?,
    failed: FailedSignIn?,
    pairingState: DevicePairingUiState = DevicePairingUiState(),
    oidcState: NativeOidcUiState = NativeOidcUiState(),
    hasPendingSharedLink: Boolean = false,
    onServerUrlChanged: (String) -> Unit = {},
    /** The address a failure was about has been changed. */
    onAddressEdited: () -> Unit = {},
    onPairingEdited: () -> Unit = {},
    onRetryOptions: (serverUrl: String) -> Unit = {},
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
    /** Set only when the current account needs a new session. */
    accountName: String? = null,
    onCancel: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current

    val signingBackIn = accountName != null
    var enteredServer by rememberSaveable { mutableStateOf(initialServerUrl) }
    var enteredUsername by rememberSaveable { mutableStateOf("") }
    val serverUrl = if (signingBackIn) initialServerUrl else enteredServer
    val username = accountName ?: enteredUsername
    var password by remember { mutableStateOf("") }
    var showPassword by remember { mutableStateOf(false) }
    var token by remember { mutableStateOf("") }
    var tokenIsBearer by rememberSaveable { mutableStateOf(true) }
    var passwordSectionExpanded by rememberSaveable { mutableStateOf(signingBackIn) }
    var advancedTokenExpanded by rememberSaveable { mutableStateOf(false) }
    var startScannerManual by rememberSaveable { mutableStateOf(false) }
    var answeredAttempt by remember { mutableIntStateOf(failed?.attempt ?: 0) }
    val addressFocus = remember { FocusRequester() }
    val usernameFocus = remember { FocusRequester() }
    val passwordFocus = remember { FocusRequester() }

    LaunchedEffect(serverUrl) {
        val trimmed = serverUrl.trim()
        if (trimmed.length >= 8 && (trimmed.startsWith("http://", true) || trimmed.startsWith("https://", true))) {
            delay(450L)
            onServerUrlChanged(trimmed)
        }
    }

    // The cursor goes to what has to change. A password that a server turned down is never offered again.
    LaunchedEffect(failed) {
        if (failed == null || failed.attempt == answeredAttempt) return@LaunchedEffect
        answeredAttempt = failed.attempt
        if (!failed.failure.answered && !signingBackIn) {
            addressFocus.requestFocusIfPresent()
        } else if (failed.place == SignInPlace.PASSWORD && failed.failure.turnedDown) {
            password = ""
            if (passwordSectionExpanded) passwordFocus.requestFocusIfPresent()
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

    val working = when {
        connecting != null -> connecting
        oidcState.isAwaitingBrowser || oidcState.isExchanging -> SignInPlace.BROWSER
        pairingState.isRedeeming -> SignInPlace.PAIRING
        else -> null
    }
    BackHandler(enabled = signingBackIn) {
        when {
            working != null -> Unit
            pairingState.pendingCleartextConfirm != null -> onDismissCleartextQr()
            pairingState.isSheetOpen -> onDismissQrScanner()
            else -> onCancel()
        }
    }
    fun free(place: SignInPlace) = working == null || working == place
    fun failureAt(place: SignInPlace) = failed?.takeIf { it.place == place }?.failure
    fun signIn() {
        when {
            working != null -> Unit
            username.isBlank() -> usernameFocus.requestFocusIfPresent()
            password.isEmpty() -> passwordFocus.requestFocusIfPresent()
            else -> onConnectPassword(serverUrl, username, password)
        }
    }
    fun connectWithKey() {
        if (working == null && token.isNotBlank()) onConnectToken(serverUrl, token, tokenIsBearer)
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(colors.canvas)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 34.dp),
    ) {
        if (accountName != null) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(accountName, style = type.titleMd, color = colors.textPrimary)
                    Text(initialServerUrl, style = type.bodySm, color = colors.textSecondary)
                }
                IconButton(onClick = onCancel, enabled = working == null) {
                    Icon(Icons.Filled.Close, stringResource(R.string.android_common_cancel), tint = colors.textPrimary)
                }
            }
            Spacer(Modifier.height(8.dp))
            Text(stringResource(R.string.errors_session_expired), style = type.body, color = colors.textPrimary)
        } else {
            SoulbeetPixelLogo(size = 64.dp)
            Spacer(Modifier.height(12.dp))
            Text(
                text = stringResource(R.string.android_onboarding_welcome),
                style = type.display,
                color = colors.textPrimary,
            )
            Spacer(Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.android_onboarding_subtitle),
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }
        Spacer(Modifier.height(24.dp))

        if (hasPendingSharedLink) {
            Surface(
                color = colors.accentSurface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.4f)),
            ) {
                Text(
                    text = stringResource(R.string.android_onboarding_share_pending),
                    style = type.bodySm,
                    color = colors.accentText,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                )
            }
            Spacer(Modifier.height(20.dp))
        }

        // Primary Household Front Door: Scan QR Code + Manual Pairing Code
        OnboardingCard {
            Text(
                text = stringResource(R.string.android_onboarding_link_computer),
                style = type.titleMd,
                color = colors.textPrimary,
            )
            Spacer(Modifier.height(8.dp))
            Text(
                text = stringResource(R.string.android_onboarding_link_instructions),
                style = type.bodySm,
                color = colors.textSecondary,
            )
            Spacer(Modifier.height(16.dp))
            SignInButton(
                label = stringResource(R.string.android_onboarding_scan_qr),
                icon = Icons.Filled.QrCodeScanner,
                enabled = working == null,
                onClick = {
                    startScannerManual = false
                    onOpenQrScanner(false)
                },
            )
            Spacer(Modifier.height(8.dp))
            SignInButton(
                label = stringResource(R.string.android_onboarding_enter_code),
                icon = Icons.Filled.Keyboard,
                enabled = working == null,
                filled = false,
                onClick = {
                    startScannerManual = true
                    onOpenQrScanner(true)
                },
            )
        }
        Spacer(Modifier.height(20.dp))

        // Direct Server & SSO Sign-In Card
        OnboardingCard {
            Text(
                text = stringResource(R.string.android_onboarding_sign_in_address),
                style = type.titleMd,
                color = colors.textPrimary,
            )
            Spacer(Modifier.height(8.dp))
            SignInStep {
                OutlinedTextField(
                    value = serverUrl,
                    onValueChange = {
                        // What was said about another address does not hold for this one.
                        if (it != serverUrl) onAddressEdited()
                        enteredServer = it
                    },
                    readOnly = signingBackIn || working != null,
                    label = { Text(stringResource(R.string.android_onboarding_server_address)) },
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
                    modifier = Modifier
                        .fillMaxWidth()
                        .focusRequester(addressFocus),
                )
                SignInFailurePlace(
                    failure = failureAt(SignInPlace.BROWSER),
                    own = BrowserFailures,
                    cleartext = isCleartextNonPrivateUrl(serverUrl),
                    calm = SignInMessage.Hint(stringResource(R.string.android_onboarding_browser_hint)),
                )

                // What the server said about itself, only while its address stands above.
                val server = runCatching { SoulbeetApiClient.normalizeBaseUrl(serverUrl) }.getOrNull()
                val options = oidcState.takeIf { it.probedServerUrl == server }
                val provider = options?.ssoProviderName
                val waiting = stringResource(R.string.android_onboarding_waiting_browser)
                val finishing = stringResource(R.string.android_onboarding_finishing_signin)
                SignInButton(
                    label = if (provider != null) {
                        stringResource(R.string.android_onboarding_continue_sso, provider)
                    } else {
                        stringResource(R.string.android_onboarding_signin_browser)
                    },
                    icon = Icons.Filled.Key,
                    workingLabels = listOf(waiting, finishing),
                    working = when {
                        working != SignInPlace.BROWSER -> null
                        oidcState.isAwaitingBrowser -> waiting
                        else -> finishing
                    },
                    failed = failureAt(SignInPlace.BROWSER) != null,
                    enabled = free(SignInPlace.BROWSER) && serverUrl.isNotBlank(),
                    filled = false,
                    accent = colors.leafText.takeIf { provider != null },
                    onClick = { onStartSsoSignIn(serverUrl) },
                )
                SignInOptionsRow(
                    loading = options?.isProbingOptions == true,
                    failed = options?.optionsFailed == true,
                    onRetry = { onRetryOptions(serverUrl) },
                )
            }
            HorizontalDivider(color = colors.borderSubtle)

            // Secondary collapsible Password Sign-In section
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .clip(SoulbeetShapes.sm)
                    .clickable(role = Role.Button) { passwordSectionExpanded = !passwordSectionExpanded },
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(R.string.android_onboarding_signin_password),
                    style = type.bodySm,
                    color = colors.textSecondary,
                    modifier = Modifier.weight(1f),
                )
                Icon(
                    imageVector = if (passwordSectionExpanded) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore,
                    contentDescription = if (passwordSectionExpanded) {
                        stringResource(R.string.android_onboarding_collapse_pw_cd)
                    } else {
                        stringResource(R.string.android_onboarding_expand_pw_cd)
                    },
                    tint = colors.textMuted,
                    // The chevron ends 6 dp inside its icon.
                    modifier = Modifier.offset(x = 6.dp),
                )
            }

            val signingIn = stringResource(R.string.auth_signing_in)
            AnimatedVisibility(visible = passwordSectionExpanded) {
                Column {
                    OutlinedTextField(
                        value = username,
                        onValueChange = { enteredUsername = it },
                        readOnly = signingBackIn || working != null,
                        label = { Text(stringResource(R.string.android_onboarding_username)) },
                        singleLine = true,
                        colors = fieldColors,
                        shape = SoulbeetShapes.sm,
                        keyboardOptions = KeyboardOptions(
                            capitalization = KeyboardCapitalization.None,
                            autoCorrectEnabled = false,
                            imeAction = ImeAction.Next,
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .focusRequester(usernameFocus),
                    )
                    Spacer(Modifier.height(8.dp))
                    SignInStep {
                        OutlinedTextField(
                            value = password,
                            onValueChange = { password = it },
                            readOnly = working != null,
                            label = { Text(stringResource(R.string.android_onboarding_password)) },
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
                                            stringResource(R.string.android_onboarding_hide_pw_cd)
                                        } else {
                                            stringResource(R.string.android_onboarding_show_pw_cd)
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
                            keyboardActions = KeyboardActions(onDone = { signIn() }),
                            modifier = Modifier
                                .fillMaxWidth()
                                .focusRequester(passwordFocus),
                        )
                        SignInFailurePlace(failure = failureAt(SignInPlace.PASSWORD), own = PasswordFailures)
                        SignInButton(
                            label = stringResource(R.string.android_onboarding_sign_in),
                            workingLabels = listOf(signingIn),
                            working = signingIn.takeIf { working == SignInPlace.PASSWORD },
                            failed = failureAt(SignInPlace.PASSWORD) != null,
                            enabled = free(SignInPlace.PASSWORD),
                            onClick = ::signIn,
                        )
                    }

                    Box(
                        modifier = Modifier
                            .align(Alignment.End)
                            .heightIn(min = 48.dp)
                            .clip(SoulbeetShapes.sm)
                            .clickable(role = Role.Button) { advancedTokenExpanded = !advancedTokenExpanded },
                        contentAlignment = Alignment.CenterEnd,
                    ) {
                        Text(
                            text = if (advancedTokenExpanded) {
                                stringResource(R.string.android_onboarding_hide_key)
                            } else {
                                stringResource(R.string.android_onboarding_use_key)
                            },
                            style = type.bodySm,
                            color = colors.textMuted,
                        )
                    }

                    AnimatedVisibility(visible = advancedTokenExpanded) {
                        val accessKeyLabel = stringResource(R.string.android_onboarding_access_key)
                        val sessionCookieLabel = stringResource(R.string.android_onboarding_session_cookie)
                        Column {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                listOf(true to accessKeyLabel, false to sessionCookieLabel).forEach { (isBearerOpt, label) ->
                                    val selected = tokenIsBearer == isBearerOpt
                                    Surface(
                                        onClick = { if (working == null) tokenIsBearer = isBearerOpt },
                                        color = if (selected) colors.leafSurface else colors.surfaceLow,
                                        shape = SoulbeetShapes.full,
                                        border = BorderStroke(
                                            1.dp,
                                            if (selected) colors.leafText.copy(alpha = 0.5f) else colors.borderSubtle,
                                        ),
                                        modifier = Modifier
                                            .weight(1f)
                                            .heightIn(min = 48.dp),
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
                            Spacer(Modifier.height(8.dp))
                            SignInStep {
                                OutlinedTextField(
                                    value = token,
                                    onValueChange = { token = it },
                                    readOnly = working != null,
                                    label = { Text(if (tokenIsBearer) accessKeyLabel else sessionCookieLabel) },
                                    singleLine = true,
                                    colors = fieldColors,
                                    shape = SoulbeetShapes.sm,
                                    keyboardOptions = KeyboardOptions(
                                        capitalization = KeyboardCapitalization.None,
                                        autoCorrectEnabled = false,
                                        imeAction = ImeAction.Done,
                                    ),
                                    keyboardActions = KeyboardActions(onDone = { connectWithKey() }),
                                    modifier = Modifier.fillMaxWidth(),
                                )
                                SignInFailurePlace(failure = failureAt(SignInPlace.KEY), own = KeyFailures)
                                SignInButton(
                                    label = stringResource(R.string.android_onboarding_connect_with_key),
                                    workingLabels = listOf(signingIn),
                                    working = signingIn.takeIf { working == SignInPlace.KEY },
                                    failed = failureAt(SignInPlace.KEY) != null,
                                    enabled = free(SignInPlace.KEY) && token.isNotBlank(),
                                    filled = false,
                                    onClick = ::connectWithKey,
                                )
                            }
                        }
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
            serverLocked = signingBackIn,
            onDismiss = onDismissQrScanner,
            onQrScanned = onQrScanned,
            onSubmitManualCode = onRedeemManualCode,
            onConfirmCleartextQr = onConfirmCleartextQr,
            onDismissCleartextQr = onDismissCleartextQr,
            onEdited = onPairingEdited,
        )
    }
}

@Composable
private fun OnboardingCard(content: @Composable ColumnScope.() -> Unit) {
    val colors = LocalSoulbeetColors.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.lg,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(16.dp),
            content = content,
        )
    }
}

/** The rule of the server and all other clients, once a host is typed. */
internal fun isCleartextNonPrivateUrl(rawUrl: String): Boolean {
    val typed = rawUrl.trim()
    return typed.startsWith(HTTP, ignoreCase = true) && typed.length > HTTP.length && isPublicHttpAddress(typed)
}

private const val HTTP = "http://"
