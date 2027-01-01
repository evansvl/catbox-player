package moe.catbox.player

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import uniffi.catbox_mobile.Song
import uniffi.catbox_mobile.SongList

/** `go` opens an artist or album; without it the library is what is shown. */
@Composable
fun SongMenu(model: PlayerModel, song: Song, go: (Place) -> Unit = model.places::open, close: () -> Unit) {
    var choosing by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    var editing by remember { mutableStateOf(false) }
    var finding by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    val one = listOf(song)
    if (naming) return NameDialog("New playlist", "", "Create", close) { model.addToNew(it, one) }
    if (editing) return EditSong(model, song, close)
    if (finding) return FindLyrics(model, song, close)
    if (removing) return RemoveQuestion(model, one, close)
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val now = model.byFile[song.file] ?: song
    val list = (model.places.opened.lastOrNull() as? Place.Playlist)
        ?.let { open -> model.playlists.find { it.id == open.id } }
        ?.takeIf { song.file in it.files }
    Sheet(song.file, song.title, song.artist, close) {
        if (choosing) {
            Choice(Icons.plus, "New playlist") { naming = true }
            model.playlists.forEach { Choice(Icons.playlist, it.name) { model.addTo(it, one); close() } }
            return@Sheet
        }
        Choice(Icons.next, "Play next") { model.playNext(one); close() }
        Choice(Icons.queue, "Add to queue") { model.enqueue(one); close() }
        val heart = if (now.liked) Icons.heart else Icons.heartOutline
        Choice(heart, if (now.liked) "Remove from Liked" else "Like") { model.like(now); close() }
        Choice(Icons.plus, "Add to playlist") { choosing = true }
        list?.let { Choice(Icons.close, "Remove from ${it.name}") { model.removeFrom(it, one); close() } }
        Choice(Icons.share, "Share") {
            scope.launch {
                model.links(one)?.let { context.share(it, song.title) }
                close()
            }
        }
        Choice(Icons.link, "Copy link") {
            scope.launch {
                model.link(song)?.let {
                    context.copy(it)
                    model.message = "Link copied. Anyone who has it can listen"
                }
                close()
            }
        }
        song.artists.forEach { artist -> Choice(Icons.artist, artist) { close(); go(Place.Artist(artist)) } }
        if (song.album != "") Choice(Icons.album, song.album) { close(); go(song.place()) }
        Choice(Icons.lyrics, "Find lyrics") { finding = true }
        Choice(Icons.pencil, "Edit details") { editing = true }
        Choice(Icons.trash, "Remove from library") { removing = true }
    }
}

@Composable
fun RemoveQuestion(model: PlayerModel, songs: List<Song>, close: () -> Unit) = Question(
    if (songs.size == 1) "Remove “${songs[0].title}”?" else "Remove ${count(songs.size, "song")}?",
    "It leaves the library on all your devices. The file itself stays on catbox.", "Remove", close,
) {
    model.remove(songs)
    model.marked.clear()
}

/** For several songs at once. */
@Composable
fun MarkedMenu(model: PlayerModel, songs: List<Song>, close: () -> Unit) {
    var choosing by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    val done = { model.marked.clear(); close() }
    if (naming) return NameDialog("New playlist", "", "Create", close) { model.addToNew(it, songs); model.marked.clear() }
    if (removing) return RemoveQuestion(model, songs, close)
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val list = (model.places.opened.lastOrNull() as? Place.Playlist)
        ?.let { open -> model.playlists.find { it.id == open.id } }
    Sheet(songs.firstOrNull()?.file, count(songs.size, "song"), songs.joinToString { it.title }, close) {
        if (choosing) {
            Choice(Icons.plus, "New playlist") { naming = true }
            model.playlists.forEach { Choice(Icons.playlist, it.name) { model.addTo(it, songs); done() } }
            return@Sheet
        }
        Choice(Icons.play, "Play") { model.play(songs, 0); done() }
        Choice(Icons.next, "Play next") { model.playNext(songs); done() }
        Choice(Icons.queue, "Add to queue") { model.enqueue(songs); done() }
        if (songs.any { !it.liked }) Choice(Icons.heartOutline, "Like") { model.like(songs, true); done() }
        else Choice(Icons.heart, "Remove from Liked") { model.like(songs, false); done() }
        Choice(Icons.plus, "Add to playlist") { choosing = true }
        list?.let { Choice(Icons.close, "Remove from ${it.name}") { model.removeFrom(it, songs); done() } }
        Choice(Icons.share, "Share") {
            scope.launch {
                model.links(songs)?.let { context.share(it, count(songs.size, "song")) }
                done()
            }
        }
        Choice(Icons.trash, "Remove from library") { removing = true }
    }
}

@Composable
fun PlaylistMenu(model: PlayerModel, list: SongList, close: () -> Unit) {
    var naming by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    var sharing by remember { mutableStateOf(false) }
    var forgetting by remember { mutableStateOf(false) }
    if (forgetting) return ForgetQuestion(model, list, close)
    var busy by remember { mutableStateOf(false) }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    if (naming) return NameDialog("Rename playlist", list.name, "Rename", close) { model.rename(list, it) }
    if (removing) return Question(
        "Delete “${list.name}”?", "It goes away on all your devices. Its songs stay in the library.", "Delete", close,
    ) { model.remove(list) }
    if (sharing) return Question(
        "Share “${list.name}”?",
        "This makes a page on catbox with its songs. Anyone with the link can listen. It follows your changes until you stop sharing.",
        if (busy) "Sharing…" else "Share", close, Look.accent, closes = false,
    ) {
        if (!busy) {
            busy = true
            scope.launch {
                model.share(list)?.let { context.share(it, list.name) }
                close()
            }
        }
    }
    val songs = model.known(list.files)
    Sheet(list.files.firstOrNull(), list.name, count(list.files.size, "track"), close) {
        if (songs.isNotEmpty()) {
            Choice(Icons.play, "Play") { model.play(songs, 0); close() }
            Choice(Icons.shuffle, "Shuffle") { model.playShuffled(songs); close() }
        }
        Choice(Icons.plus, "Add songs") { close(); model.places.open(Place.Playlist(list.id)); model.places.open(Place.Fill(list.id)) }
        // With all music kept, there is nothing to choose.
        if (!model.settings.offline) {
            if (list.id in model.settings.keptLists) Choice(Icons.close, "Remove the download") { forgetting = true }
            else if (songs.isNotEmpty()) Choice(Icons.storage, "Download") { model.keep(list); close() }
        }
        val page = list.page
        if (page != null) {
            Choice(Icons.share, "Share the link") { context.share(page, list.name); close() }
            Choice(Icons.close, "Stop sharing") { model.stopSharing(list); close() }
        } else if (songs.isNotEmpty()) Choice(Icons.share, "Share") { sharing = true }
        Choice(Icons.pencil, "Rename") { naming = true }
        Choice(Icons.trash, "Delete") { removing = true }
    }
}

@Composable
fun ForgetQuestion(model: PlayerModel, list: SongList, close: () -> Unit) = Question(
    "Remove the download?",
    "The songs of “${list.name}” are deleted from this phone, unless another downloaded playlist has them. " +
        "They stay in the playlist and play over the internet.",
    "Remove", close,
) { model.stopKeeping(list) }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Sheet(
    cover: String?, title: String, details: String, close: () -> Unit, choices: @Composable ColumnScope.() -> Unit,
) = ModalBottomSheet(
    close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = Look.bar,
) {
    Row(Modifier.padding(20.dp, 0.dp, 20.dp, 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Cover(cover, Covers.SMALL, 12.dp, Modifier.size(54.dp))
        Column(Modifier.padding(start = 14.dp)) {
            Line(title, Look.text, FontWeight.Medium, 16)
            Line(details, Look.dim, size = 13)
        }
    }
    Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 16.dp), content = choices)
}

@Composable
private fun Choice(icon: ImageVector, text: String, act: () -> Unit) = Row(
    Modifier.fillMaxWidth().clickable(onClick = act).padding(24.dp, 14.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    Icon(icon, null, Modifier.size(22.dp), Look.dim)
    Text(text, Modifier.padding(start = 20.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
}

@Composable
fun NameDialog(title: String, start: String, button: String, close: () -> Unit, done: (String) -> Unit) {
    var name by remember { mutableStateOf(start) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(
        close,
        confirmButton = {
            TextButton({ done(name.trim()); close() }, enabled = name.isNotBlank()) { Text(button) }
        },
        dismissButton = { TextButton(close) { Text("Cancel") } },
        title = { Text(title) },
        text = { OutlinedTextField(name, { name = it }, Modifier.focusRequester(focus), singleLine = true) },
        containerColor = Look.bar,
    )
}

@Composable
fun Question(
    title: String, text: String, button: String, close: () -> Unit, color: Color = Look.error, closes: Boolean = true,
    yes: () -> Unit,
) = AlertDialog(
    close,
    confirmButton = { TextButton({ yes(); if (closes) close() }) { Text(button, color = color) } },
    dismissButton = { TextButton(close) { Text("Cancel") } },
    title = { Text(title) },
    text = { Text(text) },
    containerColor = Look.bar,
)
