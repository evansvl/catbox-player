package moe.catbox.player

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.CreateDocument
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.catbox_mobile.LookView
import uniffi.catbox_mobile.NamedLook

private fun hex(color: Color) = "#%06x".format(color.toArgb() and 0xFFFFFF)

/** A look is at most this long, see the core. */
private const val MAX_LENGTH = 64 * 1024

@Composable
fun ThemesScreen(model: PlayerModel) = Page("Themes", model.places::back) {
    val looks = App.instance.looks
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var removing by remember { mutableStateOf<NamedLook?>(null) }
    val all = remember(looks.changes) { looks.book.list().map { it to looks.book.read(it.text) } }
    val now = looks.view ?: remember { looks.book.read(looks.open()) }
    val open = rememberLauncherForActivityResult(OpenDocument()) { uri ->
        if (uri != null) scope.launch {
            runCatching { withContext(Dispatchers.IO) { readLook(context, uri) } }
                .onSuccess { (name, text) ->
                    val added = looks.add(name, text)
                    looks.book.list().find { it.own && it.name == added }?.let(looks::choose)
                }
                .onFailure { model.message = it.message ?: "This file cannot be read" }
        }
    }
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        OutlinedButton({ model.places.open(Place.ThemeEditor) }, Modifier.weight(1f)) {
            Icon(Icons.pencil, null, Modifier.size(18.dp))
            Text("Make your own", Modifier.padding(start = 8.dp), maxLines = 1)
        }
        // Files that end with .conf have no type of their own.
        OutlinedButton({ open.launch(arrayOf("*/*")) }, Modifier.weight(1f)) { Text("Open a file", maxLines = 1) }
    }
    Spacer(Modifier.height(18.dp))
    all.chunked(2).forEach { pair ->
        Row(Modifier.padding(bottom = 14.dp), Arrangement.spacedBy(14.dp)) {
            pair.forEach { (look, view) ->
                Sample(look, view, view == now, Modifier.weight(1f), { removing = look }) { looks.choose(look) }
            }
            if (pair.size == 1) Spacer(Modifier.weight(1f))
        }
    }
    removing?.let { look ->
        Question("Delete “${look.name}”?", "This theme was added here and is not kept anywhere else.", "Delete", { removing = null }) {
            looks.remove(look)
        }
    }
}

private fun readLook(context: android.content.Context, uri: Uri): Pair<String, String> {
    val bytes = context.contentResolver.openInputStream(uri)?.use { it.readNBytesUpTo(MAX_LENGTH + 1) } ?: error("This file cannot be read")
    check(bytes.size <= MAX_LENGTH) { "This file is too large for a theme" }
    val text = bytes.decodeToString(throwOnInvalidSequence = false).removePrefix("\uFEFF").replace("\r\n", "\n")
    check('\u0000' !in text && '\uFFFD' !in text) { "This file is not a theme" }
    val name = context.contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)
        ?.use { if (it.moveToFirst()) it.getString(0) else null }
    return (name ?: "My look").removeSuffix(".txt").removeSuffix(".conf") to text
}

private fun java.io.InputStream.readNBytesUpTo(most: Int): ByteArray {
    val out = java.io.ByteArrayOutputStream()
    val part = ByteArray(8192)
    while (out.size() < most) {
        val n = read(part, 0, minOf(part.size, most - out.size()))
        if (n < 0) break
        out.write(part, 0, n)
    }
    return out.toByteArray()
}

/** A small player in the colors of a look. */
@Composable
private fun Sample(
    look: NamedLook, view: LookView, on: Boolean, modifier: Modifier, remove: () -> Unit, choose: () -> Unit,
) = Column(modifier) {
    fun color(it: UInt) = Color(it.toInt())
    Box(
        Modifier.fillMaxWidth().height(150.dp).clip(rounded(22))
            .drawBehind { drawRect(view.brush(size)) }
            .border(if (on) 2.dp else 1.dp, if (on) Look.accent else Look.line, rounded(22)).clickable(onClick = choose),
    ) {
        Column(Modifier.padding(14.dp), Arrangement.spacedBy(9.dp)) {
            repeat(3) { i ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.size(20.dp).background(color(view.raised), rounded(6)))
                    Column(Modifier.padding(start = 9.dp), Arrangement.spacedBy(4.dp)) {
                        Box(Modifier.size((70 - i * 9).dp, 5.dp).background(color(if (i == 1) view.accent else view.text), Look.pill))
                        Box(Modifier.size((46 - i * 5).dp, 4.dp).background(color(view.dim), Look.pill))
                    }
                }
            }
        }
        Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().background(color(view.bar)).padding(14.dp, 11.dp)) {
            Box(Modifier.fillMaxWidth().height(4.dp).background(color(view.raised), Look.pill))
            Box(Modifier.fillMaxWidth(0.6f).padding(top = 7.dp).height(4.dp).background(color(view.accent), Look.pill))
        }
    }
    Row(Modifier.height(40.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            look.name, Modifier.weight(1f).clickable(onClick = choose).padding(4.dp, 9.dp), if (on) Look.accent else Look.text, fontSize = 14.sp,
            fontWeight = FontWeight.Medium, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
        )
        if (look.own) IconButton(remove, Modifier.size(36.dp)) { Icon(Icons.trash, "Delete ${look.name}", Modifier.size(18.dp), Look.dim) }
    }
}

/** Changes the look in use while the whole app shows it. */
@Composable
fun ThemeEditor(model: PlayerModel) = Page("Your theme", model.places::back) {
    val looks = App.instance.looks
    val view = looks.view ?: remember { looks.open(); looks.view!! }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var naming by remember { mutableStateOf(false) }
    var picking by remember { mutableStateOf<Pair<String, Color>?>(null) }
    val pick = rememberLauncherForActivityResult(PickVisualMedia()) { uri ->
        if (uri != null) scope.launch {
            runCatching { looks.setPicture(uri) }.onFailure { model.message = it.message ?: "This picture cannot be used" }
        }
    }
    val save = rememberLauncherForActivityResult(CreateDocument("application/octet-stream")) { uri ->
        if (uri != null) scope.launch {
            runCatching {
                withContext(Dispatchers.IO) {
                    context.contentResolver.openOutputStream(uri, "wt")!!.use { it.write(looks.text.encodeToByteArray()) }
                }
            }.onFailure { model.message = "The file could not be written" }
        }
    }
    Text("Everything here is seen at once. Themes work on the computer too.", Modifier.padding(horizontal = 4.dp), Look.dim)

    Group("Colors") {
        listOf(
            Triple("Background", "background", view.background[0]), Triple("Bars and menus", "player", view.bar),
            Triple("Buttons and fields", "raised", view.raised), Triple("Lines", "line", view.line),
            Triple("Text", "text", view.text), Triple("Quiet text", "dim", view.dim),
            Triple("Accent", "accent", view.accent), Triple("Warnings", "error", view.error),
        ).forEach { (title, name, number) ->
            val color = Color(number.toInt())
            Row(
                Modifier.fillMaxWidth().clickable { picking = name to color }.padding(18.dp, 11.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(title, Modifier.weight(1f))
                Text(hex(color), Modifier.padding(end = 14.dp), Look.dim, fontSize = 13.sp, fontFamily = FontFamily.Monospace)
                Box(Modifier.size(34.dp).background(color, rounded(11)).border(1.dp, Look.dim.copy(alpha = 0.4f), rounded(11)))
            }
        }
        HorizontalDivider(color = Look.line)
        Choose("Accent from the cover", "The color above is for songs without a cover", view.accentOfCover) { on ->
            looks.set("colors", "accent", (if (on) "cover " else "") + hex(Color(view.accent.toInt())))
        }
    }
    Group("Picture behind") {
        val none = view.picture == null && !view.coverBehind
        Row(Modifier.padding(14.dp, 8.dp), Arrangement.spacedBy(8.dp)) {
            Chip("None", none) { looks.set("wallpaper", "image", "none") }
            Chip("Cover", view.coverBehind) { looks.set("wallpaper", "image", "cover") }
            Chip("Yours", view.picture != null) { pick.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) }
        }
        if (!none) {
            Amount("Blur", view.blur, 0f..100f, { "${it.toInt()}" }) { looks.set("wallpaper", "blur", "${it.toInt()}") }
            Amount("Strength", view.pictureOpacity, 0f..1f, ::percent) { looks.set("wallpaper", "opacity", decimal(it)) }
        }
    }
    Group("Shape and size") {
        Amount("Round corners", view.corners, 0f..1.5f, ::percent) { looks.set("phone", "corners", decimal(it)) }
        Amount("Text", view.textSize, 0.8f..1.3f, ::percent) { looks.set("phone", "text-size", decimal(it)) }
        // In the text it is a size rather than a part of the usual one.
        Amount("Lyrics", view.lyricsSize, 0.75f..2.5f, ::percent) { looks.set("font", "lyrics-size", decimal(it * LYRICS_SIZE)) }
    }
    Group("The theme itself") {
        Entry(Icons.plus, "Keep in the list", "Under a name of your choice", { naming = true })
        Entry(Icons.lyrics, "Edit as text", "All settings, as on the computer", { model.places.open(Place.ThemeText) })
        Entry(Icons.storage, "Save as a file", "To take it to the computer or give it to others", { save.launch("My look.conf") })
        Entry(Icons.share, "Share", "Send the text of the theme", { context.share(looks.text, "Theme for Catbox Player") })
    }

    picking?.let { (name, start) ->
        ColorDialog(start, { picking = null }) { color ->
            looks.set("colors", name, (if (name == "accent" && view.accentOfCover) "cover " else "") + hex(color))
        }
    }
    if (naming) NameDialog("Keep this theme", "My look", "Keep", { naming = false }) { name ->
        runCatching { looks.add(name, looks.text) }
            .onSuccess { model.message = "“$it” is in the list" }
            .onFailure { model.message = it.message }
    }
}

private const val LYRICS_SIZE = 14f

fun percent(it: Float) = "${Math.round(it * 100)}%"

/** As the core reads it, whatever the language of the phone. */
private fun decimal(it: Float) = "%.2f".format(java.util.Locale.ROOT, it)

@Composable
fun Chip(name: String, on: Boolean, click: () -> Unit) = Text(
    name,
    Modifier.clip(Look.pill).background(if (on) Look.accent.copy(alpha = 0.22f) else Look.raised)
        .clickable(onClick = click).padding(16.dp, 9.dp),
    if (on) Look.accent else Look.text, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1,
)

@Composable
fun Choose(title: String, details: String, on: Boolean, change: (Boolean) -> Unit) = Row(
    Modifier.fillMaxWidth().clickable { change(!on) }.padding(18.dp, 11.dp), verticalAlignment = Alignment.CenterVertically,
) {
    Column(Modifier.weight(1f).padding(end = 10.dp)) {
        Text(title)
        Text(details, color = Look.dim, fontSize = 13.sp, lineHeight = 18.sp)
    }
    Switch(on, change)
}

/** A slider with its value, which is taken when it is let go. */
@Composable
fun Amount(
    title: String, value: Float, limits: ClosedFloatingPointRange<Float>, show: (Float) -> String, steps: Int = 0,
    done: (Float) -> Unit,
) = Column(Modifier.padding(18.dp, 8.dp)) {
    var moved by remember(value) { mutableFloatStateOf(value.coerceIn(limits)) }
    Row {
        Text(title, Modifier.weight(1f))
        Text(show(moved), color = Look.dim, fontSize = 14.sp)
    }
    Slider(moved, { moved = it }, valueRange = limits, steps = steps, onValueChangeFinished = { done(moved) })
}

@Composable
private fun ColorDialog(start: Color, close: () -> Unit, done: (Color) -> Unit) {
    val first = remember { FloatArray(3).also { android.graphics.Color.colorToHSV(start.toArgb(), it) } }
    var hue by remember { mutableFloatStateOf(first[0]) }
    var strong by remember { mutableFloatStateOf(first[1]) }
    var bright by remember { mutableFloatStateOf(first[2]) }
    var typed by remember { mutableStateOf(hex(start)) }
    val color = Color.hsv(hue.coerceIn(0f, 360f), strong, bright)
    val written = typed.trim().removePrefix("#").takeIf { it.length == 6 }?.toIntOrNull(16)
    AlertDialog(
        close,
        confirmButton = {
            TextButton({ done(if (written != null) Color(written or (0xFF shl 24)) else color); close() }) { Text("Choose") }
        },
        dismissButton = { TextButton(close) { Text("Cancel") } },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(6.dp)) {
                Box(Modifier.fillMaxWidth().height(64.dp).background(color, rounded(18)).border(1.dp, Look.line, rounded(18)))
                @Composable
                fun bar(name: String, value: Float, most: Float, colors: List<Color>, change: (Float) -> Unit) {
                    Text(name, color = Look.dim, fontSize = 13.sp)
                    Box(contentAlignment = Alignment.Center) {
                        Box(Modifier.fillMaxWidth().height(14.dp).background(Brush.horizontalGradient(colors), Look.pill))
                        Slider(
                            value, { change(it); typed = hex(Color.hsv(hue.coerceIn(0f, 360f), strong, bright)) },
                            valueRange = 0f..most,
                            colors = androidx.compose.material3.SliderDefaults.colors(
                                thumbColor = Look.text, activeTrackColor = Color.Transparent, inactiveTrackColor = Color.Transparent,
                            ),
                        )
                    }
                }
                bar("Color", hue, 360f, (0..6).map { Color.hsv(it * 60f, 1f, 1f) }) { hue = it }
                bar("Strength", strong, 1f, listOf(Color.hsv(hue, 0f, bright), Color.hsv(hue, 1f, bright))) { strong = it }
                bar("Brightness", bright, 1f, listOf(Color.Black, Color.hsv(hue, strong, 1f))) { bright = it }
                OutlinedTextField(
                    typed, { text ->
                        typed = text.take(7)
                        typed.trim().removePrefix("#").takeIf { it.length == 6 }?.toIntOrNull(16)?.let { number ->
                            val hsv = FloatArray(3)
                            android.graphics.Color.colorToHSV(number or (0xFF shl 24), hsv)
                            hue = hsv[0]
                            strong = hsv[1]
                            bright = hsv[2]
                        }
                    },
                    Modifier.fillMaxWidth(), singleLine = true, label = { Text("As text") },
                )
            }
        },
        containerColor = Look.bar,
    )
}

/** The whole text of the look, seen in the app as it is written. */
@Composable
fun ThemeText(model: PlayerModel) = Column(Modifier.fillMaxSize().imePadding()) {
    val looks = App.instance.looks
    var text by remember { mutableStateOf(looks.open()) }
    Title("Theme as text", model.places::back)
    LaunchedEffect(text) {
        // Not for each letter.
        delay(400)
        if (text != looks.text && text.length <= MAX_LENGTH) looks.change(text)
    }
    androidx.compose.runtime.DisposableEffect(Unit) {
        onDispose { if (text != looks.text && text.length <= MAX_LENGTH) looks.change(text) }
    }
    val problems = looks.view?.problems.orEmpty()
    if (problems.isNotEmpty()) Text(
        problems.take(3).joinToString("\n"), Modifier.fillMaxWidth().background(Look.bar).padding(18.dp, 10.dp), Look.error,
        fontSize = 13.sp,
    )
    BasicTextField(
        text, { text = it },
        Modifier.weight(1f).fillMaxWidth().verticalScroll(rememberScrollState()).padding(18.dp, 12.dp),
        textStyle = TextStyle(Look.text, 13.sp, fontFamily = FontFamily.Monospace, lineHeight = 19.sp),
        cursorBrush = SolidColor(Look.accent),
    )
}
