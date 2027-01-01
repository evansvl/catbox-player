package moe.catbox.player

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.catbox_mobile.Heard
import uniffi.catbox_mobile.Span
import uniffi.catbox_mobile.Stats

private const val GB = 1_000_000_000L
private const val HOME_PAGE = "https://github.com/evansvl/catbox-player"
const val NEW_VERSION = "$HOME_PAGE/releases/latest/download/catbox-player-android.apk"

@Composable
fun SettingsScreen(model: PlayerModel) = Page("Settings", model.places::back) {
    val settings = model.settings
    val scope = rememberCoroutineScope()
    val browser = LocalUriHandler.current
    var used by remember { mutableStateOf<Long?>(null) }
    var choosing by remember { mutableStateOf(false) }
    var clearing by remember { mutableStateOf(false) }
    val offline = App.instance.offline
    val lists = model.playlists.count { it.id in settings.keptLists }
    LaunchedEffect(offline.state, settings.offline) { used = model.cacheUsed() }

    Group("Lyrics") {
        Entry(
            Icons.lyrics, "Find lyrics automatically", "Ask lrclib.net about songs that come without lyrics",
            { settings.autoLyrics = !settings.autoLyrics },
        ) { Switch(settings.autoLyrics, { settings.autoLyrics = it }) }
    }
    var routing by remember { mutableStateOf(false) }
    Group("Import from other sites") {
        val server = settings.proxy.substringAfterLast('@').substringAfter("://")
        Entry(
            Icons.link, "Proxy", when (server) {
                "" -> "For when YouTube or SoundCloud do not work on your network"
                Fetch.FREE -> "Free ones, found automatically"
                else -> "Through $server"
            }, { routing = true },
        )
    }
    if (routing) ProxyDialog(settings) { routing = false }
    var stopping by remember { mutableStateOf(false) }
    val turn = {
        if (!settings.offline) settings.offline = true
        else if ((used ?: 0) > settings.cacheLimit) stopping = true
        else settings.offline = false
    }
    Group("Storage") {
        Entry(
            Icons.storage, "Listen offline",
            when {
                settings.offline -> tell(offline.state)
                lists == 0 -> "Keep all your music on this phone"
                else -> "Keep all your music on this phone, not just ${count(lists, "playlist")}"
            },
            turn,
        ) { Switch(settings.offline, { turn() }) }
        HorizontalDivider(Modifier.padding(start = 78.dp), color = Look.line)
        if (offline.on) {
            Entry(
                Icons.phone, "Use mobile data", "Download music without Wi-Fi too",
                { settings.offlineMobile = !settings.offlineMobile },
            ) { Switch(settings.offlineMobile, { settings.offlineMobile = it }) }
            HorizontalDivider(Modifier.padding(start = 78.dp), color = Look.line)
        }
        val taken = used?.let {
            when {
                settings.offline -> "${space(it)} used, as much as it takes"
                lists == 0 -> "${space(it)} of ${space(settings.cacheLimit)} used"
                else -> "${space(it)} used. ${space(settings.cacheLimit)} at most, besides downloaded playlists"
            }
        }.orEmpty()
        Entry(Icons.note, "Space for music", taken, { if (!settings.offline) choosing = true })
        HorizontalDivider(Modifier.padding(start = 78.dp), color = Look.line)
        Entry(Icons.trash, "Delete downloaded music", "Songs are downloaded again when you play them", { clearing = true })
    }
    Group("Updates") {
        var status by remember { mutableStateOf<String?>(null) }
        Entry(
            Icons.sync, "Check for updates", "Ask GitHub every hour whether there is a new version",
            { settings.updates = !settings.updates },
        ) { Switch(settings.updates, { settings.updates = it }) }
        HorizontalDivider(Modifier.padding(start = 78.dp), color = Look.line)
        val update = model.update
        if (update != null) Entry(Icons.storage, "Version $update is out", "Download it", { browser.openUri(NEW_VERSION) })
        else Entry(Icons.search, "Check now", status ?: "This is version ${BuildConfig.VERSION_NAME}", {
            status = "Asking GitHub…"
            scope.launch {
                status = runCatching { model.askForUpdate() }
                    .fold({ "You have the latest version" }, { "Cannot check: ${it.message}" })
            }
        })
    }
    Group("About") {
        Entry(Icons.info, "Catbox Player ${BuildConfig.VERSION_NAME}", "Free software under the GPL-3.0. Source code on GitHub", {
            browser.openUri(HOME_PAGE)
        })
    }

    if (choosing) AlertDialog(
        { choosing = false },
        confirmButton = { TextButton({ choosing = false }) { Text("Cancel") } },
        title = { Text("Space for music") },
        text = {
            Column {
                listOf(GB, 5 * GB / 2, 5 * GB, 10 * GB, 20 * GB, 50 * GB).forEach { size ->
                    val choose = { settings.cacheLimit = size; choosing = false }
                    Row(
                        Modifier.fillMaxWidth().clip(Look.pill).selectable(settings.cacheLimit == size, onClick = choose),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(settings.cacheLimit == size, choose)
                        Text(space(size))
                    }
                }
            }
        },
        containerColor = Look.bar,
    )
    if (stopping) Question(
        "Stop listening offline?",
        "Only ${space(settings.cacheLimit)} of music stays on this phone${if (lists > 0) ", besides downloaded playlists" else ""}. The rest is deleted, and plays over the internet.", "Stop",
        { stopping = false },
    ) {
        scope.launch {
            model.stopOffline()
            used = model.cacheUsed()
        }
    }
    if (clearing) Question(
        "Delete downloaded music?", "It stays on catbox, but without internet it will not play." +
            (if (settings.offline) " This also turns off listening offline." else "") +
            if (lists > 0) " Your playlists are no longer kept here either." else "", "Delete",
        { clearing = false },
    ) {
        scope.launch {
            model.clearCache()
            used = model.cacheUsed()
        }
    }
}

private val HINTS = listOf(
    "Only importing goes through a proxy, and nothing else does.",
    "Strangers run these servers. They see that you visit YouTube and SoundCloud, but not what you do there. " +
        "They are slow, and may not work everywhere.",
    "HTTP works too. With a password: socks5://name:password@address:port",
)

/** Where the user says which server importing goes through. */
@Composable
fun ProxyDialog(settings: Settings, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var way by rememberSaveable {
        mutableStateOf(if (settings.proxy == "") 0 else if (settings.proxy == Fetch.FREE) 1 else 2)
    }
    var text by rememberSaveable { mutableStateOf(settings.proxy.takeIf { it != Fetch.FREE }.orEmpty()) }
    val chosen = { listOf("", Fetch.FREE, text.trim())[way] }
    val status = remember { mutableStateOf("") }
    val bad = remember { mutableStateOf(false) }
    var job by remember { mutableStateOf<Job?>(null) }
    fun say(what: String, isBad: Boolean) { status.value = what; bad.value = isBad }
    AlertDialog(
        close,
        confirmButton = {
            TextButton({
                runCatching { chosen().also { if (it != Fetch.FREE) Fetch.route(it) } }
                    .onSuccess { settings.proxy = it; close() }
                    .onFailure { say(it.message.orEmpty(), true) }
            }) { Text("Save") }
        },
        dismissButton = {
            TextButton({
                job?.cancel()
                say(if (way == 1) "Looking for a free one. This can take a minute…" else "Asking YouTube…", false)
                val setting = chosen()
                job = scope.launch {
                    val result = withContext(Dispatchers.IO) { runCatching { Fetch.check(setting) } }
                    result.onSuccess { say("It works", false) }.onFailure { say(it.message ?: "It does not work", true) }
                }
            }) { Text("Check") }
        },
        title = { Text("Proxy") },
        text = {
            Column {
                listOf("None", "Free ones, found automatically", "My own").forEachIndexed { i, name ->
                    val choose = { way = i; job?.cancel(); say("", false) }
                    Row(
                        Modifier.fillMaxWidth().clip(Look.pill).selectable(way == i, onClick = choose),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(way == i, choose)
                        Text(name)
                    }
                }
                if (way == 2) OutlinedTextField(
                    text, { text = it; job?.cancel(); say("", false) }, Modifier.fillMaxWidth().padding(vertical = 12.dp), singleLine = true,
                    label = { Text("socks5://address:port") },
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri),
                )
                Text(
                    status.value.ifEmpty { HINTS[way] }, Modifier.padding(top = 8.dp),
                    color = if (bad.value) Look.error else Look.dim, fontSize = 13.sp,
                )
            }
        },
        containerColor = Look.bar,
    )
}

@Composable
fun StatsScreen(model: PlayerModel) = Page("Listening stats", model.places::back) {
    var span by rememberSaveable { mutableStateOf(Span.MONTH) }
    var stats by remember { mutableStateOf<Stats?>(null) }
    // With what was heard on the other devices by now.
    LaunchedEffect(Unit) { model.lookNow() }
    LaunchedEffect(span, model.changes) { stats = model.stats(span) }
    Row(Modifier.clip(Look.pill).background(Look.bar).padding(4.dp)) {
        listOf(Span.MONTH to "This month", Span.YEAR to "This year", Span.ALL to "All time").forEach { (one, name) ->
            val on = one == span
            Box(
                Modifier.weight(1f).height(40.dp).clip(Look.pill)
                    .background(if (on) Look.accent.copy(alpha = 0.2f) else Color.Transparent)
                    .selectable(on) { span = one },
                Alignment.Center,
            ) { Text(name, color = if (on) Look.accent else Look.dim, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
        }
    }
    val heard = stats ?: return@Page
    Row(Modifier.padding(top = 14.dp), Arrangement.spacedBy(10.dp)) {
        Number(time(heard.seconds.toLong()), "listened", Modifier.weight(1.3f))
        Number("${heard.plays}", if (heard.plays == 1u) "play" else "plays", Modifier.weight(1f))
        Number("${heard.differentTracks}", if (heard.differentTracks == 1u) "song" else "songs", Modifier.weight(1f))
    }
    if (heard.tracks.isEmpty()) return@Page Text(
        "Listen to something, and it will show up here.", Modifier.padding(4.dp, 24.dp), Look.dim,
    )
    Top("Top songs", heard.tracks) { model.byFile[it.what]?.let { song -> Triple(song.title, song.artist, song.file) } }
    Top("Top artists", heard.artists) { artist ->
        val song = model.songs.find { song -> song.artists.any { it.equals(artist.what, ignoreCase = true) } }
        Triple(artist.what, time(artist.seconds.toLong()), song?.file)
    }
}

@Composable
private fun Number(value: String, name: String, modifier: Modifier) = Column(
    modifier.clip(rounded(24)).background(Look.bar).padding(16.dp, 14.dp)
) {
    Line(value, Look.text, FontWeight.SemiBold, 20)
    Line(name, Look.dim, size = 13)
}

@Composable
private fun Top(title: String, all: List<Heard>, about: (Heard) -> Triple<String, String, String?>?) {
    val list = all.take(10)
    if (list.isEmpty()) return
    val most = list.maxOf { it.plays }.toFloat()
    Group(title) { list.forEach { heard ->
        val (name, details, cover) = about(heard) ?: return@forEach
        Row(Modifier.padding(16.dp, 9.dp), verticalAlignment = Alignment.CenterVertically) {
            Cover(cover, Covers.SMALL, 12.dp, Modifier.size(46.dp))
            Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                Line(name, Look.text)
                Line(details, Look.dim, size = 13)
                Box(
                    Modifier.padding(top = 5.dp).fillMaxWidth(heard.plays.toFloat() / most).height(3.dp)
                        .background(Look.accent, Look.pill)
                )
            }
            Text("${heard.plays}", color = Look.dim, fontSize = 14.sp)
        }
    } }
}

/** A page with a big title, as those outside the library have. */
@Composable
fun Page(title: String, back: () -> Unit, content: @Composable ColumnScope.() -> Unit) = Column {
    IconButton(back, Modifier.padding(12.dp, 8.dp)) { Icon(Icons.back, "Back") }
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp, 0.dp, 16.dp, 24.dp)) {
        Text(title, Modifier.padding(4.dp, 20.dp), fontSize = 34.sp, fontWeight = FontWeight.Bold)
        content()
    }
}

@Composable
fun Group(title: String, entries: @Composable ColumnScope.() -> Unit) {
    Text(title, Modifier.padding(6.dp, 22.dp, 6.dp, 10.dp), Look.accent, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    Column(
        Modifier.fillMaxWidth().clip(rounded(26)).background(Look.bar).padding(vertical = 4.dp),
        content = entries,
    )
}

@Composable
fun Entry(
    icon: ImageVector, title: String, details: String, click: () -> Unit, control: (@Composable () -> Unit)? = null,
) = Row(
    Modifier.fillMaxWidth().clickable(onClick = click).padding(16.dp, 14.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    Box(Modifier.size(46.dp).background(Look.background, rounded(15)), Alignment.Center) {
        Icon(icon, null, Modifier.size(22.dp))
    }
    Column(Modifier.weight(1f).padding(start = 16.dp, end = 8.dp)) {
        Text(title, fontSize = 16.sp, fontWeight = FontWeight.Medium)
        Text(details, color = Look.dim, fontSize = 13.sp, lineHeight = 18.sp)
    }
    control?.invoke()
}

fun tell(state: Offline.State) = when (state) {
    Offline.State.Looking -> "Looking what is missing…"
    is Offline.State.Going -> "Downloading: ${state.here} of ${count(state.count, "song")} are here"
    is Offline.State.Waiting -> "Waiting for ${if (state.forWifi) "Wi-Fi" else "a network"}. Missing: ${count(state.left, "song")}"
    is Offline.State.Full -> "There is no room left on this phone. Missing: ${count(state.left, "song")}"
    is Offline.State.Failed -> "Missing: ${count(state.left, "song")}. It is tried again later. ${state.reason}"
    is Offline.State.Done -> "All of your music is on this phone"
}

private fun space(bytes: Long): String {
    if (bytes < GB) return "${bytes / 1_000_000} MB"
    val tenths = (bytes + GB / 20) / (GB / 10)
    return if (tenths % 10 == 0L) "${tenths / 10} GB" else "${tenths / 10}.${tenths % 10} GB"
}

private fun time(seconds: Long): String {
    val minutes = seconds / 60
    return if (minutes < 60) "$minutes min" else "${minutes / 60} h ${minutes % 60} min"
}
