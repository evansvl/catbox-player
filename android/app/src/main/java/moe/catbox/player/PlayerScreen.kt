package moe.catbox.player

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.media3.common.Player
import uniffi.catbox_mobile.LyricsLine
import uniffi.catbox_mobile.Song

enum class Side { Cover, Lyrics, Queue }

@Composable
fun PlayerScreen(model: PlayerModel, side: Side, show: (Side) -> Unit, close: () -> Unit, open: (Place) -> Unit) {
    val song = model.song ?: return
    var menu by remember { mutableStateOf(false) }
    var pulled by remember { mutableFloatStateOf(0f) }
    val glow = tint(song.file)
    Box(Modifier.graphicsLayer { translationY = pulled }) { Backdrop(song.file) { Column(
        Modifier.fillMaxSize()
            .background(Brush.verticalGradient(0f to glow, 0.65f to Color.Transparent))
            // Touches must not reach the library behind.
            .clickable(remember { MutableInteractionSource() }, null) {}
            .pointerInput(Unit) {
                detectVerticalDragGestures(
                    onDragEnd = { if (pulled > size.height / 6) close() else pulled = 0f },
                    onDragCancel = { pulled = 0f },
                ) { _, by -> pulled = (pulled + by).coerceAtLeast(0f) }
            }
            .safeDrawingPadding(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(close) { Icon(Icons.down, "Close") }
            Text(
                song.album, Modifier.weight(1f).clickable(song.album != "") { open(song.place()) },
                Look.dim, fontSize = 14.sp, textAlign = TextAlign.Center, maxLines = 1,
                overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
            )
            IconButton({ menu = true }) { Icon(Icons.more, "More", Modifier.size(22.dp)) }
        }
        val low = lying()
        val shown: @Composable (Modifier) -> Unit = { place ->
            Box(place, contentAlignment = Alignment.Center) { when (side) {
                Side.Cover -> Cover(
                    song.file, Covers.WHOLE, 28.dp,
                    Modifier.padding(horizontal = 28.dp).widthIn(max = 480.dp).aspectRatio(1f),
                )
                Side.Lyrics -> Lyrics(model, song)
                Side.Queue -> Queue(model)
            } }
        }
        val controls: @Composable () -> Unit = {
            Controls(model, song, open)
            Row(
            Modifier.padding(top = 4.dp, bottom = if (low) 4.dp else 16.dp).clip(Look.pill).background(Look.text.copy(alpha = 0.07f))
                .padding(4.dp),
        ) {
            Choice(Icons.lyrics, "Lyrics", side == Side.Lyrics) {
                show(if (side == Side.Lyrics) Side.Cover else Side.Lyrics)
            }
            Choice(Icons.queue, "Queue", side == Side.Queue) {
                show(if (side == Side.Queue) Side.Cover else Side.Queue)
            }
        }
        }
        if (low) Row(Modifier.weight(1f)) {
            shown(Modifier.weight(1f).fillMaxHeight().padding(bottom = 12.dp))
            Column(
                Modifier.weight(1.2f).fillMaxHeight(), Arrangement.Center, Alignment.CenterHorizontally,
            ) { controls() }
        } else {
            shown(Modifier.weight(1f).fillMaxWidth())
            controls()
        }
    } } }
    if (menu) SongMenu(model, song, open) { menu = false }
}

/** One of the two buttons at the bottom. */
@Composable
private fun Choice(icon: ImageVector, name: String, on: Boolean, click: () -> Unit) = Row(
    Modifier.clip(Look.pill).background(if (on) Look.accent.copy(alpha = 0.2f) else Color.Transparent)
        .selectable(on, onClick = click).padding(22.dp, 11.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    val color = if (on) Look.accent else Look.text
    Icon(icon, null, Modifier.size(20.dp), color)
    Text(name, Modifier.padding(start = 10.dp), color, fontSize = 14.sp, fontWeight = FontWeight.Medium)
}

@Composable
private fun Toggle(icon: ImageVector, name: String, on: Boolean, small: String = "", click: () -> Unit) =
    IconButton(click) {
        val color = if (on) Look.accent else Look.dim
        Box(contentAlignment = Alignment.Center) {
            Icon(icon, name, Modifier.size(24.dp), color)
            if (small != "") Text(small, color = color, fontSize = 9.sp, fontWeight = FontWeight.Bold)
        }
    }

@Composable
private fun Controls(model: PlayerModel, song: Song, open: (Place) -> Unit) =
    Column(Modifier.widthIn(max = 560.dp).padding(horizontal = 28.dp)) {
        Row(Modifier.padding(top = if (lying()) 0.dp else 20.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Line(song.title, Look.text, FontWeight.SemiBold, 22)
                Row {
                    song.artists.ifEmpty { listOf(song.artist) }.forEachIndexed { i, artist ->
                        Text(
                            if (i == 0) artist else ", $artist",
                            Modifier.weight(1f, fill = false).clickable { open(Place.Artist(artist)) },
                            Look.dim, fontSize = 16.sp, maxLines = 1,
                            overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            Toggle(if (song.liked) Icons.heart else Icons.heartOutline, if (song.liked) "Unlike" else "Like", song.liked) { model.like(song) }
        }
        val length = song.durationMs.toFloat().coerceAtLeast(1f)
        var dragged by remember { mutableStateOf<Float?>(null) }
        val shown = dragged ?: model.position.toFloat()
        SeekBar((shown / length).coerceIn(0f, 1f), { dragged = it * length }, Modifier.padding(top = 8.dp)) {
            dragged?.let { model.seek(it.toLong()) }
            dragged = null
        }
        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
            Line(clock(shown.toLong()), Look.dim, size = 13)
            Line(clock(song.durationMs.toLong()), Look.dim, size = 13)
        }
        Row(
            Modifier.fillMaxWidth().padding(vertical = 10.dp),
            Arrangement.SpaceBetween, Alignment.CenterVertically,
        ) {
            Toggle(Icons.shuffle, "Shuffle", model.shuffle) { model.toggleShuffle() }
            IconButton({ model.previous() }, Modifier.size(56.dp)) { Icon(Icons.previous, "Previous", Modifier.size(30.dp)) }
            PlayButton(model, 72, 32, plain = false)
            IconButton({ model.next() }, Modifier.size(56.dp)) { Icon(Icons.next, "Next", Modifier.size(30.dp)) }
            Toggle(
                Icons.repeat, "Repeat", model.repeat != Player.REPEAT_MODE_OFF,
                if (model.repeat == Player.REPEAT_MODE_ONE) "1" else "",
            ) { model.nextRepeat() }
        }
    }

/** Follows the finger; `done` is when it is lifted. */
@Composable
private fun SeekBar(part: Float, move: (Float) -> Unit, modifier: Modifier, done: () -> Unit) {
    val moved by rememberUpdatedState(move)
    val finished by rememberUpdatedState(done)
    Canvas(
        modifier.fillMaxWidth().height(36.dp)
            .semantics {
                contentDescription = "Position"
                progressBarRangeInfo = ProgressBarRangeInfo(part, 0f..1f)
                setProgress { to -> moved(to.coerceIn(0f, 1f)); finished(); true }
            }
            .pointerInput(Unit) {
                awaitEachGesture {
                    val down = awaitFirstDown()
                    down.consume()
                    val to = { x: Float -> moved((x / size.width).coerceIn(0f, 1f)) }
                    to(down.position.x)
                    drag(down.id) { to(it.position.x); it.consume() }
                    finished()
                }
            }
    ) {
        val (middle, end, thick) = Triple(center.y, size.width * part, 4.dp.toPx())
        fun line(to: Float, color: Color) =
            drawLine(color, Offset(0f, middle), Offset(to, middle), thick, StrokeCap.Round)
        line(size.width, Look.text.copy(alpha = 0.16f))
        if (part > 0f) line(end, Look.accent)
        drawCircle(Look.text, 7.dp.toPx(), Offset(end, middle))
    }
}

@Composable
private fun Lyrics(model: PlayerModel, song: Song) {
    var lines by remember(song.file) { mutableStateOf<List<LyricsLine>?>(null) }
    // The lyrics database is only asked when the user wants that.
    var online by remember(song.file) { mutableStateOf(model.settings.autoLyrics) }
    var failed by remember(song.file) { mutableStateOf(false) }
    LaunchedEffect(song.file, online, model.lyricsChosen) {
        lines = null
        val found = model.lyrics(song.file, online)
        failed = found == null
        lines = found.orEmpty()
    }
    val shown = lines ?: return CircularProgressIndicator(Modifier.size(28.dp), strokeWidth = 2.5.dp)
    if (shown.isEmpty()) return Column(horizontalAlignment = Alignment.CenterHorizontally) {
        val answer = when {
            failed -> "The lyrics could not be loaded"
            online -> "No lyrics found"
            else -> "No lyrics in this file"
        }
        Text(answer, color = Look.dim)
        if (!online) OutlinedButton({ online = true }, Modifier.padding(top = 14.dp)) { Text("Find on lrclib.net") }
    }
    val timed = shown[0].timeMs != null
    val now = if (timed) shown.indexOfLast { it.timeMs!!.toLong() <= model.position + 200 } else -1
    val state = rememberLazyListState()
    LaunchedEffect(now) {
        if (now < 0 || state.isScrollInProgress) return@LaunchedEffect
        val view = state.layoutInfo
        state.animateScrollToItem(now, -(view.viewportEndOffset - view.viewportStartOffset) / 3)
    }
    LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(28.dp, 24.dp, 28.dp, 200.dp)) {
        itemsIndexed(shown) { i, line ->
            Text(
                line.text.ifEmpty { "♪" },
                Modifier.fillMaxWidth()
                    .clickable(timed) { model.seek(line.timeMs!!.toLong()) }.padding(vertical = 8.dp),
                if (!timed || i == now) Look.text else Look.dim.copy(alpha = 0.6f),
                fontSize = (if (timed) 23 else 17).sp * Look.lyricsSize,
                lineHeight = (if (timed) 29 else 24).sp * Look.lyricsSize,
                fontWeight = if (timed) FontWeight.SemiBold else null,
            )
        }
    }
}

@Composable
private fun Queue(model: PlayerModel) {
    // Follows the finger before the player knows.
    var order by remember(model.queue) { mutableStateOf(model.queue) }
    LazyColumn(Modifier.fillMaxSize()) {
    itemsIndexed(order, { _, queued -> queued.place }) { i, queued ->
        model.song(queued)?.let { song ->
            Row(
                Modifier.fillMaxWidth().clickable { model.jump(queued.place) }
                    .padding(start = 28.dp, top = 7.dp, end = 12.dp, bottom = 7.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Cover(song.file, Covers.SMALL, 12.dp, Modifier.size(44.dp))
                Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                    Line(song.title, if (i == 0) Look.accent else Look.text)
                    Line(song.artist, Look.dim, size = 13)
                }
                Line(clock(song.durationMs.toLong()), Look.dim, size = 13)
                if (i > 0) {
                    IconButton({ model.unqueue(queued) }, Modifier.size(40.dp)) {
                        Icon(Icons.close, "Take ${song.title} out of the queue", Modifier.size(17.dp), Look.dim)
                    }
                    Handle(song.title, {
                        val at = order.indexOf(queued)
                        if (order != model.queue && at > 0) model.moveQueued(queued, order[at - 1])
                    }) { by ->
                        val at = order.indexOf(queued)
                        // The first one is what plays.
                        val fits = at > 0 && at + by in 1..order.lastIndex
                        if (fits) order = order.toMutableList().apply { add(at + by, removeAt(at)) }
                        fits
                    }
                }
            }
        }
    }
    item { Spacer(Modifier.height(16.dp)) }
    }
}
