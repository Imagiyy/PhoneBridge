package com.phonebridge.android

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/**
 * Unified 3-color PhoneBridge palette (shared with the Linux GTK4 desktop GUI):
 * 1. Base dark surface: #0E1116 (elevated tonal cards #161B22)
 * 2. Crisp foreground ink: #F1F5F9
 * 3. Teal-cyan accent: #2DD4BF
 */
object BridgePalette {
    val Base = Color(0xFF0E1116)
    val Card = Color(0xFF161B22)
    val Ink = Color(0xFFF1F5F9)
    val MutedInk = Color(0xFF94A3B8)
    val Accent = Color(0xFF2DD4BF)
}

private val ThreeColorScheme = darkColorScheme(
    primary = BridgePalette.Accent,
    onPrimary = BridgePalette.Base,
    primaryContainer = BridgePalette.Card,
    onPrimaryContainer = BridgePalette.Accent,
    secondary = BridgePalette.Accent,
    onSecondary = BridgePalette.Base,
    secondaryContainer = BridgePalette.Card,
    onSecondaryContainer = BridgePalette.Ink,
    background = BridgePalette.Base,
    onBackground = BridgePalette.Ink,
    surface = BridgePalette.Base,
    onSurface = BridgePalette.Ink,
    surfaceVariant = BridgePalette.Card,
    onSurfaceVariant = BridgePalette.MutedInk,
    outline = BridgePalette.Accent.copy(alpha = 0.35f),
)

@Composable
fun PhoneBridgeTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = ThreeColorScheme,
        content = content,
    )
}

