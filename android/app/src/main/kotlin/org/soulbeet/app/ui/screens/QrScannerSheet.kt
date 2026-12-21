package org.soulbeet.app.ui.screens

import android.Manifest
import android.content.pm.PackageManager
import android.os.SystemClock
import android.util.Size
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import org.soulbeet.app.R
import org.soulbeet.app.data.DevicePairingUiState
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun QrScannerSheet(
    pairingState: DevicePairingUiState,
    initialServerUrl: String,
    startInManualMode: Boolean = false,
    onDismiss: () -> Unit,
    onQrScanned: (rawPayload: String) -> Unit,
    onSubmitManualCode: (serverUrl: String, manualCode: String) -> Unit,
    onConfirmCleartextQr: () -> Unit,
    onDismissCleartextQr: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    val hasCameraFeature = remember(context) {
        context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
    }
    var hasCameraPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED,
        )
    }
    var permissionRequestedOnce by rememberSaveable { mutableStateOf(false) }
    var activeTab by rememberSaveable(startInManualMode) {
        mutableIntStateOf(if (startInManualMode || !hasCameraFeature) 1 else 0)
    }

    var serverUrl by rememberSaveable(initialServerUrl) { mutableStateOf(initialServerUrl) }
    var manualCode by rememberSaveable { mutableStateOf("") }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        hasCameraPermission = granted
        if (!granted) {
            activeTab = 1
        }
    }

    LaunchedEffect(activeTab, hasCameraFeature, hasCameraPermission) {
        if (activeTab == 0 && hasCameraFeature && !hasCameraPermission && !permissionRequestedOnce) {
            permissionRequestedOnce = true
            cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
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

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = stringResource(R.string.android_qr_title),
                    style = type.titleMd,
                    color = colors.textPrimary,
                )
                Text(
                    text = stringResource(R.string.android_onboarding_link_instructions),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }

            // Tab selector: Scan QR vs Enter Code
            Surface(
                color = colors.surfaceLow,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.borderSubtle),
            ) {
                val scanTabLabel = stringResource(R.string.android_qr_tab_scan)
                val codeTabLabel = stringResource(R.string.android_qr_tab_code)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(4.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    listOf(
                        Triple(0, scanTabLabel, Icons.Filled.QrCodeScanner),
                        Triple(1, codeTabLabel, Icons.Filled.Keyboard),
                    ).forEach { (idx, label, icon) ->
                        val selected = activeTab == idx
                        Row(
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp)
                                .clip(SoulbeetShapes.full)
                                .background(if (selected) colors.surfaceHigh else Color.Transparent)
                                .clickable { activeTab = idx }
                                .padding(horizontal = 12.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = icon,
                                contentDescription = null,
                                tint = if (selected) colors.leafText else colors.textMuted,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(Modifier.width(6.dp))
                            Text(
                                text = label,
                                style = type.bodySm,
                                color = if (selected) colors.textPrimary else colors.textMuted,
                            )
                        }
                    }
                }
            }

            if (activeTab == 0) {
                if (!hasCameraFeature) {
                    CameraFallbackNotice(
                        message = stringResource(R.string.android_qr_no_camera),
                        actionLabel = stringResource(R.string.android_qr_enter_code_instead),
                        onAction = { activeTab = 1 },
                    )
                } else if (!hasCameraPermission) {
                    CameraFallbackNotice(
                        message = stringResource(R.string.android_qr_camera_permission),
                        actionLabel = stringResource(R.string.android_qr_allow_camera),
                        onAction = { cameraPermissionLauncher.launch(Manifest.permission.CAMERA) },
                    )
                } else {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .aspectRatio(1.05f)
                            .clip(SoulbeetShapes.lg)
                            .background(Color.Black)
                            .border(1.dp, colors.borderDefault, SoulbeetShapes.lg),
                        contentAlignment = Alignment.Center,
                    ) {
                        QrCameraPreview(
                            paused = pairingState.isRedeeming || pairingState.pendingCleartextConfirm != null,
                            onQrDetected = onQrScanned,
                            modifier = Modifier.fillMaxSize(),
                        )

                        // Calm viewfinder frame overlay
                        Box(
                            modifier = Modifier
                                .size(210.dp)
                                .border(2.dp, colors.leafSolid.copy(alpha = 0.85f), SoulbeetShapes.lg),
                        )

                        if (pairingState.isRedeeming) {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .background(Color.Black.copy(alpha = 0.65f)),
                                contentAlignment = Alignment.Center,
                            ) {
                                Column(
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                    verticalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    CircularProgressIndicator(
                                        color = colors.leafSolid,
                                        strokeWidth = 2.5.dp,
                                        modifier = Modifier.size(32.dp),
                                    )
                                    Text(
                                        text = stringResource(R.string.android_qr_connecting),
                                        style = type.bodySm,
                                        color = colors.textPrimary,
                                    )
                                }
                            }
                        }
                    }
                    Text(
                        text = stringResource(R.string.android_qr_point_camera),
                        style = type.bodySm,
                        color = colors.textSecondary,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            } else {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    OutlinedTextField(
                        value = serverUrl,
                        onValueChange = { serverUrl = it },
                        label = { Text(stringResource(R.string.android_qr_server_label)) },
                        placeholder = { Text("https://music.example.com", color = colors.textDisabled) },
                        singleLine = true,
                        colors = fieldColors,
                        shape = SoulbeetShapes.sm,
                        keyboardOptions = KeyboardOptions(
                            capitalization = KeyboardCapitalization.None,
                            autoCorrectEnabled = false,
                            keyboardType = KeyboardType.Uri,
                            imeAction = ImeAction.Next,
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
                                    text = stringResource(R.string.android_onboarding_http_warning),
                                    style = type.bodySm,
                                    color = colors.gold,
                                )
                            }
                        }
                    }

                    OutlinedTextField(
                        value = manualCode,
                        onValueChange = { input ->
                            val clean = input.uppercase().filter { it.isLetterOrDigit() || it == '-' || it == ' ' }
                            if (clean.length <= 12) {
                                manualCode = clean
                            }
                        },
                        label = { Text(stringResource(R.string.android_qr_code_label)) },
                        placeholder = { Text("K7P4-M9X2", color = colors.textDisabled) },
                        singleLine = true,
                        colors = fieldColors,
                        shape = SoulbeetShapes.sm,
                        keyboardOptions = KeyboardOptions(
                            capitalization = KeyboardCapitalization.Characters,
                            autoCorrectEnabled = false,
                            imeAction = ImeAction.Done,
                        ),
                        keyboardActions = KeyboardActions(
                            onDone = { onSubmitManualCode(serverUrl, manualCode) },
                        ),
                        modifier = Modifier.fillMaxWidth(),
                    )

                    Button(
                        onClick = { onSubmitManualCode(serverUrl, manualCode) },
                        enabled = !pairingState.isRedeeming && serverUrl.isNotBlank() && manualCode.isNotBlank(),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = colors.leafSolid,
                            contentColor = colors.leafInk,
                        ),
                        shape = SoulbeetShapes.full,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 52.dp),
                    ) {
                        if (pairingState.isRedeeming) {
                            CircularProgressIndicator(
                                color = colors.leafInk,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                        } else {
                            Text(stringResource(R.string.android_qr_link_device), style = type.body)
                        }
                    }
                }
            }

            if (!pairingState.error.isNullOrBlank()) {
                Surface(
                    color = colors.crimsonSurface,
                    shape = SoulbeetShapes.sm,
                ) {
                    Text(
                        text = pairingState.error,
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

    val cleartextPending = pairingState.pendingCleartextConfirm
    if (cleartextPending != null) {
        AlertDialog(
            onDismissRequest = onDismissCleartextQr,
            containerColor = colors.surfaceHigh,
            title = {
                Text(
                    text = stringResource(R.string.android_qr_http_dialog_title),
                    style = type.titleMd,
                    color = colors.gold,
                )
            },
            text = {
                Text(
                    modifier = Modifier.verticalScroll(rememberScrollState()),
                    text = stringResource(R.string.android_qr_http_dialog_body, cleartextPending.serverUrl),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            },
            confirmButton = {
                TextButton(onClick = onConfirmCleartextQr) {
                    Text(stringResource(R.string.android_qr_continue_anyway), color = colors.gold)
                }
            },
            dismissButton = {
                TextButton(onClick = onDismissCleartextQr) {
                    Text(stringResource(R.string.android_common_cancel), color = colors.textSecondary)
                }
            },
        )
    }
}

@Composable
private fun CameraFallbackNotice(
    message: String,
    actionLabel: String,
    onAction: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(18.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = message,
                style = type.bodySm,
                color = colors.textSecondary,
                textAlign = TextAlign.Center,
            )
            OutlinedButton(
                onClick = onAction,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.5f)),
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text(actionLabel, style = type.bodySm, color = colors.leafText)
            }
        }
    }
}

@Composable
private fun QrCameraPreview(
    paused: Boolean,
    onQrDetected: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val currentPaused by rememberUpdatedState(paused)
    val currentOnQrDetected by rememberUpdatedState(onQrDetected)
    val analyzerExecutor = remember { Executors.newSingleThreadExecutor() }
    val mainExecutor = remember(context) { ContextCompat.getMainExecutor(context) }
    val disposed = remember { AtomicBoolean(false) }
    val boundProvider = remember { AtomicReference<ProcessCameraProvider?>(null) }

    DisposableEffect(Unit) {
        onDispose {
            disposed.set(true)
            runCatching { boundProvider.getAndSet(null)?.unbindAll() }
            analyzerExecutor.shutdown()
        }
    }

    AndroidView(
        modifier = modifier,
        factory = { ctx ->
            val previewView = PreviewView(ctx).apply {
                scaleType = PreviewView.ScaleType.FILL_CENTER
            }
            val cameraProviderFuture = ProcessCameraProvider.getInstance(ctx)
            cameraProviderFuture.addListener(
                {
                    if (disposed.get()) return@addListener
                    val cameraProvider = runCatching { cameraProviderFuture.get() }.getOrNull()
                        ?: return@addListener
                    if (disposed.get()) return@addListener
                    boundProvider.set(cameraProvider)
                    val preview = Preview.Builder().build().also {
                        it.surfaceProvider = previewView.surfaceProvider
                    }
                    val resolutionSelector = ResolutionSelector.Builder()
                        .setResolutionStrategy(
                            ResolutionStrategy(
                                Size(960, 720),
                                ResolutionStrategy.FALLBACK_RULE_CLOSEST_HIGHER_THEN_LOWER,
                            ),
                        )
                        .build()
                    val analyzer = ImageAnalysis.Builder()
                        .setResolutionSelector(resolutionSelector)
                        .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                        .build()
                    val qrDecoder = ZxingQrFrameAnalyzer(
                        isPaused = { currentPaused },
                        onResult = { payload ->
                            mainExecutor.execute {
                                currentOnQrDetected(payload)
                            }
                        },
                    )
                    analyzer.setAnalyzer(analyzerExecutor, qrDecoder)
                    runCatching {
                        cameraProvider.unbindAll()
                        if (disposed.get()) {
                            boundProvider.set(null)
                            return@addListener
                        }
                        cameraProvider.bindToLifecycle(
                            lifecycleOwner,
                            CameraSelector.DEFAULT_BACK_CAMERA,
                            preview,
                            analyzer,
                        )
                    }
                },
                mainExecutor,
            )
            previewView
        },
    )
}

/**
 * Pure-Java ZXing QR frame decoder operating on CameraX `YUV_420_888` Y-plane luminance data,
 * throttled to ~5 fps (`200ms` min interval) with zero Google Play Services dependency.
 */
internal class ZxingQrFrameAnalyzer(
    private val isPaused: () -> Boolean,
    private val onResult: (String) -> Unit,
    private val minIntervalMs: Long = 200L,
) : ImageAnalysis.Analyzer {

    private val reader = QRCodeReader()
    private val hints = mapOf(
        DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
        DecodeHintType.TRY_HARDER to false,
    )
    private var lastProcessedMs: Long = 0L
    private var lastDeliveredText: String? = null
    private var lastDeliveredMs: Long = 0L

    override fun analyze(image: ImageProxy) {
        try {
            if (isPaused()) return
            val now = SystemClock.elapsedRealtime()
            if (now - lastProcessedMs < minIntervalMs) return
            lastProcessedMs = now

            val yPlane = image.planes.firstOrNull() ?: return
            val buffer = yPlane.buffer
            val data = ByteArray(buffer.remaining())
            buffer.get(data)

            val source = PlanarYUVLuminanceSource(
                data,
                yPlane.rowStride,
                image.height,
                0,
                0,
                image.width,
                image.height,
                false,
            )
            val bitmap = BinaryBitmap(HybridBinarizer(source))
            val text = runCatching { reader.decode(bitmap, hints).text }.getOrNull()
                ?.trim()
                ?.takeIf { it.isNotEmpty() }
                ?: return

            if (text == lastDeliveredText && now - lastDeliveredMs < 2_500L) {
                return
            }
            lastDeliveredText = text
            lastDeliveredMs = now
            onResult(text)
        } finally {
            reader.reset()
            image.close()
        }
    }
}
