package moe.catbox.player

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the import screen shows. Stays when the phone is turned. */
class Import(private val scope: CoroutineScope) {
    var query by mutableStateOf("")
    var site by mutableStateOf(Fetch.Site.YouTube)
    var busy by mutableStateOf(false)
        private set
    var problem by mutableStateOf<String?>(null)
        private set
    var found by mutableStateOf<Fetch.Found?>(null)
        private set
    /** Whether to make a playlist of it. */
    var listed by mutableStateOf(true)
    val chosen = mutableStateListOf<String>()
    private var search: Job? = null

    fun clear() {
        search?.cancel()
        query = ""
        busy = false
        problem = null
        found = null
        listed = true
        chosen.clear()
    }

    /** One that another app has shared. */
    fun open(link: String) {
        clear()
        query = link
        search()
    }

    fun search() {
        val (words, site) = query.trim() to site
        if (words == "") return
        search?.cancel()
        busy = true
        problem = null
        found = null
        chosen.clear()
        search = scope.launch {
            val result = withContext(Dispatchers.IO) { runCatching { Fetch.find(words, site) } }
            result.onSuccess {
                found = it
                // By a link all of it is wanted; of what was searched for, one is.
                if (Fetch.linkIn(words) != null) chosen += it.items.map(Fetch.Item::url)
            }.onFailure { problem = it.message ?: "The site could not be read" }
            busy = false
        }
    }
}

@Composable
fun ImportScreen(model: PlayerModel) = Column(Modifier.fillMaxSize().imePadding()) {
    val context = LocalContext.current
    val keyboard = LocalFocusManager.current
    val import = model.import
    val (busy, problem, found) = Triple(import.busy, import.problem, import.found)
    val chosen = import.chosen
    val search = { keyboard.clearFocus(); import.search() }
    Title("Import music", model.places::back)
    Column(Modifier.padding(horizontal = 18.dp)) {
        OutlinedTextField(
            import.query, { import.query = it }, Modifier.fillMaxWidth(), singleLine = true,
            label = { Text("Link, or title and artist") },
            trailingIcon = {
                if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                else IconButton(search) { Icon(Icons.search, "Find") }
            },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search), keyboardActions = KeyboardActions { search() },
        )
        Row(Modifier.padding(vertical = 10.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            Text("Search words on", color = Look.dim, fontSize = 13.sp)
            Fetch.Site.entries.forEach { Chip(it.title, it == import.site) { import.site = it } }
        }
    }
    val items = found?.items
    val settings = model.settings
    val free = settings.proxy == Fetch.FREE
    var routing by remember { mutableStateOf(false) }
    if (routing) ProxyDialog(settings) { routing = false }
    if (problem != null) Row(Modifier.padding(horizontal = 8.dp)) {
        if (!free) TextButton({ settings.proxy = Fetch.FREE; import.search() }) { Text("Try free proxies") }
        TextButton({ routing = true }) { Text("Proxy settings") }
    }
    if (busy && free) return@Column Text(
        "Going through a free proxy. Finding one can take a minute.", Modifier.padding(20.dp, 8.dp), Look.dim,
    )
    if (items == null || items.isEmpty()) return@Column Text(
        problem ?: if (items != null) "Nothing found" else
            "Paste a link to a track or a playlist from YouTube, SoundCloud or Bandcamp, or share it to the player from " +
                "another app.\n\nImport what you may copy: files go to your catbox, open to anyone with their link.",
        Modifier.padding(20.dp, 8.dp), if (problem != null) Look.error else Look.dim,
    )
    LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
        if (items.size > 1) item {
            val all = chosen.size == items.size
            TextButton({ chosen.clear(); if (!all) chosen += items.map { it.url } }, Modifier.padding(horizontal = 8.dp)) {
                Text(if (all) "Choose none" else "Choose all")
            }
        }
        items(items) { item ->
            val on = item.url in chosen
            val turn = { if (!chosen.remove(item.url)) chosen += item.url }
            Row(
                Modifier.fillMaxWidth().clickable(onClick = turn).padding(8.dp, 4.dp, 20.dp, 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Checkbox(on, { turn() })
                Column(Modifier.weight(1f).padding(horizontal = 6.dp)) {
                    Line(item.title, Look.text)
                    Line(item.artist, Look.dim, size = 13)
                }
                if (item.seconds > 0) Line(clock(item.seconds * 1000), Look.dim, size = 13)
            }
        }
    }
    val name = found?.name
    if (name != null) Row(
        Modifier.fillMaxWidth().clickable { import.listed = !import.listed }.padding(8.dp, 0.dp, 20.dp, 0.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(import.listed, { import.listed = it })
        Line("Put them in the playlist “$name”", Look.text, size = 14)
    }
    Button({
        UploadService.import(context, items.filter { it.url in chosen }, name.takeIf { import.listed })
        model.places.back()
    }, Modifier.fillMaxWidth().padding(18.dp, 10.dp), enabled = chosen.isNotEmpty()) {
        Text(if (chosen.isEmpty()) "Choose what to import" else "Import ${count(chosen.size, "song")}")
    }
}
