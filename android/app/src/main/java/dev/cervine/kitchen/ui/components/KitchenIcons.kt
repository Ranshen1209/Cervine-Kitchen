package dev.cervine.kitchen.ui.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.PathBuilder
import androidx.compose.ui.graphics.vector.group
import androidx.compose.ui.graphics.vector.path
import androidx.compose.ui.unit.dp

/**
 * Complete native Compose vector icon library for Cervine Kitchen (zero emoji, zero decorative Unicode).
 */
object KitchenIcons {
    private fun strokeIcon(
        name: String,
        strokeWidth: Float = 1.85f,
        block: PathBuilder.() -> Unit,
    ): ImageVector = ImageVector.Builder(
        name = name,
        defaultWidth = 24.dp,
        defaultHeight = 24.dp,
        viewportWidth = 24f,
        viewportHeight = 24f,
    ).apply {
        path(
            fill = null,
            stroke = SolidColor(Color.Black),
            strokeLineWidth = strokeWidth,
            strokeLineCap = StrokeCap.Round,
            strokeLineJoin = StrokeJoin.Round,
            pathBuilder = block,
        )
    }.build()

    /** Exact Cervine v10 deer emblem matching official cervine-logo.svg (108x108 + translate(-1.68,-1.10) scale(1.16)). */
    val BrandDeer: ImageVector by lazy {
        ImageVector.Builder(
            name = "BrandDeer",
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 108f,
            viewportHeight = 108f,
        ).apply {
            group(
                scaleX = 1.16f,
                scaleY = 1.16f,
                translationX = -1.68f,
                translationY = -1.10f,
            ) {
                path(
                    fill = null,
                    stroke = SolidColor(Color.White),
                    strokeLineWidth = 2.8f,
                    strokeLineCap = StrokeCap.Round,
                    strokeLineJoin = StrokeJoin.Round,
                ) {
                    moveTo(48f, 38f)
                    curveTo(36f, 34f, 29f, 25f, 29f, 17f)
                    moveTo(35f, 31f)
                    curveTo(33f, 26f, 34f, 20f, 37f, 14f)
                    moveTo(31.3f, 24.3f)
                    curveTo(27f, 24f, 24f, 23f, 22f, 22f)
                    moveTo(49f, 38f)
                    curveTo(57f, 35f, 62f, 29f, 63f, 23f)
                    moveTo(59f, 31f)
                    curveTo(63f, 30f, 67f, 27f, 69f, 23f)
                    moveTo(62f, 26f)
                    curveTo(58f, 25f, 56f, 22f, 56f, 18f)
                }
                path(fill = SolidColor(Color.White)) {
                    moveTo(29f, 78f)
                    curveTo(26f, 68f, 28f, 55f, 35f, 46f)
                    curveTo(38.2f, 41.2f, 42.04f, 38.32f, 46.52f, 37.872f)
                    curveTo(47.64f, 37.76f, 48.8f, 37.48f, 50f, 37.2f)
                    curveTo(53f, 36.5f, 56f, 36.5f, 59f, 39f)
                    lineTo(70f, 35.5f)
                    curveTo(72f, 34.9f, 74f, 35.8f, 73.6f, 38.1f)
                    curveTo(73f, 41f, 70.6f, 42.9f, 66.8f, 44.5f)
                    lineTo(61.1f, 47f)
                    curveTo(56.5f, 49.6f, 53.5f, 53.7f, 54.1f, 58.7f)
                    curveTo(55.1f, 65.3f, 60.4f, 68.4f, 65.7f, 70.1f)
                    quadTo(67.7f, 70.9f, 66f, 72.2f)
                    curveTo(57.7f, 78.1f, 42f, 83f, 29f, 78f)
                    close()
                }
                path(fill = SolidColor(Color.White)) {
                    moveTo(47f, 40f)
                    curveTo(41.3f, 33.8f, 34f, 32.1f, 29.2f, 34f)
                    curveTo(33.2f, 39.4f, 39.8f, 42.4f, 47f, 40f)
                    close()
                }
            }
        }.build()
    }

    val TabWorkspace: ImageVector by lazy {
        strokeIcon("TabWorkspace", 1.9f) {
            moveTo(3.5f, 7f)
            arcTo(2f, 2f, 0f, false, true, 5.5f, 5f)
            horizontalLineTo(9.5f)
            lineTo(11.5f, 7.5f)
            horizontalLineTo(18.5f)
            arcTo(2f, 2f, 0f, false, true, 20.5f, 9.5f)
            verticalLineTo(17.5f)
            arcTo(2f, 2f, 0f, false, true, 18.5f, 19.5f)
            horizontalLineTo(5.5f)
            arcTo(2f, 2f, 0f, false, true, 3.5f, 17.5f)
            close()
            moveTo(8f, 13.5f)
            horizontalLineTo(16f)
        }
    }

    val TabPackaging: ImageVector by lazy {
        strokeIcon("TabPackaging", 1.9f) {
            moveTo(12f, 3f)
            lineTo(20f, 7.5f)
            verticalLineTo(16.5f)
            lineTo(12f, 21f)
            lineTo(4f, 16.5f)
            verticalLineTo(7.5f)
            close()
            moveTo(12f, 12f)
            lineTo(20f, 7.5f)
            moveTo(12f, 12f)
            lineTo(4f, 7.5f)
            moveTo(12f, 12f)
            verticalLineTo(21f)
        }
    }

    val TabTools: ImageVector by lazy {
        strokeIcon("TabTools", 1.9f) {
            moveTo(14.7f, 6.3f)
            arcTo(1f, 1f, 0f, false, false, 14.7f, 7.7f)
            lineTo(16.3f, 9.3f)
            arcTo(1f, 1f, 0f, false, false, 17.7f, 9.3f)
            lineTo(20.6f, 6.4f)
            arcTo(5.2f, 5.2f, 0f, false, true, 13.5f, 13.5f)
            lineTo(7.2f, 19.8f)
            arcTo(2.1f, 2.1f, 0f, false, true, 4.2f, 16.8f)
            lineTo(10.5f, 10.5f)
            arcTo(5.2f, 5.2f, 0f, false, true, 17.6f, 3.4f)
            close()
        }
    }

    val TabSettings: ImageVector by lazy {
        strokeIcon("TabSettings", 1.9f) {
            moveTo(4f, 7f)
            horizontalLineTo(9f)
            moveTo(15f, 7f)
            horizontalLineTo(20f)
            moveTo(12f, 4.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 12f, 9.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 12f, 4.5f)
            close()
            moveTo(4f, 17f)
            horizontalLineTo(13f)
            moveTo(19f, 17f)
            horizontalLineTo(20f)
            moveTo(16f, 14.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 16f, 19.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 16f, 14.5f)
            close()
        }
    }

    val Project: ImageVector by lazy {
        strokeIcon("Project") {
            moveTo(4f, 6f)
            arcTo(2f, 2f, 0f, false, true, 6f, 4f)
            horizontalLineTo(18f)
            arcTo(2f, 2f, 0f, false, true, 20f, 6f)
            verticalLineTo(18f)
            arcTo(2f, 2f, 0f, false, true, 18f, 20f)
            horizontalLineTo(6f)
            arcTo(2f, 2f, 0f, false, true, 4f, 18f)
            close()
            moveTo(4f, 9.5f)
            horizontalLineTo(20f)
            moveTo(9.5f, 9.5f)
            verticalLineTo(20f)
        }
    }

    val Import: ImageVector by lazy {
        strokeIcon("Import", 1.9f) {
            moveTo(12f, 4f)
            verticalLineTo(15f)
            moveTo(7.5f, 10.5f)
            lineTo(12f, 15f)
            lineTo(16.5f, 10.5f)
            moveTo(4f, 16.5f)
            verticalLineTo(18.5f)
            arcTo(2f, 2f, 0f, false, false, 6f, 20.5f)
            horizontalLineTo(18f)
            arcTo(2f, 2f, 0f, false, false, 20f, 18.5f)
            verticalLineTo(16.5f)
        }
    }

    val Export: ImageVector by lazy {
        strokeIcon("Export", 1.9f) {
            moveTo(12f, 15.5f)
            verticalLineTo(4f)
            moveTo(7.5f, 8.5f)
            lineTo(12f, 4f)
            lineTo(16.5f, 8.5f)
            moveTo(4f, 16.5f)
            verticalLineTo(18.5f)
            arcTo(2f, 2f, 0f, false, false, 6f, 20.5f)
            horizontalLineTo(18f)
            arcTo(2f, 2f, 0f, false, false, 20f, 18.5f)
            verticalLineTo(16.5f)
        }
    }

    val Unpack: ImageVector by lazy {
        strokeIcon("Unpack") {
            moveTo(4.5f, 9.5f)
            verticalLineTo(17.5f)
            arcTo(2f, 2f, 0f, false, false, 6.5f, 19.5f)
            horizontalLineTo(17.5f)
            arcTo(2f, 2f, 0f, false, false, 19.5f, 17.5f)
            verticalLineTo(9.5f)
            moveTo(3.5f, 9.5f)
            lineTo(6.5f, 5f)
            horizontalLineTo(17.5f)
            lineTo(20.5f, 9.5f)
            close()
            moveTo(12f, 12.5f)
            verticalLineTo(16.5f)
            moveTo(9.5f, 14.5f)
            lineTo(12f, 12f)
            lineTo(14.5f, 14.5f)
        }
    }

    val Pack: ImageVector by lazy {
        strokeIcon("Pack") {
            moveTo(4.5f, 9.5f)
            verticalLineTo(17.5f)
            arcTo(2f, 2f, 0f, false, false, 6.5f, 19.5f)
            horizontalLineTo(17.5f)
            arcTo(2f, 2f, 0f, false, false, 19.5f, 17.5f)
            verticalLineTo(9.5f)
            moveTo(3.5f, 9.5f)
            lineTo(6.5f, 5f)
            horizontalLineTo(17.5f)
            lineTo(20.5f, 9.5f)
            close()
            moveTo(12f, 12f)
            verticalLineTo(16.5f)
            moveTo(9.5f, 14f)
            lineTo(12f, 16.5f)
            lineTo(14.5f, 14f)
        }
    }

    val Convert: ImageVector by lazy {
        strokeIcon("Convert") {
            moveTo(4f, 8f)
            horizontalLineTo(18.5f)
            moveTo(15f, 4.5f)
            lineTo(18.5f, 8f)
            lineTo(15f, 11.5f)
            moveTo(20f, 16f)
            horizontalLineTo(5.5f)
            moveTo(9f, 12.5f)
            lineTo(5.5f, 16f)
            lineTo(9f, 19.5f)
        }
    }

    val Super: ImageVector by lazy {
        strokeIcon("Super") {
            moveTo(12f, 3f)
            lineTo(21f, 7.5f)
            lineTo(12f, 12f)
            lineTo(3f, 7.5f)
            close()
            moveTo(3f, 12f)
            lineTo(12f, 16.5f)
            lineTo(21f, 12f)
            moveTo(3f, 16.5f)
            lineTo(12f, 21f)
            lineTo(21f, 16.5f)
        }
    }

    val Zip: ImageVector by lazy {
        strokeIcon("Zip") {
            moveTo(6f, 3f)
            horizontalLineTo(15f)
            lineTo(19f, 7f)
            verticalLineTo(19f)
            arcTo(2f, 2f, 0f, false, true, 17f, 21f)
            horizontalLineTo(6f)
            arcTo(2f, 2f, 0f, false, true, 4f, 19f)
            verticalLineTo(5f)
            arcTo(2f, 2f, 0f, false, true, 6f, 3f)
            close()
            moveTo(10f, 6.5f)
            horizontalLineTo(12f)
            moveTo(10f, 9.5f)
            horizontalLineTo(12f)
            moveTo(10f, 12.5f)
            horizontalLineTo(12f)
            moveTo(9.5f, 15.5f)
            horizontalLineTo(12.5f)
            verticalLineTo(18f)
            horizontalLineTo(9.5f)
            close()
        }
    }

    val Apk: ImageVector by lazy {
        strokeIcon("Apk") {
            moveTo(7f, 10f)
            arcTo(5f, 5f, 0f, false, true, 17f, 10f)
            verticalLineTo(18f)
            arcTo(2f, 2f, 0f, false, true, 15f, 20f)
            horizontalLineTo(9f)
            arcTo(2f, 2f, 0f, false, true, 7f, 18f)
            close()
            moveTo(7f, 10.5f)
            horizontalLineTo(17f)
            moveTo(9f, 5.5f)
            lineTo(7.5f, 3.5f)
            moveTo(15f, 5.5f)
            lineTo(16.5f, 3.5f)
            moveTo(10f, 14.5f)
            horizontalLineTo(14f)
        }
    }

    val Folder: ImageVector by lazy {
        strokeIcon("Folder") {
            moveTo(3.5f, 6.5f)
            arcTo(2f, 2f, 0f, false, true, 5.5f, 4.5f)
            horizontalLineTo(9.5f)
            lineTo(11.5f, 7f)
            horizontalLineTo(18.5f)
            arcTo(2f, 2f, 0f, false, true, 20.5f, 9f)
            verticalLineTo(17.5f)
            arcTo(2f, 2f, 0f, false, true, 18.5f, 19.5f)
            horizontalLineTo(5.5f)
            arcTo(2f, 2f, 0f, false, true, 3.5f, 17.5f)
            close()
        }
    }

    val File: ImageVector by lazy {
        strokeIcon("File") {
            moveTo(14f, 3f)
            horizontalLineTo(7f)
            arcTo(2f, 2f, 0f, false, false, 5f, 5f)
            verticalLineTo(19f)
            arcTo(2f, 2f, 0f, false, false, 7f, 21f)
            horizontalLineTo(17f)
            arcTo(2f, 2f, 0f, false, false, 19f, 19f)
            verticalLineTo(8f)
            close()
            moveTo(14f, 3f)
            verticalLineTo(8f)
            horizontalLineTo(19f)
        }
    }

    val FileCode: ImageVector by lazy {
        strokeIcon("FileCode") {
            moveTo(14f, 3f)
            horizontalLineTo(7f)
            arcTo(2f, 2f, 0f, false, false, 5f, 5f)
            verticalLineTo(19f)
            arcTo(2f, 2f, 0f, false, false, 7f, 21f)
            horizontalLineTo(17f)
            arcTo(2f, 2f, 0f, false, false, 19f, 19f)
            verticalLineTo(8f)
            close()
            moveTo(14f, 3f)
            verticalLineTo(8f)
            horizontalLineTo(19f)
            moveTo(10f, 13f)
            lineTo(8.2f, 14.8f)
            lineTo(10f, 16.6f)
            moveTo(14f, 13f)
            lineTo(15.8f, 14.8f)
            lineTo(14f, 16.6f)
        }
    }

    val Edit: ImageVector by lazy {
        strokeIcon("Edit") {
            moveTo(4f, 20f)
            horizontalLineTo(8f)
            lineTo(19f, 9f)
            arcTo(2.12f, 2.12f, 0f, false, false, 16f, 6f)
            lineTo(5f, 17f)
            close()
            moveTo(13.5f, 8.5f)
            lineTo(16.5f, 11.5f)
        }
    }

    val Trash: ImageVector by lazy {
        strokeIcon("Trash") {
            moveTo(4f, 7f)
            horizontalLineTo(20f)
            moveTo(9f, 7f)
            verticalLineTo(4.5f)
            arcTo(1f, 1f, 0f, false, true, 10f, 3.5f)
            horizontalLineTo(14f)
            arcTo(1f, 1f, 0f, false, true, 15f, 4.5f)
            verticalLineTo(7f)
            moveTo(6.5f, 7f)
            lineTo(7.5f, 19.5f)
            arcTo(1.5f, 1.5f, 0f, false, false, 9f, 21f)
            horizontalLineTo(15f)
            arcTo(1.5f, 1.5f, 0f, false, false, 16.5f, 19.5f)
            lineTo(17.5f, 7f)
        }
    }

    val Refresh: ImageVector by lazy {
        strokeIcon("Refresh", 1.9f) {
            moveTo(20f, 12f)
            arcTo(8f, 8f, 0f, true, true, 17.6f, 6.3f)
            moveTo(20f, 4f)
            verticalLineTo(9f)
            horizontalLineTo(15f)
        }
    }

    val Inspect: ImageVector by lazy {
        strokeIcon("Inspect") {
            moveTo(10.5f, 4.5f)
            arcTo(6f, 6f, 0f, true, false, 10.5f, 16.5f)
            arcTo(6f, 6f, 0f, true, false, 10.5f, 4.5f)
            close()
            moveTo(15f, 15f)
            lineTo(20f, 20f)
            moveTo(8f, 10.5f)
            horizontalLineTo(13f)
            moveTo(10.5f, 8f)
            verticalLineTo(13f)
        }
    }

    val Calculator: ImageVector by lazy {
        strokeIcon("Calculator") {
            moveTo(6f, 3f)
            horizontalLineTo(18f)
            arcTo(2f, 2f, 0f, false, true, 20f, 5f)
            verticalLineTo(19f)
            arcTo(2f, 2f, 0f, false, true, 18f, 21f)
            horizontalLineTo(6f)
            arcTo(2f, 2f, 0f, false, true, 4f, 19f)
            verticalLineTo(5f)
            arcTo(2f, 2f, 0f, false, true, 6f, 3f)
            close()
            moveTo(7.5f, 6.5f)
            horizontalLineTo(16.5f)
            verticalLineTo(10f)
            horizontalLineTo(7.5f)
            close()
            moveTo(8f, 13.5f)
            horizontalLineTo(9.5f)
            moveTo(12f, 13.5f)
            horizontalLineTo(13.5f)
            moveTo(16f, 13.5f)
            verticalLineTo(17.5f)
            moveTo(8f, 17f)
            horizontalLineTo(13.5f)
        }
    }

    val Merge: ImageVector by lazy {
        strokeIcon("Merge") {
            moveTo(7f, 4f)
            verticalLineTo(9f)
            curveTo(7f, 11.5f, 9.5f, 13f, 12f, 13f)
            moveTo(17f, 4f)
            verticalLineTo(9f)
            curveTo(17f, 11.5f, 14.5f, 13f, 12f, 13f)
            verticalLineTo(20f)
            moveTo(9f, 17f)
            lineTo(12f, 20f)
            lineTo(15f, 17f)
        }
    }

    val Trim: ImageVector by lazy {
        strokeIcon("Trim") {
            moveTo(7f, 4.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 7f, 9.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 7f, 4.5f)
            close()
            moveTo(7f, 14.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 7f, 19.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 7f, 14.5f)
            close()
            moveTo(9.2f, 8.5f)
            lineTo(19.5f, 17.5f)
            moveTo(9.2f, 15.5f)
            lineTo(19.5f, 6.5f)
        }
    }

    val Fstab: ImageVector by lazy {
        strokeIcon("Fstab") {
            moveTo(4f, 5f)
            horizontalLineTo(20f)
            arcTo(1.5f, 1.5f, 0f, false, true, 21.5f, 6.5f)
            verticalLineTo(17.5f)
            arcTo(1.5f, 1.5f, 0f, false, true, 20f, 19f)
            horizontalLineTo(4f)
            arcTo(1.5f, 1.5f, 0f, false, true, 2.5f, 17.5f)
            verticalLineTo(6.5f)
            arcTo(1.5f, 1.5f, 0f, false, true, 4f, 5f)
            close()
            moveTo(2.5f, 10f)
            horizontalLineTo(21.5f)
            moveTo(2.5f, 14.5f)
            horizontalLineTo(21.5f)
            moveTo(9f, 10f)
            verticalLineTo(19f)
        }
    }

    val Vbmeta: ImageVector by lazy {
        strokeIcon("Vbmeta") {
            moveTo(12f, 3f)
            lineTo(19f, 6f)
            verticalLineTo(11.5f)
            curveTo(19f, 16.1f, 15.9f, 19.7f, 12f, 21f)
            curveTo(8.1f, 19.7f, 5f, 16.1f, 5f, 11.5f)
            verticalLineTo(6f)
            close()
            moveTo(9.5f, 12.2f)
            horizontalLineTo(14.5f)
            verticalLineTo(15.5f)
            horizontalLineTo(9.5f)
            close()
            moveTo(10.5f, 12.2f)
            verticalLineTo(10.5f)
            arcTo(1.5f, 1.5f, 0f, false, true, 13.5f, 10.5f)
            verticalLineTo(12.2f)
        }
    }

    val Shield: ImageVector by lazy {
        strokeIcon("Shield") {
            moveTo(12f, 3f)
            lineTo(19f, 6f)
            verticalLineTo(11.5f)
            curveTo(19f, 16.1f, 15.9f, 19.7f, 12f, 21f)
            curveTo(8.1f, 19.7f, 5f, 16.1f, 5f, 11.5f)
            verticalLineTo(6f)
            close()
            moveTo(9.2f, 12f)
            lineTo(11.2f, 14f)
            lineTo(15.2f, 10f)
        }
    }

    val Archive: ImageVector by lazy {
        strokeIcon("Archive") {
            moveTo(3.5f, 5f)
            horizontalLineTo(20.5f)
            verticalLineTo(9f)
            horizontalLineTo(3.5f)
            close()
            moveTo(5f, 9f)
            verticalLineTo(18f)
            arcTo(2f, 2f, 0f, false, false, 7f, 20f)
            horizontalLineTo(17f)
            arcTo(2f, 2f, 0f, false, false, 19f, 18f)
            verticalLineTo(9f)
            moveTo(10f, 13f)
            horizontalLineTo(14f)
        }
    }

    val Terminal: ImageVector by lazy {
        strokeIcon("Terminal", 1.9f) {
            moveTo(4f, 5f)
            horizontalLineTo(20f)
            arcTo(2f, 2f, 0f, false, true, 22f, 7f)
            verticalLineTo(17f)
            arcTo(2f, 2f, 0f, false, true, 20f, 19f)
            horizontalLineTo(4f)
            arcTo(2f, 2f, 0f, false, true, 2f, 17f)
            verticalLineTo(7f)
            arcTo(2f, 2f, 0f, false, true, 4f, 5f)
            close()
            moveTo(7f, 10f)
            lineTo(10f, 12.5f)
            lineTo(7f, 15f)
            moveTo(12.5f, 15f)
            horizontalLineTo(17f)
        }
    }

    val Palette: ImageVector by lazy {
        ImageVector.Builder(
            name = "Palette",
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f,
        ).apply {
            path(
                stroke = SolidColor(Color.Black),
                strokeLineWidth = 1.85f,
                strokeLineCap = StrokeCap.Round,
                strokeLineJoin = StrokeJoin.Round,
            ) {
                moveTo(12f, 3f)
                arcTo(9f, 9f, 0f, true, false, 12f, 21f)
                arcTo(2.2f, 2.2f, 0f, false, false, 14.2f, 18.8f)
                curveTo(14.2f, 18.2f, 14f, 17.7f, 13.7f, 17.3f)
                curveTo(13.4f, 16.9f, 13.3f, 16.4f, 13.5f, 15.9f)
                curveTo(13.8f, 15.3f, 14.5f, 15f, 15.2f, 15f)
                horizontalLineTo(17.5f)
                arcTo(3.5f, 3.5f, 0f, false, false, 21f, 11.5f)
                curveTo(21f, 6.8f, 17f, 3f, 12f, 3f)
                close()
            }
            path(fill = SolidColor(Color.Black), pathFillType = PathFillType.NonZero) {
                moveTo(7.5f, 11.5f)
                arcTo(1.1f, 1.1f, 0f, true, true, 7.5f, 9.3f)
                arcTo(1.1f, 1.1f, 0f, true, true, 7.5f, 11.5f)
                moveTo(10.5f, 8.2f)
                arcTo(1.1f, 1.1f, 0f, true, true, 10.5f, 6f)
                arcTo(1.1f, 1.1f, 0f, true, true, 10.5f, 8.2f)
                moveTo(15f, 8.5f)
                arcTo(1.1f, 1.1f, 0f, true, true, 15f, 6.3f)
                arcTo(1.1f, 1.1f, 0f, true, true, 15f, 8.5f)
            }
        }.build()
    }

    val Play: ImageVector by lazy {
        strokeIcon("Play", 1.9f) {
            moveTo(7f, 5f)
            lineTo(19f, 12f)
            lineTo(7f, 19f)
            close()
        }
    }

    val Stop: ImageVector by lazy {
        strokeIcon("Stop", 1.9f) {
            moveTo(6.5f, 6.5f)
            horizontalLineTo(17.5f)
            verticalLineTo(17.5f)
            horizontalLineTo(6.5f)
            close()
        }
    }

    val Check: ImageVector by lazy {
        strokeIcon("Check", 2.0f) {
            moveTo(5f, 12.5f)
            lineTo(9.8f, 17.3f)
            lineTo(19.2f, 7.2f)
        }
    }

    val Close: ImageVector by lazy {
        strokeIcon("Close", 2.0f) {
            moveTo(6f, 6f)
            lineTo(18f, 18f)
            moveTo(18f, 6f)
            lineTo(6f, 18f)
        }
    }

    val ChevronRight: ImageVector by lazy {
        strokeIcon("ChevronRight", 2.0f) {
            moveTo(9.5f, 6.5f)
            lineTo(15f, 12f)
            lineTo(9.5f, 17.5f)
        }
    }

    val ChevronDown: ImageVector by lazy {
        strokeIcon("ChevronDown", 2.0f) {
            moveTo(6.5f, 9.5f)
            lineTo(12f, 15f)
            lineTo(17.5f, 9.5f)
        }
    }

    val Copy: ImageVector by lazy {
        strokeIcon("Copy") {
            moveTo(9f, 9f)
            horizontalLineTo(19f)
            arcTo(2f, 2f, 0f, false, true, 21f, 11f)
            verticalLineTo(19f)
            arcTo(2f, 2f, 0f, false, true, 19f, 21f)
            horizontalLineTo(9f)
            arcTo(2f, 2f, 0f, false, true, 7f, 19f)
            verticalLineTo(11f)
            arcTo(2f, 2f, 0f, false, true, 9f, 9f)
            close()
            moveTo(5f, 15f)
            horizontalLineTo(4f)
            arcTo(2f, 2f, 0f, false, true, 2f, 13f)
            verticalLineTo(5f)
            arcTo(2f, 2f, 0f, false, true, 4f, 3f)
            horizontalLineTo(12f)
            arcTo(2f, 2f, 0f, false, true, 14f, 5f)
            verticalLineTo(6f)
        }
    }

    val Share: ImageVector by lazy {
        strokeIcon("Share") {
            moveTo(18f, 5.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 18f, 10.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 18f, 5.5f)
            moveTo(6f, 9.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 6f, 14.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 6f, 9.5f)
            moveTo(18f, 13.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 18f, 18.5f)
            arcTo(2.5f, 2.5f, 0f, true, false, 18f, 13.5f)
            moveTo(8.3f, 11f)
            lineTo(15.7f, 8.8f)
            moveTo(8.3f, 13f)
            lineTo(15.7f, 15.2f)
        }
    }

    val Plus: ImageVector by lazy {
        strokeIcon("Plus", 2.0f) {
            moveTo(12f, 5f)
            verticalLineTo(19f)
            moveTo(5f, 12f)
            horizontalLineTo(19f)
        }
    }

    val Storage: ImageVector by lazy {
        strokeIcon("Storage") {
            moveTo(4f, 7f)
            arcTo(2f, 2f, 0f, false, true, 6f, 5f)
            horizontalLineTo(18f)
            arcTo(2f, 2f, 0f, false, true, 20f, 7f)
            verticalLineTo(17f)
            arcTo(2f, 2f, 0f, false, true, 18f, 19f)
            horizontalLineTo(6f)
            arcTo(2f, 2f, 0f, false, true, 4f, 17f)
            close()
            moveTo(4f, 13f)
            horizontalLineTo(20f)
            moveTo(8f, 16f)
            horizontalLineTo(10f)
        }
    }

    val Cpu: ImageVector by lazy {
        strokeIcon("Cpu") {
            moveTo(7.5f, 7.5f)
            horizontalLineTo(16.5f)
            verticalLineTo(16.5f)
            horizontalLineTo(7.5f)
            close()
            moveTo(10f, 10f)
            horizontalLineTo(14f)
            verticalLineTo(14f)
            horizontalLineTo(10f)
            close()
            moveTo(10f, 4f)
            verticalLineTo(7.5f)
            moveTo(14f, 4f)
            verticalLineTo(7.5f)
            moveTo(10f, 16.5f)
            verticalLineTo(20f)
            moveTo(14f, 16.5f)
            verticalLineTo(20f)
            moveTo(4f, 10f)
            horizontalLineTo(7.5f)
            moveTo(4f, 14f)
            horizontalLineTo(7.5f)
            moveTo(16.5f, 10f)
            horizontalLineTo(20f)
            moveTo(16.5f, 14f)
            horizontalLineTo(20f)
        }
    }

    val Info: ImageVector by lazy {
        strokeIcon("Info") {
            moveTo(12f, 3.5f)
            arcTo(8.5f, 8.5f, 0f, true, false, 12f, 20.5f)
            arcTo(8.5f, 8.5f, 0f, true, false, 12f, 3.5f)
            close()
            moveTo(12f, 11f)
            verticalLineTo(16f)
            moveTo(12f, 8f)
            verticalLineTo(8.5f)
        }
    }

    val Warning: ImageVector by lazy {
        strokeIcon("Warning") {
            moveTo(12f, 3.8f)
            lineTo(20.5f, 19f)
            horizontalLineTo(3.5f)
            close()
            moveTo(12f, 9.5f)
            verticalLineTo(13.5f)
            moveTo(12f, 16.3f)
            verticalLineTo(16.8f)
        }
    }

    val Restore: ImageVector by lazy {
        strokeIcon("Restore", 1.9f) {
            moveTo(4f, 12f)
            arcTo(8f, 8f, 0f, true, false, 6.4f, 6.3f)
            moveTo(4f, 4f)
            verticalLineTo(9f)
            horizontalLineTo(9f)
            moveTo(12f, 8.5f)
            verticalLineTo(12.5f)
            lineTo(14.8f, 14.2f)
        }
    }

    val Search: ImageVector by lazy {
        strokeIcon("Search") {
            moveTo(11f, 4.5f)
            arcTo(6.5f, 6.5f, 0f, true, false, 11f, 17.5f)
            arcTo(6.5f, 6.5f, 0f, true, false, 11f, 4.5f)
            close()
            moveTo(16f, 16f)
            lineTo(20f, 20f)
        }
    }

    val Layers: ImageVector by lazy {
        strokeIcon("Layers") {
            moveTo(12f, 4f)
            lineTo(20.5f, 8.5f)
            lineTo(12f, 13f)
            lineTo(3.5f, 8.5f)
            close()
            moveTo(3.5f, 13.5f)
            lineTo(12f, 18f)
            lineTo(20.5f, 13.5f)
        }
    }
}
