package com.phonebridge.android

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/**
 * Unified dark obsidian + slate + teal-cyan PhoneBridge palette
 * (shared across desktop GTK4 and Android Jetpack Compose).
 */
object BridgePalette {
    val Base = Color(0xFF0D1117)
    val Sidebar = Color(0xFF0B0F14)
    val Card = Color(0xFF131820)
    val CardBorder = Color(0xFF1E2632)
    val ButtonBg = Color(0xFF1C2430)
    val ButtonBorder = Color(0xFF2A3544)
    val Track = Color(0xFF222B38)
    val Ink = Color(0xFFF1F5F9)
    val MutedInk = Color(0xFF7D8899)
    val Accent = Color(0xFF2DD4BF)
    val AccentDarkInk = Color(0xFF091015)
    val Amber = Color(0xFFF5B928)
    val Danger = Color(0xFFF87171)
}

private val PhoneBridgeColorScheme = darkColorScheme(
    primary = BridgePalette.Accent,
    onPrimary = BridgePalette.AccentDarkInk,
    primaryContainer = BridgePalette.Card,
    onPrimaryContainer = BridgePalette.Accent,
    secondary = BridgePalette.Accent,
    onSecondary = BridgePalette.AccentDarkInk,
    secondaryContainer = BridgePalette.ButtonBg,
    onSecondaryContainer = BridgePalette.Ink,
    background = BridgePalette.Base,
    onBackground = BridgePalette.Ink,
    surface = BridgePalette.Base,
    onSurface = BridgePalette.Ink,
    surfaceVariant = BridgePalette.Card,
    onSurfaceVariant = BridgePalette.MutedInk,
    outline = BridgePalette.CardBorder,
)

@Composable
fun PhoneBridgeTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = PhoneBridgeColorScheme,
        content = content,
    )
}
