package org.soulbeet.app.tv

import org.soulbeet.app.ui.components.requestFocusIfPresent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.automirrored.outlined.Backspace
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.key.utf16CodePoint
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.R
import org.soulbeet.app.data.DevicePairingController.Companion.CROCKFORD_ALPHABET
import org.soulbeet.app.data.DevicePairingController.Companion.MANUAL_CODE_LEN
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.screens.isCleartextNonPrivateUrl

@Composable
internal fun TvPairing(viewModel: MainViewModel, state: AppUiState) {
    val pairing by viewModel.pairingState.collectAsStateWithLifecycle()
    TvPairingContent(
        busy = pairing.isRedeeming || state.connecting != null || state.isCompletingInitialSync,
        failure = pairing.failure,
        codeSpent = pairing.codeSpent,
        onEdited = viewModel::forgetPairingFailure,
        onLink = viewModel::redeemManualPairingCode,
        recovery = if (state.signingBackIn) {
            TvRecovery(state.config.serverUrl, state.config.username, viewModel::cancelSignInAgain)
        } else null,
    )
}

internal fun tvServerAddress(raw: String): String? {
    val value = raw.trim()
    val url = if ("://" in value) value else "https://$value"
    val authority = url.substringAfter("://").substringBefore('/')
    if (authority.isBlank() || authority.endsWith(':') || '\\' in url || url.any(Char::isISOControl)) return null
    val parsed = url.toHttpUrlOrNull() ?: return null
    if (parsed.username.isNotEmpty() || parsed.password.isNotEmpty() ||
        parsed.query != null || parsed.fragment != null
    ) return null
    return parsed.toString().trimEnd('/')
}

/** A new code for this account, without changing servers or disconnecting. */
internal class TvRecovery(val server: String, val username: String, val cancel: () -> Unit)

@Composable
internal fun TvPairingContent(
    busy: Boolean,
    failure: SignInFailure?,
    codeSpent: Boolean,
    /** The code a failure was about is another one now. */
    onEdited: () -> Unit,
    onLink: (String, String) -> Unit,
    recovery: TvRecovery? = null,
) {
    var address by rememberSaveable { mutableStateOf("") }
    var enteringCode by rememberSaveable { mutableStateOf(false) }
    var attempted by rememberSaveable { mutableStateOf(false) }
    BackHandler(enabled = recovery != null || enteringCode && !busy) {
        if (recovery != null) {
            if (!busy) recovery.cancel()
        } else {
            attempted = false
            enteringCode = false
        }
    }
    BoxWithConstraints(
        Modifier.fillMaxSize().imePadding().padding(top = 58.dp, bottom = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        val compact = maxWidth < 830.dp || maxHeight < 380.dp || LocalDensity.current.fontScale > 1.15f
        val colors = LocalSoulbeetColors.current
        val type = LocalSoulbeetTypography.current
        val large = if (compact) type.titleLg else type.display.copy(fontSize = 40.sp, lineHeight = 44.sp)
        val body = if (compact) type.body else type.body.copy(fontSize = 19.sp, lineHeight = 27.sp)
        val gap = if (compact) 10.dp else 22.dp
        when {
            recovery == null && !enteringCode -> ServerAddress(
                address = address,
                compact = compact,
                onEdit = { address = it },
                onContinue = {
                    address = it
                    enteringCode = true
                },
            )
            else -> {
                Row(
                    Modifier.padding(horizontal = maxWidth * 0.054f).verticalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(if (compact) 24.dp else 60.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(gap)) {
                        Text(stringResource(R.string.android_tv_link_title), color = colors.textPrimary, style = large)
                        if (recovery != null) {
                            Text(
                                listOf(recovery.username, recovery.server).filter { it.isNotBlank() }.joinToString(" · "),
                                color = colors.textPrimary,
                                style = body,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        if (compact) {
                            Text(stringResource(R.string.android_onboarding_link_instructions), color = colors.textSecondary, style = body)
                        } else {
                            Text(stringResource(R.string.android_tv_link_steps), color = colors.textSecondary, style = body)
                            Text(stringResource(R.string.android_tv_link_code), color = colors.textSecondary, style = body)
                        }
                        LinkStatus(busy = busy, failure = failure.takeIf { attempted })
                    }
                    TvPairingKeypad(
                        modifier = Modifier.weight(1.12f),
                        compact = compact,
                        busy = busy,
                        failure = failure.takeIf { attempted },
                        codeSpent = codeSpent,
                        onEdit = {
                            attempted = false
                            onEdited()
                        },
                        onSubmit = { code ->
                            attempted = true
                            onLink(recovery?.server ?: address, code)
                        },
                    )
                }
            }
        }
    }
}

/** How long a code lasts, how the linking goes or why it failed, all in the room of the longest. */
@Composable
private fun LinkStatus(busy: Boolean, failure: SignInFailure?) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.body
    val expiry = stringResource(R.string.android_tv_link_expiry)
    val failures = listOf(
        SignInFailure.CodeRefused,
        SignInFailure.NoAnswer,
        SignInFailure.Unavailable,
        SignInFailure.Refused,
        SignInFailure.DefaultPasswordToPair,
        SignInFailure.Wait(59),
        SignInFailure.Wait(900),
        SignInFailure.Wait(null),
    )
    val loading = stringResource(R.string.android_common_loading)
    val (showing, ink) = when {
        busy -> loading to colors.textPrimary
        failure != null -> failure.message() to colors.crimsonText
        else -> expiry to colors.textSecondary
    }
    CompositionLocalProvider(LocalContentColor provides colors.leafSolid) {
        ChangingWords(
            words = failures.map { it.message() } + expiry,
            showing = showing,
            working = loading,
            style = style.copy(color = ink),
            contentAlignment = Alignment.TopStart,
            modifier = Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
        )
    }
}

@Composable
private fun ServerAddress(
    address: String,
    compact: Boolean,
    onEdit: (String) -> Unit,
    onContinue: (String) -> Unit,
) {
    val type = LocalSoulbeetTypography.current
    val colors = LocalSoulbeetColors.current
    val keyboard = LocalSoftwareKeyboardController.current
    val field = remember { FocusRequester() }
    val next = remember { FocusRequester() }
    var invalid by remember { mutableStateOf(false) }
    fun advance() {
        val server = tvServerAddress(address)
        invalid = server == null
        if (server != null) {
            keyboard?.hide()
            onContinue(server)
        } else {
            field.requestFocusIfPresent()
        }
    }
    LaunchedEffect(Unit) { field.requestFocusIfPresent() }
    Column(
        Modifier.widthIn(max = 550.dp).verticalScroll(rememberScrollState()).padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(if (compact) 12.dp else 22.dp),
    ) {
        Text(
            stringResource(R.string.android_tv_sign_in),
            color = colors.textPrimary,
            style = if (compact) type.titleLg else type.display.copy(fontSize = 40.sp, lineHeight = 44.sp),
            textAlign = TextAlign.Center,
        )
        Text(
            stringResource(R.string.android_tv_server_hint),
            color = colors.textSecondary,
            style = if (compact) type.body else type.body.copy(fontSize = 19.sp, lineHeight = 27.sp),
            textAlign = TextAlign.Center,
        )
        val label = stringResource(R.string.android_qr_server_label)
        OutlinedTextField(
            value = address,
            onValueChange = {
                onEdit(it)
                invalid = false
            },
            modifier = Modifier.fillMaxWidth().focusRequester(field)
                .semantics { contentDescription = label }
                .onPreviewKeyEvent {
                    if (it.key != Key.DirectionDown || it.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                    keyboard?.hide()
                    next.requestFocusIfPresent()
                    true
                },
            singleLine = true,
            textStyle = type.titleMd,
            placeholder = { Text("https://music.example.com", color = colors.textSecondary, style = type.titleMd) },
            isError = invalid,
            shape = SoulbeetShapes.sm,
            colors = OutlinedTextFieldDefaults.colors(
                focusedContainerColor = colors.surfaceHigh,
                unfocusedContainerColor = colors.surfaceHigh,
                focusedBorderColor = colors.leafText,
                focusedTextColor = colors.textPrimary,
                unfocusedTextColor = colors.textPrimary,
            ),
            keyboardOptions = KeyboardOptions(
                keyboardType = KeyboardType.Uri,
                autoCorrectEnabled = false,
                imeAction = ImeAction.Next,
            ),
            keyboardActions = KeyboardActions(onNext = { advance() }),
        )
        val invalidAddress = stringResource(R.string.android_tv_invalid_address)
        val httpWarning = stringResource(R.string.android_onboarding_http_warning)
        ChangingWords(
            words = listOf(invalidAddress, httpWarning),
            showing = when {
                invalid -> invalidAddress
                isCleartextNonPrivateUrl(address) -> httpWarning
                else -> ""
            },
            style = type.body.copy(color = if (invalid) colors.crimsonText else colors.gold),
            contentAlignment = Alignment.TopStart,
            modifier = Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
        )
        TvAction(
            label = stringResource(R.string.android_tv_continue),
            onClick = ::advance,
            modifier = Modifier.focusRequester(next),
            icon = Icons.AutoMirrored.Filled.ArrowForward,
        )
    }
}

@Composable
private fun TvPairingKeypad(
    modifier: Modifier,
    compact: Boolean,
    busy: Boolean,
    failure: SignInFailure?,
    codeSpent: Boolean,
    onEdit: () -> Unit,
    onSubmit: (String) -> Unit,
) {
    var code by rememberSaveable { mutableStateOf("") }
    val first = remember { FocusRequester() }
    val link = remember { FocusRequester() }
    var erasing by remember { mutableStateOf(false) }
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val gap = if (compact) 4.dp else 8.dp
    val complete = code.length == MANUAL_CODE_LEN
    fun change(value: String) {
        if (busy || value.length > MANUAL_CODE_LEN) return
        code = value
        onEdit()
    }
    fun submit() {
        if (busy || code.length != MANUAL_CODE_LEN) return
        onSubmit(code)
    }
    // A code that was refused or went through is used up. Otherwise the same one can be sent again.
    LaunchedEffect(busy, failure) {
        if (!busy && failure != null && (codeSpent || failure == SignInFailure.CodeRefused)) code = ""
    }
    LaunchedEffect(complete) {
        // With the delete key in hand the listener stays on it.
        if (complete) link.requestFocusIfPresent() else if (!erasing) first.requestFocusIfPresent()
    }
    Column(
        modifier.onPreviewKeyEvent { event ->
            if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
            val c = event.utf16CodePoint.toChar().uppercaseChar()
            when {
                event.key == Key.Backspace -> change(code.dropLast(1))
                c in CROCKFORD_ALPHABET -> change(code + c)
                else -> return@onPreviewKeyEvent false
            }
            true
        },
        verticalArrangement = Arrangement.spacedBy(if (compact) 0.dp else gap),
    ) {
        val codeLabel = stringResource(R.string.android_qr_code_label)
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 10.dp).padding(bottom = if (compact) 8.dp else 22.dp)
                .semantics(mergeDescendants = true) { contentDescription = codeLabel },
            horizontalArrangement = Arrangement.spacedBy(gap),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            repeat(MANUAL_CODE_LEN) { i ->
                if (i == MANUAL_CODE_LEN / 2) Box(Modifier.size(14.dp, 2.dp).background(colors.textMuted))
                Column(
                    Modifier.weight(1f),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    val size = if (compact) 20.sp else 32.sp
                    Text(
                        code.getOrNull(i)?.toString() ?: " ",
                        style = type.monoSm.copy(fontSize = size, lineHeight = size * 1.25f),
                        color = colors.textPrimary,
                        maxLines = 1,
                    )
                    Box(Modifier.fillMaxWidth().height(2.dp).background(if (code.length == i) colors.leafText else colors.borderStrong))
                }
            }
        }
        val button = if (compact) Modifier.padding(vertical = 2.dp).height(44.dp) else Modifier
        CROCKFORD_ALPHABET.chunked(8).forEach { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(gap)) {
                row.forEach { c ->
                    val target = if (c == CROCKFORD_ALPHABET.first()) button.focusRequester(first) else button
                    PairingKey(Modifier.weight(1f).then(target), { change(code + c) }) {
                        Text(
                            c.toString(),
                            style = type.monoSm.copy(fontSize = if (compact) 17.sp else 21.sp, lineHeight = 1.2.em),
                        )
                    }
                }
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(gap)) {
            PairingKey(button.weight(1f).onFocusChanged { erasing = it.hasFocus }, { change(code.dropLast(1)) }) {
                Icon(Icons.AutoMirrored.Outlined.Backspace, stringResource(R.string.android_tv_erase))
            }
            PairingKey(button.weight(3f).focusRequester(link), ::submit, enabled = complete) {
                val again = failure != null && !busy && complete
                Text(stringResource(if (again) R.string.auth_try_again else R.string.android_tv_link), style = type.titleMd)
                Icon(Icons.AutoMirrored.Filled.ArrowForward, contentDescription = null)
            }
        }
    }
}

@Composable
private fun PairingKey(
    modifier: Modifier,
    onClick: () -> Unit,
    enabled: Boolean = true,
    content: @Composable () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    var focused by remember { mutableStateOf(false) }
    val shape = SoulbeetShapes.sm
    val background = when {
        focused -> colors.leafSolid
        enabled -> colors.surfaceHigh
        else -> colors.surface
    }
    val ink = when {
        focused -> colors.leafInk
        enabled -> colors.textPrimary
        else -> colors.textMuted
    }
    CompositionLocalProvider(LocalContentColor provides ink) {
        Row(
            modifier.heightIn(min = 48.dp)
                .border(2.dp, if (focused) colors.textPrimary else Color.Transparent, shape)
                .clip(shape).background(background)
                .onFocusChanged { focused = it.isFocused }
                .clickable(enabled = enabled, role = Role.Button, onClick = onClick),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        ) { content() }
    }
}
