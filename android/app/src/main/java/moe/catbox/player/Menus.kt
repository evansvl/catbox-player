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
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import uniffi.catbox_mobile.Song
import uniffi.catbox_mobile.SongList

/** `go` opens an artist or album; without it the library is what is shown. */
@Composable
fun SongMenu(model: PlayerModel, song: Song, go: (Place) -> Unit = model.places::open, close: () -> Unit) {
    var choosing by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    if (naming) return NameDialog("New playlist", "", "Create", close) { model.addToNew(it, song) }
    val now = model.byFile[song.file] ?: song
    val list = (model.places.opened.lastOrNull() as? Place.Playlist)
        ?.let { open -> model.playlists.find { it.id == open.id } }
        ?.takeIf { song.file in it.files }
    Sheet(song.file, song.title, song.artist, close) {
        if (choosing) {
            Choice(Icons.plus, "New playlist") { naming = true }
            model.playlists.forEach { Choice(Icons.playlist, it.name) { model.addTo(it, song); close() } }
            return@Sheet
        }
        Choice(Icons.next, "Play next") { model.playNext(song); close() }
        Choice(Icons.queue, "Add to queue") { model.enqueue(song); close() }
        val heart = if (now.liked) Icons.heart else Icons.heartOutline
        Choice(heart, if (now.liked) "Remove from Liked" else "Like") { model.like(now); close() }
        Choice(Icons.plus, "Add to playlist") { choosing = true }
        list?.let { Choice(Icons.close, "Remove from ${it.name}") { model.removeFrom(it, song); close() } }
        song.artists.forEach { artist -> Choice(Icons.artist, artist) { close(); go(Place.Artist(artist)) } }
        if (song.album != "") Choice(Icons.album, song.album) { close(); go(song.place()) }
    }
}

@Composable
fun PlaylistMenu(model: PlayerModel, list: SongList, close: () -> Unit) {
    var naming by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    if (naming) return NameDialog("Rename playlist", list.name, "Rename", close) { model.rename(list, it) }
    if (removing) return Question(
        "Delete “${list.name}”?", "It goes away on all your devices. Its songs stay in the library.", "Delete", close,
    ) { model.remove(list) }
    val songs = model.known(list.files)
    Sheet(list.files.firstOrNull(), list.name, count(list.files.size, "track"), close) {
        if (songs.isNotEmpty()) {
            Choice(Icons.play, "Play") { model.play(songs, 0); close() }
            Choice(Icons.shuffle, "Shuffle") { model.playShuffled(songs); close() }
        }
        Choice(Icons.pencil, "Rename") { naming = true }
        Choice(Icons.trash, "Delete") { removing = true }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Sheet(
    cover: String?, title: String, details: String, close: () -> Unit, choices: @Composable ColumnScope.() -> Unit,
) = ModalBottomSheet(close, containerColor = Look.bar) {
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
fun Question(title: String, text: String, button: String, close: () -> Unit, yes: () -> Unit) = AlertDialog(
    close,
    confirmButton = { TextButton({ yes(); close() }) { Text(button, color = Look.error) } },
    dismissButton = { TextButton(close) { Text("Cancel") } },
    title = { Text(title) },
    text = { Text(text) },
    containerColor = Look.bar,
)
