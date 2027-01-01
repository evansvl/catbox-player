package moe.catbox.player

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.catbox_mobile.OfferedLyrics
import uniffi.catbox_mobile.Song

/** Offers a text to other apps. */
fun Context.share(text: String, title: String) {
    val send = Intent(Intent.ACTION_SEND).setType("text/plain")
        .putExtra(Intent.EXTRA_TEXT, text).putExtra(Intent.EXTRA_TITLE, title)
    // The player itself takes links too, but not its own.
    val own = arrayOf(ComponentName(this, MainActivity::class.java))
    startActivity(Intent.createChooser(send, null).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, own))
}

fun Context.copy(text: String) =
    getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText(null, text))

@Composable
fun EditSong(model: PlayerModel, song: Song, close: () -> Unit) {
    var title by remember { mutableStateOf(song.title) }
    var artist by remember { mutableStateOf(song.artist) }
    var album by remember { mutableStateOf(song.album) }
    var genre by remember { mutableStateOf(song.genre) }
    AlertDialog(
        close,
        confirmButton = {
            TextButton({ model.edit(song, title, artist, album, genre); close() }, enabled = title.isNotBlank()) {
                Text("Save")
            }
        },
        dismissButton = { TextButton(close) { Text("Cancel") } },
        title = { Text("Edit details") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
                @Composable
                fun field(name: String, value: String, change: (String) -> Unit) =
                    OutlinedTextField(value, change, Modifier.fillMaxWidth(), label = { Text(name) }, singleLine = true)
                field("Title", title) { title = it }
                field("Artist", artist) { artist = it }
                field("Album", album) { album = it }
                field("Genre", genre) { genre = it }
                Text("Several genres are written with a semicolon between them.", color = Look.dim, fontSize = 13.sp)
            }
        },
        containerColor = Look.bar,
    )
}

/** Lyrics by words of the user's own, when those found by themselves are wrong or there are none. */
@Composable
fun FindLyrics(model: PlayerModel, song: Song, close: () -> Unit) {
    var query by remember { mutableStateOf("${song.title} ${song.mainArtist}".trim()) }
    // The same words can be searched for again.
    var asked by remember { mutableStateOf(0) }
    var found by remember { mutableStateOf<List<OfferedLyrics>?>(null) }
    var busy by remember { mutableStateOf(false) }
    var added by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { added = model.hasAddedLyrics(song.file) }
    LaunchedEffect(asked) {
        if (asked == 0) return@LaunchedEffect
        busy = true
        found = model.findLyrics(query)
        busy = false
    }
    AlertDialog(
        close,
        confirmButton = { TextButton(close) { Text("Close") } },
        dismissButton = {
            if (added) TextButton({ model.setLyrics(song, null); close() }) { Text("Remove added lyrics", color = Look.error) }
        },
        title = { Text("Find lyrics") },
        text = {
            Column {
                OutlinedTextField(
                    query, { query = it }, Modifier.fillMaxWidth(), singleLine = true,
                    label = { Text("Title and artist") },
                    trailingIcon = {
                        if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                        else IconButton({ if (query.isNotBlank()) asked++ }) { Icon(Icons.search, "Search") }
                    },
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions { if (query.isNotBlank() && !busy) asked++ },
                )
                val list = found
                if (list == null || list.isEmpty()) Text(
                    if (list == null) "Search by lrclib.net. It receives only the words typed here." else "Nothing found",
                    Modifier.padding(4.dp, 14.dp), Look.dim, fontSize = 13.sp,
                ) else LazyColumn(Modifier.padding(top = 8.dp).heightIn(max = 340.dp)) {
                    items(list) { one ->
                        Row(
                            Modifier.fillMaxWidth().clickable { model.setLyrics(song, one.text); close() }
                                .padding(4.dp, 9.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Line(one.title, Look.text)
                                Line(listOf(one.artist, one.album).filter { it != "" }.joinToString(" · "), Look.dim, size = 13)
                                if (one.timed) Line("Follows the music", Look.accent, size = 12)
                            }
                            Line(clock(one.durationMs.toLong()), Look.dim, size = 13)
                        }
                    }
                }
            }
        },
        containerColor = Look.bar,
    )
}
