package com.phonebridge.android

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.TextFieldColors
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/**
 * Wa-modern Japanese palette (synchronized with the desktop GTK4 theme
 * in desktop/phonebridge_gui.py):
 *  - Kon/Ai indigo (紺/藍) deep indigo surfaces, derived in lightness steps
 *  - Kinari (生成り) warm washi-paper text
 *  - Shu-iro (朱色) vermilion accent — the hanko-seal red
 *  - Yamabuki (山吹) gold for warnings, Matcha (抹茶) green for success,
 *    Akane (茜) madder red for danger
 *
 * Contrast targets (WCAG): body/muted text >= 7:1 on their surfaces;
 * borders, dividers and tracks >= 2:1 against adjacent surfaces.
 * Accent fills use Shu with near-black warm ink (5:1); accent text on
 * dark surfaces uses the lighter ShuBright tint (>= 4.8:1).
 */
object BridgePalette {
    val Base = Color(0xFF12222C) // Kon, deepened
    val Sidebar = Color(0xFF162933) // Kon/Ai mix
    val Card = Color(0xFF1B303E) // Ai, darkened step
    val CardBorder = Color(0xFF41697C) // Ai tint
    val Recessed = Color(0xFF0E1B23) // Kon, deepened
    val ButtonBg = Color(0xFF2C4C5E) // Ai tint
    val ButtonBorder = Color(0xFF5A8296) // Ai tint
    val ArtBg = Color(0xFF24404F) // Ai tint
    val DisabledBg = Color(0xFF1A2B36)
    val DisabledBorder = Color(0xFF38505F)
    val DisabledInk = Color(0xFFA9BBA6) // Kinari tinted towards Matcha
    val Track = Color(0xFF3A6074) // Ai tint
    val TrackBorder = Color(0xFF7FA0B2) // Ai tint
    val Ink = Color(0xFFF7F1E3) // Kinari, warm washi paper
    val BodyInk = Color(0xFFE7DEC8) // Kinari step
    val MutedInk = Color(0xFFC0C9B0) // Kinari towards Matcha
    val Accent = Color(0xFFEB471F) // Shu-iro vermilion
    val AccentBright = Color(0xFFF2764A) // Shu tint, for text on dark
    val AccentDarkInk = Color(0xFF140D0A) // warm Sumi near-black
    val Amber = Color(0xFFD8A431) // Yamabuki gold
    val Danger = Color(0xFFEE9A8F) // Akane tint, for text on dark
    val DangerBorder = Color(0xFFA93838) // Akane madder red
    val DangerBg = Color(0xFF33191B) // Akane, deepened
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
    onError = BridgePalette.Ink,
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
