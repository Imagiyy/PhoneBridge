package com.phonebridge.android

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.TextFieldColors
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/**
 * High-contrast dark obsidian + slate + teal-cyan PhoneBridge palette
 * (synchronized with the desktop GTK4 theme in desktop/phonebridge_gui.py).
 *
 * Contrast targets (WCAG): body/muted text >= 7:1 on their surfaces;
 * borders, dividers and tracks >= 2:1 against adjacent surfaces so cards,
 * buttons and separators stay visible instead of blending into the background.
 */
object BridgePalette {
    val Base = Color(0xFF0A0F16)
    val Sidebar = Color(0xFF101826)
    val Card = Color(0xFF182334)
    val CardBorder = Color(0xFF415A78)
    val Recessed = Color(0xFF0C121C)
    val ButtonBg = Color(0xFF24344A)
    val ButtonBorder = Color(0xFF556F8F)
    val ArtBg = Color(0xFF223750)
    val DisabledBg = Color(0xFF1B2635)
    val DisabledBorder = Color(0xFF3D546F)
    val DisabledInk = Color(0xFFB3C5D9)
    val Track = Color(0xFF3A5474)
    val TrackBorder = Color(0xFF6B84A3)
    val Ink = Color(0xFFF8FAFC)
    val BodyInk = Color(0xFFD9E2EE)
    val MutedInk = Color(0xFFB6C7DB)
    val Accent = Color(0xFF2DD4BF)
    val AccentBright = Color(0xFF5EEAD4)
    val AccentDarkInk = Color(0xFF051314)
    val Amber = Color(0xFFFCD34D)
    val Danger = Color(0xFFFCA5A5)
    val DangerBorder = Color(0xFFF87171)
    val DangerBg = Color(0xFF261922)
}

private val PhoneBridgeColorScheme = darkColorScheme(
    primary = BridgePalette.Accent,
    onPrimary = BridgePalette.AccentDarkInk,
    primaryContainer = BridgePalette.Card,
    onPrimaryContainer = BridgePalette.AccentBright,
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
    surfaceContainerLowest = BridgePalette.Recessed,
    surfaceContainerLow = BridgePalette.Sidebar,
    surfaceContainer = BridgePalette.Card,
    surfaceContainerHigh = BridgePalette.ButtonBg,
    surfaceContainerHighest = BridgePalette.Track,
    outline = BridgePalette.CardBorder,
    outlineVariant = BridgePalette.CardBorder,
    error = BridgePalette.DangerBorder,
    onError = BridgePalette.Base,
    errorContainer = BridgePalette.DangerBg,
    onErrorContainer = BridgePalette.Danger,
)

@Composable
fun bridgeTextFieldColors(): TextFieldColors = OutlinedTextFieldDefaults.colors(
    focusedTextColor = BridgePalette.Ink,
    unfocusedTextColor = BridgePalette.Ink,
    focusedContainerColor = BridgePalette.Recessed,
    unfocusedContainerColor = BridgePalette.Recessed,
    focusedBorderColor = BridgePalette.Accent,
    unfocusedBorderColor = BridgePalette.ButtonBorder,
    focusedLabelColor = BridgePalette.AccentBright,
    unfocusedLabelColor = BridgePalette.MutedInk,
    focusedPlaceholderColor = BridgePalette.DisabledInk,
    unfocusedPlaceholderColor = BridgePalette.DisabledInk,
    disabledTextColor = BridgePalette.DisabledInk,
    disabledContainerColor = BridgePalette.Recessed,
    disabledBorderColor = BridgePalette.DisabledBorder,
    disabledLabelColor = BridgePalette.DisabledInk,
    disabledPlaceholderColor = BridgePalette.DisabledInk,
    cursorColor = BridgePalette.Accent,
)

@Composable
fun PhoneBridgeTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = PhoneBridgeColorScheme,
        content = content,
    )
}
