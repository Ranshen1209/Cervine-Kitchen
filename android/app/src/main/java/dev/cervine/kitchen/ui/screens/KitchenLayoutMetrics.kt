package dev.cervine.kitchen.ui.screens

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

@Immutable
data class KitchenLayoutMetrics(
    val isWide: Boolean = false,
    val isExpanded: Boolean = false,
    val topInset: Dp = 0.dp,
    val bottomInset: Dp = 0.dp,
    val startPadding: Dp = 16.dp,
    val endPadding: Dp = 16.dp,
    val navBarBottom: Dp = 0.dp,
    val imeBottom: Dp = 0.dp,
    val imeVisible: Boolean = false,
)

val LocalKitchenMetrics = compositionLocalOf { KitchenLayoutMetrics() }
