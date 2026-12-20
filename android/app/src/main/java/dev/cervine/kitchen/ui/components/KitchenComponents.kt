package dev.cervine.kitchen.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.isSpecified
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.backdrop.Backdrop
import com.kyant.backdrop.effects.blur
import com.kyant.backdrop.effects.colorControls
import com.kyant.shapes.Capsule
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.ui.effects.KitchenBadgeShape
import dev.cervine.kitchen.ui.effects.KitchenButtonShape
import dev.cervine.kitchen.ui.effects.KitchenCardShape
import dev.cervine.kitchen.ui.effects.KitchenCompactButtonShape
import dev.cervine.kitchen.ui.effects.KitchenDesignTokens
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.liquid.kitchenSafePlainBackdrop
import dev.cervine.kitchen.ui.theme.BRAND_ICON_BOTTOM
import dev.cervine.kitchen.ui.theme.BRAND_ICON_TOP
import dev.cervine.kitchen.ui.theme.BRAND_WARM_GRAPHITE_LIGHT
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import top.yukonga.miuix.kmp.basic.ButtonDefaults
import top.yukonga.miuix.kmp.basic.Switch as MiuixSwitch
import top.yukonga.miuix.kmp.basic.TextButton as MiuixTextButton
import top.yukonga.miuix.kmp.extra.WindowDialog

enum class BadgeTone {
    NEUTRAL,
    ACCENT,
    SUCCESS,
    WARNING,
    DANGER,
    INFO,
}

enum class ButtonStyle {
    PRIMARY,
    SECONDARY,
    DANGER,
    WARNING,
}

@Immutable
data class KitchenMetricSpec(
    val label: String,
    val value: String,
    val tone: BadgeTone = BadgeTone.NEUTRAL,
    val mono: Boolean = false,
)

private val KitchenCapsuleShape: Shape = Capsule()

/**
 * Official Cervine Kitchen brand icon badge in Warm Graphite
 * (`#64615E` to `#474443`) with restrained top radial highlight (`#0FFFFFFF`),
 * soft deer drop shadow (`#14000000`), and G2 squircle silhouette.
 */
@Composable
fun BrandLogoBadge(
    size: Dp,
    cornerRadius: Dp,
    modifier: Modifier = Modifier,
) {
    val shape = RoundedRectangle(cornerRadius)
    val graphiteTop = Color(BRAND_ICON_TOP)
    val graphiteBottom = Color(BRAND_ICON_BOTTOM)
    val graphiteBrand = Color(BRAND_WARM_GRAPHITE_LIGHT)

    Box(
        modifier = modifier
            .size(size)
            .shadow(
                elevation = if (size >= 48.dp) 8.dp else 2.5.dp,
                shape = shape,
                ambientColor = graphiteTop.copy(alpha = 0.22f),
                spotColor = graphiteBrand.copy(alpha = 0.30f),
            )
            .clip(shape)
            .drawBehind {
                val w = this.size.width
                val h = this.size.height
                drawRect(
                    brush = Brush.linearGradient(
                        0.0f to graphiteTop,
                        1.0f to graphiteBottom,
                        start = Offset(w * 0.243f, h * -0.204f),
                        end = Offset(w * 0.757f, h * 1.204f),
                    ),
                )
                drawRect(
                    brush = Brush.radialGradient(
                        colors = listOf(Color(0x0FFFFFFF), Color.Transparent),
                        center = Offset(w * 0.50f, h * 0.0833f),
                        radius = (w * 0.861f).coerceAtLeast(1f),
                    ),
                )
            }
            .kitchenClippedBorder(0.5.dp, Color.White.copy(alpha = 0.12f), shape),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = KitchenIcons.BrandDeer,
            contentDescription = null,
            tint = Color(0x14000000),
            modifier = Modifier
                .size(size)
                .offset(y = (size.value * 0.0194f).dp),
        )
        Icon(
            imageVector = KitchenIcons.BrandDeer,
            contentDescription = "Cervine Kitchen",
            tint = Color.White,
            modifier = Modifier.size(size),
        )
    }
}

/**
 * Primary translucent card surface with 22dp G2 continuous corners, subtle top specular sheen,
 * and zero-bitmap 0.6dp luminous edge.
 */
@Composable
fun KitchenGlassCard(
    modifier: Modifier = Modifier,
    cornerRadius: Dp = KitchenDesignTokens.CARD_RADIUS,
    contentPadding: PaddingValues = PaddingValues(18.dp),
    strong: Boolean = false,
    content: @Composable ColumnScope.() -> Unit,
) {
    val c = LocalKitchenColors.current
    val shape: Shape = if (cornerRadius == KitchenDesignTokens.CARD_RADIUS) {
        KitchenCardShape
    } else {
        RoundedRectangle(cornerRadius)
    }
    val fillColor = if (strong) c.surfaceStrong else c.surface

    Box(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(fillColor, shape)
            .drawBehind {
                if (c.crystalSheen.alpha > 0.001f) {
                    drawRect(
                        brush = Brush.verticalGradient(
                            colors = listOf(c.crystalSheen, Color.Transparent),
                            startY = 0f,
                            endY = minOf(size.height, 48.dp.toPx()),
                        ),
                    )
                }
            }
            .kitchenClippedBorder(width = KitchenDesignTokens.CARD_BORDER_WIDTH, color = c.cardEdge, shape = shape),
    ) {
        Column(modifier = Modifier.fillMaxWidth().padding(contentPadding), content = content)
    }
}

/**
 * High-legibility quiet translucent card using `surfaceQuiet` fill for dense file lists,
 * partition tables, and technical editors.
 */
@Composable
fun KitchenQuietCard(
    modifier: Modifier = Modifier,
    cornerRadius: Dp = KitchenDesignTokens.CARD_RADIUS,
    contentPadding: PaddingValues = PaddingValues(16.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    val c = LocalKitchenColors.current
    val shape: Shape = if (cornerRadius == KitchenDesignTokens.CARD_RADIUS) {
        KitchenCardShape
    } else {
        RoundedRectangle(cornerRadius)
    }

    Box(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(c.surfaceQuiet, shape)
            .kitchenClippedBorder(width = KitchenDesignTokens.CARD_BORDER_WIDTH, color = c.cardEdge, shape = shape),
    ) {
        Column(modifier = Modifier.fillMaxWidth().padding(contentPadding), content = content)
    }
}

/**
 * Quiet section title placed above grouped G2 cards.
 */
@Composable
fun KitchenSectionTitle(
    title: String,
    modifier: Modifier = Modifier,
    trailing: (@Composable () -> Unit)? = null,
) {
    val c = LocalKitchenColors.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(start = 6.dp, end = 4.dp, top = 4.dp, bottom = 2.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = title,
            color = c.textMuted,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        trailing?.invoke()
    }
}

/**
 * Delicate 0.5dp horizontal divider separating rows inside a single G2 card.
 */
@Composable
fun KitchenHairline(modifier: Modifier = Modifier) {
    val c = LocalKitchenColors.current
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(KitchenDesignTokens.HAIRLINE_WIDTH)
            .background(c.hairline),
    )
}

/**
 * Soft borderless 40dp G2 icon tile.
 */
@Composable
fun KitchenTonalIconTile(
    icon: ImageVector,
    modifier: Modifier = Modifier,
    size: Dp = 40.dp,
    tone: BadgeTone = BadgeTone.ACCENT,
) {
    val c = LocalKitchenColors.current
    val (bg, fg) = when (tone) {
        BadgeTone.NEUTRAL -> c.insetFill to c.textSecondary
        BadgeTone.ACCENT -> c.accentSoft to c.accent
        BadgeTone.SUCCESS -> c.successSoft to c.success
        BadgeTone.WARNING -> c.warningSoft to c.warning
        BadgeTone.DANGER -> c.dangerSoft to c.danger
        BadgeTone.INFO -> c.infoSoft to c.info
    }
    Box(
        modifier = modifier
            .size(size)
            .clip(KitchenInsetShape)
            .background(bg, KitchenInsetShape),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = fg,
            modifier = Modifier.size(size * 0.5f),
        )
    }
}

/**
 * G2 squircle spring-scale button using [TextAutoSize.StepBased] so compact labels never clip.
 */
@Composable
fun KitchenButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    style: ButtonStyle = ButtonStyle.PRIMARY,
    icon: ImageVector? = null,
    enabled: Boolean = true,
    compact: Boolean = false,
) {
    val c = LocalKitchenColors.current
    val haptic = LocalHapticFeedback.current
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed && enabled) 0.97f else 1f,
        animationSpec = spring(dampingRatio = 0.7f, stiffness = 900f),
        label = "kitchenBtnScale",
    )

    val (bg, fg) = when (style) {
        ButtonStyle.PRIMARY -> c.cta to c.accentFg
        ButtonStyle.SECONDARY -> c.tonal to c.text
        ButtonStyle.DANGER -> c.dangerSoft to c.dangerText
        ButtonStyle.WARNING -> c.warningSoft to c.warningText
    }
    val shape = if (compact) KitchenCompactButtonShape else KitchenButtonShape
    val minHeight = if (compact) 36.dp else 46.dp

    Row(
        modifier = modifier
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .alpha(if (enabled) 1f else 0.40f)
            .clip(shape)
            .background(bg, shape)
            .drawWithContent {
                drawContent()
                if (pressed && enabled) drawRect(c.pressVeil)
            }
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                enabled = enabled,
                role = Role.Button,
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onClick()
            }
            .heightIn(min = minHeight)
            .padding(horizontal = if (compact) 8.dp else 14.dp, vertical = if (compact) 7.dp else 10.dp),
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = fg,
                modifier = Modifier.size(if (compact) 14.dp else 17.dp),
            )
            Spacer(Modifier.width(if (compact) 4.dp else 5.dp))
        }
        Text(
            text = text,
            color = fg,
            fontWeight = if (style == ButtonStyle.PRIMARY) FontWeight.SemiBold else FontWeight.Medium,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
            autoSize = TextAutoSize.StepBased(
                minFontSize = if (compact) 9.sp else 11.sp,
                maxFontSize = if (compact) 12.5.sp else 14.5.sp,
                stepSize = 0.5.sp,
            ),
        )
    }
}

@Composable
fun KitchenIconButton(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    sizeDp: Int = 34,
    enabled: Boolean = true,
    tint: Color? = null,
) {
    val c = LocalKitchenColors.current
    val haptic = LocalHapticFeedback.current
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed && enabled) 0.93f else 1f,
        animationSpec = spring(dampingRatio = 0.72f, stiffness = Spring.StiffnessMedium),
        label = "kitchenIconBtnScale",
    )
    Box(
        modifier = modifier
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .alpha(if (enabled) 1f else 0.42f)
            .size(sizeDp.dp)
            .clip(CircleShape)
            .background(c.surfaceStrong, CircleShape)
            .kitchenClippedBorder(KitchenDesignTokens.CARD_BORDER_WIDTH, c.cardEdge, CircleShape)
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                enabled = enabled,
                role = Role.Button,
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onClick()
            },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tint ?: c.textSecondary,
            modifier = Modifier.size(17.dp),
        )
    }
}

@Composable
fun KitchenTextField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    mono: Boolean = false,
    singleLine: Boolean = true,
    leadingIcon: ImageVector? = null,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
) {
    val c = LocalKitchenColors.current
    val shape = RoundedRectangle(14.dp)
    var focused by remember { mutableStateOf(false) }
    val borderColor by animateColorAsState(
        targetValue = if (focused) c.accent else Color.Transparent,
        animationSpec = tween(150),
        label = "kitchenTfBorder",
    )

    Row(
        modifier = modifier
            .clip(shape)
            .background(c.insetFill, shape)
            .kitchenClippedBorder(if (focused) 1.1.dp else 0.dp, borderColor, shape)
            .heightIn(min = 44.dp)
            .padding(horizontal = 13.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leadingIcon != null) {
            Icon(
                imageVector = leadingIcon,
                contentDescription = null,
                tint = if (focused) c.accent else c.textMuted,
                modifier = Modifier.size(16.dp),
            )
            Spacer(Modifier.width(8.dp))
        }
        Box(modifier = Modifier.weight(1f)) {
            if (value.isEmpty()) {
                Text(
                    text = placeholder,
                    color = c.textMuted,
                    fontSize = 13.5.sp,
                    fontFamily = if (mono) FontFamily.Monospace else FontFamily.Default,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            BasicTextField(
                value = value,
                onValueChange = onValueChange,
                singleLine = singleLine,
                textStyle = TextStyle(
                    color = c.text,
                    fontSize = 13.5.sp,
                    fontFamily = if (mono) FontFamily.Monospace else FontFamily.Default,
                    fontWeight = FontWeight.Medium,
                ),
                cursorBrush = SolidColor(c.accent),
                keyboardOptions = keyboardOptions,
                keyboardActions = keyboardActions,
                modifier = Modifier
                    .fillMaxWidth()
                    .onFocusChanged { focused = it.isFocused },
            )
        }
        if (value.isNotEmpty()) {
            Box(
                modifier = Modifier
                    .size(22.dp)
                    .clip(CircleShape)
                    .clickable { onValueChange("") },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = KitchenIcons.Close,
                    contentDescription = "清除",
                    tint = c.textMuted,
                    modifier = Modifier.size(13.dp),
                )
            }
        }
    }
}

/**
 * Miuix 0.8.8 [WindowDialog] confirmation dialog with dynamic [show] state.
 */
@Composable
fun KitchenConfirmDialog(
    show: Boolean,
    title: String,
    message: String,
    confirmText: String,
    dismissText: String = "取消",
    danger: Boolean = true,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    val c = LocalKitchenColors.current
    WindowDialog(
        show = show,
        title = title,
        summary = message,
        onDismissRequest = onDismiss,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            MiuixTextButton(
                text = dismissText,
                onClick = onDismiss,
                modifier = Modifier.weight(1f),
                minWidth = 0.dp,
            )
            MiuixTextButton(
                text = confirmText,
                onClick = onConfirm,
                modifier = Modifier.weight(1f),
                minWidth = 0.dp,
                colors = ButtonDefaults.textButtonColors(
                    color = if (danger) c.dangerSoft else c.cta,
                    textColor = if (danger) c.danger else c.accentFg,
                ),
            )
        }
    }
}

/**
 * Miuix 0.8.8 [WindowDialog] text input dialog (for creating or renaming projects) with dynamic [show] state.
 */
@Composable
fun KitchenTextInputDialog(
    show: Boolean,
    title: String,
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    confirmText: String = "确认",
    dismissText: String = "取消",
    summary: String? = null,
    confirmEnabled: Boolean = value.isNotBlank(),
    mono: Boolean = false,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    val c = LocalKitchenColors.current
    WindowDialog(
        show = show,
        title = title,
        summary = summary,
        onDismissRequest = onDismiss,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            KitchenTextField(
                value = value,
                onValueChange = onValueChange,
                placeholder = placeholder,
                mono = mono,
                singleLine = true,
                keyboardActions = KeyboardActions(
                    onDone = {
                        if (confirmEnabled) onConfirm()
                    },
                ),
                modifier = Modifier.fillMaxWidth(),
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                MiuixTextButton(
                    text = dismissText,
                    onClick = onDismiss,
                    modifier = Modifier.weight(1f),
                    minWidth = 0.dp,
                )
                MiuixTextButton(
                    text = confirmText,
                    onClick = onConfirm,
                    enabled = confirmEnabled,
                    modifier = Modifier.weight(1f),
                    minWidth = 0.dp,
                    colors = ButtonDefaults.textButtonColors(
                        color = c.cta,
                        textColor = c.accentFg,
                    ),
                )
            }
        }
    }
}

/**
 * Bottom-anchored frosted snackbar toast with 16dp G2 corners and optional GPU backdrop blur.
 */
@Composable
fun KitchenToastBanner(
    message: String,
    backdrop: Backdrop? = null,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    val shape = KitchenButtonShape
    val surfaceColor = if (backdrop != null) {
        c.floatSolid.copy(alpha = if (c.isDark) 0.80f else 0.82f)
    } else {
        c.floatSolid
    }
    val baseMod = modifier
        .shadow(
            elevation = if (c.isDark) 14.dp else 8.dp,
            shape = shape,
            ambientColor = Color.Black.copy(alpha = 0.20f),
            spotColor = Color.Black.copy(alpha = 0.24f),
        )
        .clip(shape)
        .then(
            if (backdrop != null) {
                Modifier.kitchenSafePlainBackdrop(
                    backdrop = backdrop,
                    enabled = true,
                    tag = "KitchenToastBanner",
                    name = "toast_blur",
                    shape = { shape },
                    effects = {
                        colorControls(saturation = 1.15f)
                        blur(20.dp.toPx())
                    },
                    onDrawSurface = { drawRect(surfaceColor) },
                )
            } else {
                Modifier.background(surfaceColor, shape)
            },
        )
        .kitchenClippedBorder(KitchenDesignTokens.CARD_BORDER_WIDTH, c.cardEdge, shape)
        .padding(horizontal = 16.dp, vertical = 10.dp)

    Box(modifier = baseMod) {
        Text(
            text = message,
            color = c.text,
            fontSize = 13.sp,
            fontWeight = FontWeight.Medium,
            lineHeight = 18.sp,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/**
 * Borderless 8dp G2 soft tonal status pill.
 */
@Composable
fun KitchenPill(
    text: String,
    tone: BadgeTone = BadgeTone.NEUTRAL,
    mono: Boolean = false,
    icon: ImageVector? = null,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    val (bg, fg) = when (tone) {
        BadgeTone.NEUTRAL -> c.track to c.textSecondary
        BadgeTone.ACCENT -> c.accentSoft to c.accent
        BadgeTone.SUCCESS -> c.successSoft to c.successText
        BadgeTone.WARNING -> c.warningSoft to c.warningText
        BadgeTone.DANGER -> c.dangerSoft to c.dangerText
        BadgeTone.INFO -> c.infoSoft to c.infoText
    }

    Row(
        modifier = modifier
            .clip(KitchenBadgeShape)
            .background(bg, KitchenBadgeShape)
            .padding(horizontal = 8.dp, vertical = 3.5.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = fg,
                modifier = Modifier.size(12.dp),
            )
        }
        Text(
            text = text,
            color = fg,
            fontSize = 11.5.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = if (mono) FontFamily.Monospace else FontFamily.Default,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/**
 * Specialized monospace pill for Android/HyperOS ROM image formats (EROFS, EXT4, SUPER, PAYLOAD, etc.).
 */
@Composable
fun KitchenFormatPill(
    format: String,
    modifier: Modifier = Modifier,
) {
    val normalized = format.trim().uppercase()
    val tone = when {
        normalized.contains("EROFS") || normalized.contains("EXT4") || normalized.contains("F2FS") -> BadgeTone.ACCENT
        normalized.contains("SUPER") || normalized.contains("LP") || normalized.contains("PAYLOAD") -> BadgeTone.INFO
        normalized.contains("SPARSE") || normalized.contains("BROTLI") || normalized.contains("DAT") ||
            normalized.contains("ZSTD") || normalized.contains("GZIP") || normalized.contains("LZ4") -> BadgeTone.WARNING
        normalized.contains("VBMETA") || normalized.contains("AVB") || normalized.contains("BOOT") ||
            normalized.contains("DTBO") -> BadgeTone.SUCCESS
        normalized.contains("ERROR") || normalized.contains("INVALID") || normalized.contains("UNKNOWN") -> BadgeTone.DANGER
        else -> BadgeTone.NEUTRAL
    }
    KitchenPill(
        text = normalized.ifEmpty { "RAW" },
        tone = tone,
        mono = true,
        modifier = modifier,
    )
}

/**
 * Borderless soft tonal KPI metric tile with step-based auto-sizing.
 */
@Composable
fun KitchenMetricTile(
    spec: KitchenMetricSpec,
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
) {
    val c = LocalKitchenColors.current
    val (bg, fg) = when (spec.tone) {
        BadgeTone.NEUTRAL -> c.insetFill to c.text
        BadgeTone.ACCENT -> c.accentSoft to c.accent
        BadgeTone.SUCCESS -> c.successSoft to c.successText
        BadgeTone.WARNING -> c.warningSoft to c.warningText
        BadgeTone.DANGER -> c.dangerSoft to c.dangerText
        BadgeTone.INFO -> c.infoSoft to c.infoText
    }
    Column(
        modifier = modifier
            .heightIn(min = 62.dp)
            .clip(KitchenInsetShape)
            .background(bg, KitchenInsetShape)
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)
            .padding(horizontal = 11.dp, vertical = 9.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp, Alignment.CenterVertically),
    ) {
        Text(
            text = spec.value,
            color = fg,
            fontWeight = FontWeight.SemiBold,
            fontFamily = if (spec.mono) FontFamily.Monospace else FontFamily.Default,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
            autoSize = TextAutoSize.StepBased(
                minFontSize = 10.sp,
                maxFontSize = 15.5.sp,
                stepSize = 0.5.sp,
            ),
        )
        Text(
            text = spec.label,
            color = c.textMuted,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
            autoSize = TextAutoSize.StepBased(
                minFontSize = 9.5.sp,
                maxFontSize = 11.sp,
                stepSize = 0.5.sp,
            ),
        )
    }
}

@Composable
fun KitchenMetricTile(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    tone: BadgeTone = BadgeTone.NEUTRAL,
    mono: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    KitchenMetricTile(
        spec = KitchenMetricSpec(label = label, value = value, tone = tone, mono = mono),
        modifier = modifier,
        onClick = onClick,
    )
}

@Composable
fun KitchenMetricGrid(
    tiles: List<KitchenMetricSpec>,
    columns: Int = 3,
    modifier: Modifier = Modifier,
    onTileClick: ((KitchenMetricSpec) -> Unit)? = null,
) {
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (row in tiles.chunked(columns)) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(IntrinsicSize.Max),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                for (tile in row) {
                    KitchenMetricTile(
                        spec = tile,
                        onClick = onTileClick?.let { cb -> { cb(tile) } },
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight(),
                    )
                }
                repeat(columns - row.size) {
                    Spacer(Modifier.weight(1f))
                }
            }
        }
    }
}

/**
 * Centered empty-state placeholder for empty workspaces, partition lists, or search results.
 */
@Composable
fun KitchenEmptyState(
    icon: ImageVector,
    title: String,
    subtitle: String,
    modifier: Modifier = Modifier,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
) {
    val c = LocalKitchenColors.current
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 24.dp, vertical = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        KitchenTonalIconTile(
            icon = icon,
            size = 48.dp,
            tone = BadgeTone.NEUTRAL,
        )
        Text(
            text = title,
            color = c.text,
            fontSize = 15.sp,
            fontWeight = FontWeight.SemiBold,
            textAlign = TextAlign.Center,
        )
        if (subtitle.isNotBlank()) {
            Text(
                text = subtitle,
                color = c.textMuted,
                fontSize = 12.5.sp,
                lineHeight = 18.sp,
                textAlign = TextAlign.Center,
            )
        }
        if (actionLabel != null && onAction != null) {
            Spacer(Modifier.height(4.dp))
            KitchenButton(
                text = actionLabel,
                onClick = onAction,
                style = ButtonStyle.PRIMARY,
                compact = true,
            )
        }
    }
}

/**
 * Live job progress banner for long-running ROM unpack/pack/convert operations.
 * Supports determinate [progress] (0f..1f), indeterminate animation, stage pill, and cancel action.
 */
@Composable
fun KitchenProgressBanner(
    title: String,
    detail: String = "",
    progress: Float? = null,
    stageLabel: String? = null,
    onCancel: (() -> Unit)? = null,
    backdrop: Backdrop? = null,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    val shape = RoundedRectangle(KitchenDesignTokens.FLOATING_RADIUS)
    val surfaceColor = if (backdrop != null) {
        c.floatSolid.copy(alpha = if (c.isDark) 0.78f else 0.84f)
    } else {
        c.surfaceStrong
    }
    val clampedProgress = progress?.coerceIn(0f, 1f)
    val animatedProgress by animateFloatAsState(
        targetValue = clampedProgress ?: 0f,
        animationSpec = tween(durationMillis = 180),
        label = "jobProgress",
    )

    val containerMod = modifier
        .fillMaxWidth()
        .clip(shape)
        .then(
            if (backdrop != null) {
                Modifier.kitchenSafePlainBackdrop(
                    backdrop = backdrop,
                    enabled = true,
                    tag = "KitchenProgressBanner",
                    name = "progress_banner_blur",
                    shape = { shape },
                    effects = {
                        colorControls(saturation = 1.15f)
                        blur(18.dp.toPx())
                    },
                    onDrawSurface = { drawRect(surfaceColor) },
                )
            } else {
                Modifier.background(surfaceColor, shape)
            },
        )
        .kitchenClippedBorder(KitchenDesignTokens.CARD_BORDER_WIDTH, c.cardEdge, shape)
        .padding(horizontal = 14.dp, vertical = 12.dp)

    Column(
        modifier = containerMod,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = title,
                        color = c.text,
                        fontSize = 13.5.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (!stageLabel.isNullOrBlank()) {
                        KitchenPill(text = stageLabel, tone = BadgeTone.ACCENT)
                    }
                }
                if (detail.isNotBlank()) {
                    Text(
                        text = detail,
                        color = c.textMuted,
                        fontSize = 11.5.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (clampedProgress != null) {
                Text(
                    text = "${(clampedProgress * 100f).toInt()}%",
                    color = c.accent,
                    fontSize = 12.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 1,
                )
            }
            if (onCancel != null) {
                KitchenButton(
                    text = "取消",
                    onClick = onCancel,
                    style = ButtonStyle.DANGER,
                    compact = true,
                )
            }
        }

        if (clampedProgress != null) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(5.dp)
                    .clip(KitchenCapsuleShape)
                    .background(c.track, KitchenCapsuleShape),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(animatedProgress.coerceAtLeast(0.02f))
                        .fillMaxHeight()
                        .clip(KitchenCapsuleShape)
                        .background(c.cta, KitchenCapsuleShape),
                )
            }
        } else {
            val infiniteTransition = rememberInfiniteTransition(label = "indeterminateJob")
            val sweep by infiniteTransition.animateFloat(
                initialValue = -0.35f,
                targetValue = 1.0f,
                animationSpec = infiniteRepeatable(
                    animation = tween(durationMillis = 1250, easing = LinearEasing),
                    repeatMode = RepeatMode.Restart,
                ),
                label = "indeterminateSweep",
            )
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(5.dp)
                    .clip(KitchenCapsuleShape)
                    .background(c.track, KitchenCapsuleShape)
                    .drawBehind {
                        val barW = size.width * 0.35f
                        val left = sweep * size.width
                        drawRect(
                            color = c.cta,
                            topLeft = Offset(left, 0f),
                            size = Size(barW, size.height),
                        )
                    },
            )
        }
    }
}

/**
 * HyperOS / Cervine Settings switch row powered by Miuix 0.8.8 [MiuixSwitch].
 */
@Composable
fun KitchenSwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    grouped: Boolean = false,
) {
    val c = LocalKitchenColors.current
    val rowMod = if (grouped) {
        modifier
            .fillMaxWidth()
            .clip(KitchenInsetShape)
            .clickable(enabled = enabled) { onCheckedChange(!checked) }
            .padding(vertical = 10.dp, horizontal = 2.dp)
    } else {
        modifier
            .fillMaxWidth()
            .clip(KitchenInsetShape)
            .background(c.insetFill, KitchenInsetShape)
            .clickable(enabled = enabled) { onCheckedChange(!checked) }
            .padding(horizontal = 14.dp, vertical = 12.dp)
    }
    Row(
        modifier = rowMod,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
            Text(
                text = title,
                color = c.text,
                fontSize = 14.5.sp,
                fontWeight = FontWeight.Medium,
            )
            if (subtitle.isNotBlank()) {
                Spacer(Modifier.height(2.dp))
                Text(
                    text = subtitle,
                    color = c.textMuted,
                    fontSize = 12.sp,
                    lineHeight = 17.sp,
                )
            }
        }
        MiuixSwitch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            enabled = enabled,
        )
    }
}

/**
 * Spring-gliding capsule segmented bar matching Cervine Settings.
 */
@Composable
fun <T> KitchenSegmentedBar(
    options: List<Pair<T, String>>,
    selected: T,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = 40.dp,
) {
    val c = LocalKitchenColors.current
    val haptic = LocalHapticFeedback.current
    val isLtr = LocalLayoutDirection.current == LayoutDirection.Ltr
    val count = options.size.coerceAtLeast(1)
    val index = options.indexOfFirst { it.first == selected }.coerceAtLeast(0)
    val animatedIndex by animateFloatAsState(
        targetValue = index.toFloat(),
        animationSpec = spring(dampingRatio = 0.86f, stiffness = 1100f, visibilityThreshold = 0.001f),
        label = "segKnobIndex",
    )
    val trackWidthPx = remember { mutableIntStateOf(0) }

    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(height)
            .alpha(if (enabled) 1f else 0.5f)
            .clip(KitchenCapsuleShape)
            .background(c.track)
            .padding(3.dp)
            .onSizeChanged { trackWidthPx.intValue = it.width },
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth(1f / count)
                .fillMaxHeight()
                .graphicsLayer {
                    val segWidth = if (trackWidthPx.intValue > 0) {
                        trackWidthPx.intValue.toFloat() / count
                    } else if (size.isSpecified && size.width.isFinite() && size.width > 0f) {
                        size.width
                    } else {
                        0f
                    }
                    translationX = (if (isLtr) 1f else -1f) * animatedIndex * segWidth
                }
                .then(
                    if (c.isDark) {
                        Modifier.background(c.knob, KitchenCapsuleShape)
                    } else {
                        Modifier
                            .shadow(2.dp, KitchenCapsuleShape, ambientColor = Color.Transparent, spotColor = Color(0x291E1C1B))
                            .background(c.knob, KitchenCapsuleShape)
                    },
                ),
        )

        Row(modifier = Modifier.fillMaxSize()) {
            options.forEach { (item, label) ->
                val active = item == selected
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .clip(KitchenCapsuleShape)
                        .clickable(
                            enabled = enabled,
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                            role = Role.Tab,
                        ) {
                            if (!active) {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                onSelect(item)
                            }
                        }
                        .padding(horizontal = 4.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = label,
                        color = if (active) c.text else c.textSecondary,
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                        autoSize = TextAutoSize.StepBased(
                            minFontSize = 10.5.sp,
                            maxFontSize = 13.sp,
                            stepSize = 0.5.sp,
                        ),
                    )
                }
            }
        }
    }
}

/**
 * Horizontally scrollable row with smooth dynamic edge fade so chips and swatches never hard-clip.
 */
@Composable
fun FadingHorizontalRow(
    modifier: Modifier = Modifier,
    spacing: Dp = 6.dp,
    fadeWidth: Dp = 28.dp,
    scrollState: ScrollState = rememberScrollState(),
    content: @Composable RowScope.() -> Unit,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .graphicsLayer(compositingStrategy = CompositingStrategy.Offscreen)
            .drawWithContent {
                drawContent()
                val fadePx = minOf(fadeWidth.toPx(), size.width * 0.35f)
                if (fadePx > 1f) {
                    if (scrollState.value > 2) {
                        drawRect(
                            brush = Brush.horizontalGradient(
                                colors = listOf(Color.Transparent, Color.Black),
                                startX = 0f,
                                endX = fadePx,
                            ),
                            topLeft = Offset.Zero,
                            size = Size(fadePx, size.height),
                            blendMode = BlendMode.DstIn,
                        )
                    }
                    if (scrollState.value < scrollState.maxValue - 2) {
                        drawRect(
                            brush = Brush.horizontalGradient(
                                colors = listOf(Color.Black, Color.Transparent),
                                startX = size.width - fadePx,
                                endX = size.width,
                            ),
                            topLeft = Offset(size.width - fadePx, 0f),
                            size = Size(fadePx, size.height),
                            blendMode = BlendMode.DstIn,
                        )
                    }
                }
            }
            .horizontalScroll(scrollState),
        horizontalArrangement = Arrangement.spacedBy(spacing),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}

fun formatBytes(bytes: Long): String {
    if (bytes <= 0L) return "0 B"
    if (bytes < 1024L) return "$bytes B"
    if (bytes < 1024L * 1024L) return "%.1f KB".format(bytes / 1024.0)
    if (bytes < 1024L * 1024L * 1024L) return "%.2f MB".format(bytes / (1024.0 * 1024.0))
    return "%.2f GB".format(bytes / (1024.0 * 1024.0 * 1024.0))
}
