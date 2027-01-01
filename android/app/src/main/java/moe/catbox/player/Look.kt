package moe.catbox.player

import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.LocalActivity
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import uniffi.catbox_mobile.LookView

/** What the look in use says, or the desktop player's own. */
object Look {
    private val view get() = App.instance.looks.view
    /** Of the cover, if the look wants that. */
    var ofCover by mutableStateOf<Color?>(null)

    val background get() = color(0xFF111215) { it.background[0] }
    val bar get() = color(0xFF18191D) { it.bar }
    val raised get() = color(0xFF24252B) { it.raised }
    val line get() = color(0xFF292A31) { it.line }
    val text get() = color(0xFFE4E4E8) { it.text }
    val dim get() = color(0xFF9698A3) { it.dim }
    val error get() = color(0xFFF2777A) { it.error }
    val accent get() = ofCover?.takeIf { view?.accentOfCover == true } ?: color(0xFFF2B544) { it.accent }
    val light get() = view?.light == true
    val corners get() = view?.corners ?: 1f
    val textSize get() = view?.textSize ?: 1f
    val lyricsSize get() = view?.lyricsSize ?: 1f
    /** For what is a circle or has round ends. */
    val pill get() = RoundedCornerShape((50 * corners).toInt().coerceIn(0, 50))

    private fun color(usual: Long, of: (LookView) -> UInt) = view?.let { Color(of(it).toInt()) } ?: Color(usual)
}

fun rounded(size: Int) = RoundedCornerShape((size * Look.corners).dp)

@Composable
fun PlayerTheme(playing: String?, content: @Composable () -> Unit) {
    val activity = LocalActivity.current as? ComponentActivity
    val light = Look.light
    LaunchedEffect(light) {
        val clear = android.graphics.Color.TRANSPARENT
        val bars = if (light) SystemBarStyle.light(clear, clear) else SystemBarStyle.dark(clear)
        activity?.enableEdgeToEdge(bars, bars)
    }
    val wanted = App.instance.looks.view?.accentOfCover == true
    LaunchedEffect(playing, wanted, light) {
        Look.ofCover = if (wanted && playing != null) App.instance.covers.vivid(playing, light) else null
    }
    val density = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(density.density, density.fontScale * Look.textSize)) {
        Colored(content)
    }
}

@Composable
private fun Colored(content: @Composable () -> Unit) = MaterialTheme(
    colorScheme = darkColorScheme(
        primary = Look.accent,
        onPrimary = Look.background,
        primaryContainer = Look.raised,
        onPrimaryContainer = Look.text,
        secondaryContainer = Look.raised,
        onSecondaryContainer = Look.accent,
        background = Look.background,
        onBackground = Look.text,
        surface = Look.background,
        onSurface = Look.text,
        surfaceVariant = Look.raised,
        onSurfaceVariant = Look.dim,
        surfaceContainerLow = Look.bar,
        surfaceContainer = Look.bar,
        surfaceContainerHigh = Look.bar,
        surfaceContainerHighest = Look.raised,
        inverseSurface = Look.raised,
        inverseOnSurface = Look.text,
        outline = Look.dim,
        outlineVariant = Look.line,
        error = Look.error,
    ),
    content = content,
)

/**
 * The controls are those of the desktop player. The others are from Google's
 * Material Icons, under the Apache License 2.0.
 */
object Icons {
    val play = icon("M7 4 L20 12 L7 20 Z")
    val pause = icon("M6 4 H10 V20 H6 Z M14 4 H18 V20 H14 Z")
    val next = icon("M5 5 L15 12 L5 19 Z M16 5 H19 V19 H16 Z")
    val previous = icon("M19 5 L9 12 L19 19 Z M5 5 H8 V19 H5 Z")
    val heart = icon("M12 20.5 L10.6 19.2 C5.4 14.5 2 11.4 2 7.6 C2 4.5 4.4 2.1 7.5 2.1 C9.2 2.1 10.9 2.9 12 4.2 C13.1 2.9 14.8 2.1 16.5 2.1 C19.6 2.1 22 4.5 22 7.6 C22 11.4 18.6 14.5 13.4 19.2 Z")
    val shuffle = icon("M16 4 L21 8 L16 12 V9.2 H14.2 L7.6 17.2 H3 V14.8 H6.4 L13 6.8 H16 Z M3 6.8 H7.6 L9.7 9.3 L8.2 11.1 L6.4 9.2 H3 Z M12.7 13 L14.2 14.8 H16 V12 L21 16 L16 20 V17.2 H13 L11.2 14.9 Z")
    val repeat = icon("M7 6 H17 V3 L22 7.2 L17 11.4 V8.4 H7 V12 H4.6 V8.4 C4.6 7 5.6 6 7 6 Z M17 18 H7 V21 L2 16.8 L7 12.6 V15.6 H17 V12 H19.4 V15.6 C19.4 17 18.4 18 17 18 Z")
    val close = icon("M5 6.4 L6.4 5 L12 10.6 L17.6 5 L19 6.4 L13.4 12 L19 17.6 L17.6 19 L12 13.4 L6.4 19 L5 17.6 L10.6 12 Z")
    val lyrics = icon("M4 5 H20 V7 H4 Z M4 9 H15 V11 H4 Z M4 13 H20 V15 H4 Z M4 17 H12 V19 H4 Z")
    val plus = icon("M11 5 H13 V11 H19 V13 H13 V19 H11 V13 H5 V11 H11 Z")
    val down = icon("M5 8.4 L6.4 7 L12 12.6 L17.6 7 L19 8.4 L12 15.4 Z")
    val arrowUp = icon("M11 20 V7.8 L5.4 13.4 L4 12 L12 4 L20 12 L18.6 13.4 L13 7.8 V20 Z")
    val back = icon("M20 11 H7.8 L13.4 5.4 L12 4 L4 12 L12 20 L13.4 18.6 L7.8 13 H20 Z")
    val grid = icon("M5 4 H10 A1 1 0 0 1 11 5 V10 A1 1 0 0 1 10 11 H5 A1 1 0 0 1 4 10 V5 A1 1 0 0 1 5 4 Z M14 4 H19 A1 1 0 0 1 20 5 V10 A1 1 0 0 1 19 11 H14 A1 1 0 0 1 13 10 V5 A1 1 0 0 1 14 4 Z M5 13 H10 A1 1 0 0 1 11 14 V19 A1 1 0 0 1 10 20 H5 A1 1 0 0 1 4 19 V14 A1 1 0 0 1 5 13 Z M14 13 H19 A1 1 0 0 1 20 14 V19 A1 1 0 0 1 19 20 H14 A1 1 0 0 1 13 19 V14 A1 1 0 0 1 14 13 Z")
    val rows = icon("M4 5 H6 V7 H4 Z M8 5 H20 V7 H8 Z M4 11 H6 V13 H4 Z M8 11 H20 V13 H8 Z M4 17 H6 V19 H4 Z M8 17 H20 V19 H8 Z")

    val menu = icon("M3 18h18v-2H3v2zm0-5h18v-2H3v2zm0-7v2h18V6H3z")
    val more = icon("M12 8c1.1 0 2-.9 2-2s-.9-2-2-2-2 .9-2 2 .9 2 2 2zm0 2c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2zm0 6c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2z")
    val search = icon("M15.5 14h-.79l-.28-.27C15.41 12.59 16 11.11 16 9.5 16 5.91 13.09 3 9.5 3S3 5.91 3 9.5 5.91 16 9.5 16c1.61 0 3.09-.59 4.23-1.57l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0C7.01 14 5 11.99 5 9.5S7.01 5 9.5 5 14 7.01 14 9.5 11.99 14 9.5 14z")
    val sync = icon("M12 4V1L8 5l4 4V6c3.31 0 6 2.69 6 6 0 1.01-.25 1.97-.7 2.8l1.46 1.46C19.54 15.03 20 13.57 20 12c0-4.42-3.58-8-8-8zm0 14c-3.31 0-6-2.69-6-6 0-1.01.25-1.97.7-2.8L5.24 7.74C4.46 8.97 4 10.43 4 12c0 4.42 3.58 8 8 8v3l4-4-4-4v3z")
    val home = icon("M12 5.69l5 4.5V18h-2v-6H9v6H7v-7.81l5-4.5M12 3L2 12h3v8h6v-6h2v6h6v-8h3L12 3z")
    val homeFull = icon("M10 20v-6h4v6h5v-8h3L12 3 2 12h3v8z")
    val album = icon("M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 18c-4.41 0-8-3.59-8-8s3.59-8 8-8 8 3.59 8 8-3.59 8-8 8zm0-12.5c-2.49 0-4.5 2.01-4.5 4.5s2.01 4.5 4.5 4.5 4.5-2.01 4.5-4.5-2.01-4.5-4.5-4.5zm0 5.5c-.55 0-1-.45-1-1s.45-1 1-1 1 .45 1 1-.45 1-1 1z")
    val albumFull = icon("M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 14.5c-2.49 0-4.5-2.01-4.5-4.5S9.51 7.5 12 7.5s4.5 2.01 4.5 4.5-2.01 4.5-4.5 4.5zm0-5.5c-.55 0-1 .45-1 1s.45 1 1 1 1-.45 1-1-.45-1-1-1z")
    val note = icon("M12 3v10.55c-.59-.34-1.27-.55-2-.55-2.21 0-4 1.79-4 4s1.79 4 4 4 4-1.79 4-4V7h4V3h-6zm-2 16c-1.1 0-2-.9-2-2s.9-2 2-2 2 .9 2 2-.9 2-2 2z")
    val noteFull = icon("M12 3v10.55c-.59-.34-1.27-.55-2-.55-2.21 0-4 1.79-4 4s1.79 4 4 4 4-1.79 4-4V7h4V3h-6z")
    val playlist = icon("M15 6H3v2h12V6zm0 4H3v2h12v-2zM3 16h8v-2H3v2zM17 6v8.18c-.31-.11-.65-.18-1-.18-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3V8h3V6h-5z")
    val artist = icon("M12 5.9c1.16 0 2.1.94 2.1 2.1s-.94 2.1-2.1 2.1S9.9 9.16 9.9 8s.94-2.1 2.1-2.1m0 9c2.97 0 6.1 1.46 6.1 2.1v1.1H5.9V17c0-.64 3.13-2.1 6.1-2.1M12 4C9.79 4 8 5.79 8 8s1.79 4 4 4 4-1.79 4-4-1.79-4-4-4zm0 9c-2.67 0-8 1.34-8 4v3h16v-3c0-2.66-5.33-4-8-4z")
    val artistFull = icon("M12 12c2.21 0 4-1.79 4-4s-1.79-4-4-4-4 1.79-4 4 1.79 4 4 4zm0 2c-2.67 0-8 1.34-8 4v2h16v-2c0-2.66-5.33-4-8-4z")
    val history = icon("M13 3c-4.97 0-9 4.03-9 9H1l3.89 3.89.07.14L9 12H6c0-3.87 3.13-7 7-7s7 3.13 7 7-3.13 7-7 7c-1.93 0-3.68-.79-4.94-2.06l-1.42 1.42C8.27 19.99 10.51 21 13 21c4.97 0 9-4.03 9-9s-4.03-9-9-9zm-1 5v5l4.28 2.54.72-1.21-3.5-2.08V8H12z")
    val heartOutline = icon("M16.5 3c-1.74 0-3.41.81-4.5 2.09C10.91 3.81 9.24 3 7.5 3 4.42 3 2 5.42 2 8.5c0 3.78 3.4 6.86 8.55 11.54L12 21.35l1.45-1.32C18.6 15.36 22 12.28 22 8.5 22 5.42 19.58 3 16.5 3zm-4.4 15.55l-.1.1-.1-.1C7.14 14.24 4 11.39 4 8.5 4 6.5 5.5 5 7.5 5c1.54 0 3.04.99 3.57 2.36h1.87C13.46 5.99 14.96 5 16.5 5c2 0 3.5 1.5 3.5 3.5 0 2.89-3.14 5.74-7.9 10.05z")
    val trend = icon("M16 6l2.29 2.29-4.88 4.88-4-4L2 16.59 3.41 18l6-6 4 4 6.3-6.29L22 12V6z")
    val queue = icon("M3 10h11v2H3zm0-4h11v2H3zm0 8h7v2H3zm13-1v8l6-4z")
    val stats = icon("M5 9.2h3V19H5zM10.6 5h2.8v14h-2.8zm5.6 8H19v6h-2.8z")
    val settings = icon("M19.14 12.94c.04-.3.06-.61.06-.94 0-.32-.02-.64-.07-.94l2.03-1.58c.18-.14.23-.41.12-.61l-1.92-3.32c-.12-.22-.37-.29-.59-.22l-2.39.96c-.5-.38-1.03-.7-1.62-.94l-.36-2.54c-.04-.24-.24-.41-.48-.41h-3.84c-.24 0-.43.17-.47.41l-.36 2.54c-.59.24-1.13.57-1.62.94l-2.39-.96c-.22-.08-.47 0-.59.22L2.74 8.87c-.12.21-.08.47.12.61l2.03 1.58c-.05.3-.09.63-.09.94s.02.64.07.94l-2.03 1.58c-.18.14-.23.41-.12.61l1.92 3.32c.12.22.37.29.59.22l2.39-.96c.5.38 1.03.7 1.62.94l.36 2.54c.05.24.24.41.48.41h3.84c.24 0 .44-.17.47-.41l.36-2.54c.59-.24 1.13-.56 1.62-.94l2.39.96c.22.08.47 0 .59-.22l1.92-3.32c.12-.22.07-.47-.12-.61l-2.01-1.58zM12 15.6c-1.98 0-3.6-1.62-3.6-3.6s1.62-3.6 3.6-3.6 3.6 1.62 3.6 3.6-1.62 3.6-3.6 3.6z")
    val info = icon("M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm1 15h-2v-6h2v6zm0-8h-2V7h2v2z")
    val storage = icon("M19 9h-4V3H9v6H5l7 7 7-7zM5 18v2h14v-2H5z")
    val pencil = icon("M3 17.25V21h3.75L17.81 9.94l-3.75-3.75L3 17.25zM20.71 7.04c.39-.39.39-1.02 0-1.41l-2.34-2.34c-.39-.39-1.02-.39-1.41 0l-1.83 1.83 3.75 3.75 1.83-1.83z")
    val share = icon("M18 16.08c-.76 0-1.44.3-1.96.77L8.91 12.7c.05-.23.09-.46.09-.7s-.04-.47-.09-.7l7.05-4.11c.54.5 1.25.81 2.04.81 1.66 0 3-1.34 3-3s-1.34-3-3-3-3 1.34-3 3c0 .24.04.47.09.7L8.04 9.81C7.5 9.31 6.79 9 6 9c-1.66 0-3 1.34-3 3s1.34 3 3 3c.79 0 1.5-.31 2.04-.81l7.12 4.16c-.05.21-.08.43-.08.65 0 1.61 1.31 2.92 2.92 2.92s2.92-1.31 2.92-2.92-1.31-2.92-2.92-2.92z")
    val link = icon("M3.9 12c0-1.71 1.39-3.1 3.1-3.1h4V7H7c-2.76 0-5 2.24-5 5s2.24 5 5 5h4v-1.9H7c-1.71 0-3.1-1.39-3.1-3.1zM8 13h8v-2H8v2zm9-6h-4v1.9h4c1.71 0 3.1 1.39 3.1 3.1s-1.39 3.1-3.1 3.1h-4V17h4c2.76 0 5-2.24 5-5s-2.24-5-5-5z")
    val volume = icon("M3 9v6h4l5 5V4L7 9H3zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z")
    val drop = icon("M12 2c-5.33 4.55-8 8.48-8 11.8 0 4.98 3.8 8.2 8 8.2s8-3.22 8-8.2c0-3.32-2.67-7.25-8-11.8z")
    val moon = icon("M12 3c-4.97 0-9 4.03-9 9s4.03 9 9 9 9-4.03 9-9c0-.46-.04-.92-.1-1.36-.98 1.37-2.58 2.26-4.4 2.26-2.98 0-5.4-2.42-5.4-5.4 0-1.81.89-3.42 2.26-4.4-.44-.06-.9-.1-1.36-.1z")
    val phone = icon("M17 1.01L7 1c-1.1 0-2 .9-2 2v18c0 1.1.9 2 2 2h10c1.1 0 2-.9 2-2V3c0-1.1-.9-1.99-2-1.99zM17 19H7V5h10v14z")
    val handle = icon("M20 9H4v2h16V9zM4 15h16v-2H4v2z")
    val trash = icon("M6 19c0 1.1.9 2 2 2h8c1.1 0 2-.9 2-2V7H6v12zM19 4h-3.5l-1-1h-5l-1 1H5v2h14V4z")

    private fun icon(path: String) = ImageVector.Builder(
        defaultWidth = 24.dp, defaultHeight = 24.dp, viewportWidth = 24f, viewportHeight = 24f,
    ).addPath(
        pathData = addPathNodes(path),
        fill = SolidColor(Color.White),
        pathFillType = androidx.compose.ui.graphics.PathFillType.EvenOdd,
    ).build()
}

/** The cover of a track, `pixels` wide at least if it has that many. */
@Composable
fun Cover(file: String?, pixels: Int, rounding: Dp, modifier: Modifier = Modifier) {
    val covers = App.instance.covers
    var picture by remember(file) { mutableStateOf(file?.let { covers.ready(it, pixels) }) }
    LaunchedEffect(file) { if (picture == null && file != null) picture = covers.get(file, pixels) }
    Box(
        modifier.clip(RoundedCornerShape(rounding * Look.corners)).background(Look.raised),
        contentAlignment = Alignment.Center,
    ) {
        val shown = picture
        if (shown == null) {
            Icon(Icons.note, null, Modifier.fillMaxSize(0.4f), Look.dim.copy(alpha = 0.5f))
        } else {
            Image(shown.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        }
    }
}

/** Changes softly when another cover comes. */
@Composable
fun tint(file: String?): Color {
    val covers = App.instance.covers
    var color by remember { mutableStateOf(covers.readyTint(file)) }
    LaunchedEffect(file) { color = file?.let { covers.tint(it) } }
    val shown = color ?: Look.raised
    // The same color, but one that dark text can be read on.
    val fitting = if (!Look.light || color == null) shown else {
        val hsv = FloatArray(3)
        android.graphics.Color.colorToHSV(shown.toArgb(), hsv)
        Color.hsv(hsv[0], hsv[1] * 0.45f, 0.93f)
    }
    return animateColorAsState(fitting, label = "tint").value
}

/** A phone on its side is too low for bars above and below. */
@Composable
fun lying(): Boolean = LocalConfiguration.current.run { screenHeightDp < 480 && screenWidthDp > screenHeightDp }

fun clock(ms: Long): String {
    val seconds = ms / 1000
    val (hours, minutes) = seconds / 3600 to seconds / 60 % 60
    return if (hours > 0) "%d:%02d:%02d".format(hours, minutes, seconds % 60)
    else "%d:%02d".format(minutes, seconds % 60)
}

fun count(n: Int, one: String) = if (n == 1) "1 $one" else "$n ${one}s"

/** The icon of the app, as launchers show it. */
@Composable
fun Logo(size: Dp) = Box(Modifier.size(size).clip(RoundedCornerShape(size * 0.28f))) {
    Image(painterResource(R.drawable.icon_back), null, Modifier.fillMaxSize())
    // Launchers cut off a sixth on every side.
    Image(painterResource(R.drawable.icon_front), null, Modifier.fillMaxSize().graphicsLayer(scaleX = 1.5f, scaleY = 1.5f))
}
