package moe.catbox.player

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.catbox_mobile.Song
import uniffi.catbox_mobile.SongList

/** An album, artist or playlist among others. */
private class Tile(
    val key: String,
    val title: String,
    val details: String,
    val songs: List<Song>,
    val place: Place,
    val more: (() -> Unit)? = null,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TabScreen(model: PlayerModel, menu: (Song) -> Unit) =
    PullToRefreshBox(model.pulled, model::sync, Modifier.fillMaxSize()) {
        val tab = model.places.tab
        when {
            !model.loaded -> {}
            // Playlists can be made before there is music.
            model.songs.isEmpty() && tab != Tab.Playlists ->
                Empty(tab.chosen, "No music yet", "Add songs with the plus above, or on your computer and then pull down to sync")
            else -> when (tab) {
                Tab.Home -> HomeScreen(model)
                Tab.Albums -> AlbumsTab(model)
                Tab.Songs -> SongsTab(model, menu)
                Tab.Playlists -> PlaylistsTab(model)
                Tab.Artists -> ArtistsTab(model)
            }
        }
    }

@Composable
private fun SongsTab(model: PlayerModel, menu: (Song) -> Unit) {
    val shown = model.settings.songs
    val songs = remember(model.songs, shown) {
        model.songs.ordered(shown, { it.title }, { it.added })
    }
    Songs(model, songs, menu) {
        Toolbar(shown, { model.settings.songs = it }, listOf(By.Artist, By.Name, By.Added), false)
    }
}

@Composable
private fun AlbumsTab(model: PlayerModel) {
    val shown = model.settings.albums
    val tiles = remember(model.songs, shown) {
        val albums = model.songs.filter { it.album != "" }.groupBy { it.place() }.map { (album, songs) ->
            val by = if (album.artist == "") "" else "${album.artist} · "
            Tile("$album", album.name, by + count(songs.size, "track"), songs, album)
        }
        albums.ordered(shown, { it.title }, { tile -> tile.songs.maxOf { it.added } })
    }
    Tiles(model, tiles, shown, Icons.albumFull, "No albums found") {
        Toolbar(shown, { model.settings.albums = it }, listOf(By.Artist, By.Name, By.Added), true)
    }
}

@Composable
private fun ArtistsTab(model: PlayerModel) {
    val shown = model.settings.artists
    val tiles = remember(model.songs, shown) {
        val artists = model.songs.flatMap { song -> song.artists.map { it to song } }
            // Artists are the same in any letters.
            .groupBy { it.first.lowercase() }.map { (key, found) ->
                val name = found[0].first
                Tile(key, name, count(found.size, "track"), found.map { it.second }, Place.Artist(name))
            }
        artists.ordered(shown, { it.title }, { it.songs.size.toLong() })
    }
    Tiles(model, tiles, shown, Icons.artistFull, "No artists found", round = true) {
        Toolbar(shown, { model.settings.artists = it }, listOf(By.Name, By.Tracks), true)
    }
}

@Composable
private fun PlaylistsTab(model: PlayerModel) = Box(Modifier.fillMaxSize()) {
    val shown = model.settings.playlists
    var menu by remember { mutableStateOf<SongList?>(null) }
    var naming by remember { mutableStateOf(false) }
    val tiles = remember(model.playlists, model.songs, shown) {
        val lists = model.playlists.map { list ->
            val details = count(list.files.size, "track")
            Tile(list.id, list.name, details, model.known(list.files), Place.Playlist(list.id)) { menu = list }
        }
        lists.ordered(shown, { it.title }, { 0 })
    }
    Tiles(model, tiles, shown, null, "") {
        Row(Modifier.padding(bottom = 6.dp), Arrangement.spacedBy(14.dp)) {
            Shelf("Liked", Icons.heartOutline, Color(0xFF573C52), Color(0xFFE6CADF), Modifier.weight(1f)) {
                model.places.open(Place.Liked)
            }
            Shelf("History", Icons.history, Color(0xFF27406B), Color(0xFFBBD2FF), Modifier.weight(1f)) {
                model.places.open(Place.List(Made.History))
            }
        }
        if (tiles.isNotEmpty()) Toolbar(shown, { model.settings.playlists = it }, listOf(By.Name), true)
        else Text("Your playlists will be here", Modifier.padding(4.dp, 18.dp), Look.dim)
    }
    FloatingActionButton(
        { naming = true }, Modifier.align(Alignment.BottomEnd).padding(20.dp).size(64.dp),
        rounded(20), Look.accent, Look.background,
    ) { Icon(Icons.plus, "New playlist", Modifier.size(26.dp)) }
    menu?.let { list -> PlaylistMenu(model, list) { menu = null } }
    if (naming) NameDialog("New playlist", "", "Create", { naming = false }, model::createPlaylist)
}

private fun <T> List<T>.ordered(shown: Shown, name: (T) -> String, number: (T) -> Long): List<T> {
    val list = when (shown.by) {
        // As the core has them.
        By.Artist -> this
        By.Name -> sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER, name))
        By.Added, By.Tracks -> sortedByDescending(number)
    }
    return if (shown.turned) list.reversed() else list
}

/** What to order by, which way, and whether as a list or a grid. */
@Composable
private fun Toolbar(shown: Shown, change: (Shown) -> Unit, choices: List<By>, grids: Boolean) = Row(
    Modifier.fillMaxWidth().padding(vertical = 6.dp), Arrangement.SpaceBetween, Alignment.CenterVertically,
) {
    var open by remember { mutableStateOf(false) }
    Row(
        Modifier.height(44.dp).clip(Look.pill).background(Look.bar),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box {
            val click = { if (choices.size > 1) open = true else change(shown.copy(turned = !shown.turned)) }
            Text(
                shown.by.title, Modifier.clickable(onClick = click).padding(18.dp, 12.dp, 6.dp, 12.dp),
                fontSize = 14.sp, fontWeight = FontWeight.Medium,
            )
            DropdownMenu(open, { open = false }, containerColor = Look.raised) {
                choices.forEach { by ->
                    DropdownMenuItem({ Text(by.title, color = if (by == shown.by) Look.accent else Look.text) }, {
                        open = false
                        change(shown.copy(by = by, turned = false))
                    })
                }
            }
        }
        IconButton({ change(shown.copy(turned = !shown.turned)) }) {
            Icon(Icons.arrowUp, "Turn around", Modifier.size(18.dp).rotate(if (shown.turned) 180f else 0f))
        }
    }
    if (grids) Row(Modifier.clip(Look.pill).background(Look.bar).padding(4.dp)) {
        listOf(false to Icons.rows, true to Icons.grid).forEach { (grid, icon) ->
            val on = shown.grid == grid
            Box(
                Modifier.size(46.dp, 36.dp).clip(Look.pill)
                    .background(if (on) Look.accent.copy(alpha = 0.2f) else Color.Transparent)
                    .selectable(on) { change(shown.copy(grid = grid)) },
                Alignment.Center,
            ) {
                val color = if (on) Look.accent else Look.dim
                Icon(icon, if (grid) "Grid" else "List", Modifier.size(20.dp), color)
            }
        }
    }
}

@Composable
private fun Shelf(
    name: String, icon: ImageVector, back: Color, front: Color, modifier: Modifier, open: () -> Unit,
) = Box(
    modifier.height(116.dp).clip(rounded(26)).background(back).clickable(onClick = open)
) {
    Icon(icon, null, Modifier.align(Alignment.BottomEnd).offset(18.dp, 18.dp).size(88.dp), front.copy(alpha = 0.18f))
    Box(Modifier.padding(16.dp).size(36.dp).background(front, Look.pill), Alignment.Center) {
        Icon(icon, null, Modifier.size(20.dp), back)
    }
    Text(
        name, Modifier.align(Alignment.BottomStart).padding(16.dp, 14.dp), front,
        fontSize = 19.sp, fontWeight = FontWeight.SemiBold,
    )
}

@Composable
private fun Tiles(
    model: PlayerModel, tiles: List<Tile>, shown: Shown, icon: ImageVector?, none: String,
    round: Boolean = false, head: @Composable () -> Unit,
) {
    if (tiles.isEmpty() && icon != null) return Empty(icon, none, "")
    LazyVerticalGrid(
        if (shown.grid) GridCells.Adaptive(150.dp) else GridCells.Fixed(1), Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp, 6.dp, 16.dp, 96.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalArrangement = Arrangement.spacedBy(if (shown.grid) 16.dp else 0.dp),
    ) {
        item(span = { GridItemSpan(maxLineSpan) }) { Column { head() } }
        items(tiles, { it.key }) { tile ->
            if (shown.grid) GridTile(model, tile, round) else RowTile(model, tile, round)
        }
    }
}

@Composable
private fun GridTile(model: PlayerModel, tile: Tile, round: Boolean) = Column(
    Modifier.clip(rounded(24)).clickable { model.places.open(tile.place) },
    horizontalAlignment = if (round) Alignment.CenterHorizontally else Alignment.Start,
) {
    Box {
        Cover(
            tile.songs.firstOrNull()?.file, Covers.TILE, if (round) 200.dp else 24.dp,
            Modifier.fillMaxWidth().aspectRatio(1f),
        )
        if (!round && tile.songs.isNotEmpty()) Badge(Icons.play, "Play ${tile.title}", Alignment.BottomStart) {
            model.play(tile.songs, 0)
        }
        tile.more?.let { Badge(Icons.more, "More", Alignment.TopEnd, it) }
    }
    Column(
        Modifier.padding(4.dp, 8.dp, 4.dp, 4.dp),
        horizontalAlignment = if (round) Alignment.CenterHorizontally else Alignment.Start,
    ) {
        Line(tile.title, Look.text, FontWeight.Medium)
        Line(tile.details, Look.dim, size = 13)
    }
}

/** A button on a cover, whatever its colors. */
@Composable
private fun androidx.compose.foundation.layout.BoxScope.Badge(
    icon: ImageVector, name: String, place: Alignment, click: () -> Unit,
) = Box(
    Modifier.align(place).padding(8.dp).size(40.dp).clip(rounded(14))
        .background(Look.background.copy(alpha = 0.6f)).clickable(onClick = click),
    Alignment.Center,
) { Icon(icon, name, Modifier.size(18.dp)) }

@Composable
private fun RowTile(model: PlayerModel, tile: Tile, round: Boolean) = Row(
    Modifier.fillMaxWidth().clip(rounded(16)).clickable { model.places.open(tile.place) }
        .padding(4.dp, 7.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    Cover(tile.songs.firstOrNull()?.file, Covers.SMALL, if (round) 27.dp else 12.dp, Modifier.size(54.dp))
    Column(Modifier.weight(1f).padding(start = 14.dp)) {
        Line(tile.title, Look.text, size = 16)
        Line(tile.details, Look.dim, size = 13)
    }
    tile.more?.let { IconButton(it) { Icon(Icons.more, "More", Modifier.size(20.dp), Look.dim) } }
}

@Composable
fun Title(text: String, back: () -> Unit) = Row(
    Modifier.fillMaxWidth().height(64.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically,
) {
    IconButton(back) { Icon(Icons.back, "Back") }
    Text(
        text, Modifier.padding(start = 4.dp, end = 16.dp), fontSize = 24.sp, fontWeight = FontWeight.SemiBold,
        maxLines = 1, overflow = TextOverflow.Ellipsis,
    )
}

@Composable
fun PlaceScreen(model: PlayerModel, place: Place, menu: (Song) -> Unit) = Column {
    val places = model.places
    val list = (place as? Place.Playlist)?.let { open -> model.playlists.find { it.id == open.id } }
    val mix = (place as? Place.Mix)?.let { open -> model.home?.mixes?.find { it.id == open.id } }
    val songs = remember(model.songs, model.home, place, list) {
        when (place) {
            is Place.Album -> model.songs.filter { it.place() == place }
            is Place.Artist -> model.songs.filter { song ->
                song.artists.any { it.equals(place.name, ignoreCase = true) }
            }
            is Place.Playlist -> model.known(list?.files.orEmpty())
            is Place.Mix -> model.known(mix?.files.orEmpty())
            is Place.List -> model.known(model.home?.let(place.made.of).orEmpty())
            else -> model.songs.filter { it.liked }
        }
    }
    val title = when (place) {
        is Place.Album -> place.name
        is Place.Artist -> place.name
        is Place.Playlist -> list?.name.orEmpty()
        is Place.Mix -> "${mix?.name.orEmpty()} mix"
        is Place.List -> place.made.title
        else -> "Liked"
    }
    Title(title, places::back)
    if (songs.isEmpty()) return@Column when (place) {
        is Place.List -> Empty(Icons.history, "Nothing here yet", "This list makes itself while you listen")
        Place.Liked -> Empty(Icons.heart, "Nothing here yet", "Tap the heart of a song you like")
        else -> Empty(Icons.playlist, "Nothing here yet", "") {
            list?.let { Button({ places.open(Place.Fill(it.id)) }) { Text("Add songs") } }
        }
    }
    Songs(model, songs, menu, numbered = place is Place.Album, list = list) {
        Column {
            Row(Modifier.padding(start = 4.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                val rounding = if (place is Place.Artist) 62.dp else 24.dp
                Cover(songs[0].file, Covers.TILE, rounding, Modifier.size(124.dp))
                Column(Modifier.padding(start = 18.dp)) {
                    if (place is Place.Album && place.artist != "") {
                        Text(
                            place.artist, Modifier.clickable { places.open(Place.Artist(place.artist)) },
                            maxLines = 2, overflow = TextOverflow.Ellipsis,
                        )
                    }
                    val length = songs.sumOf { it.durationMs.toLong() }
                    Line("${count(songs.size, "track")} · ${clock(length)}", Look.dim, size = 14)
                    Spacer(Modifier.height(12.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Button({ model.play(songs, 0) }) { Icon(Icons.play, "Play", Modifier.size(20.dp)) }
                        OutlinedButton({ model.playShuffled(songs) }) {
                            Icon(Icons.shuffle, "Shuffle", Modifier.size(20.dp))
                        }
                    }
                }
            }
            list?.let { PlaylistButtons(model, it, songs.size) }
        }
    }
}

/** For adding songs, and for having them without internet. */
@Composable
private fun PlaylistButtons(model: PlayerModel, list: SongList, count: Int) = Column(Modifier.padding(bottom = 8.dp)) {
    val settings = model.settings
    val state = App.instance.offline.state
    val kept = settings.offline || list.id in settings.keptLists
    var missing by remember(list.id) { mutableStateOf<Int?>(null) }
    var forgetting by remember { mutableStateOf(false) }
    LaunchedEffect(state, list.files, kept) { missing = if (kept) model.missing(list) else null }
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        OutlinedButton({ model.places.open(Place.Fill(list.id)) }, Modifier.weight(1f)) {
            Icon(Icons.plus, null, Modifier.size(18.dp))
            Text("Add songs", Modifier.padding(start = 8.dp), maxLines = 1)
        }
        // With all music kept, there is nothing to choose.
        if (!settings.offline) OutlinedButton(
            { if (kept) forgetting = true else model.keep(list) }, Modifier.weight(1f),
            contentPadding = PaddingValues(horizontal = 12.dp),
        ) {
            Icon(Icons.storage, null, Modifier.size(18.dp), if (kept) Look.accent else Look.text)
            val text = when {
                !kept -> "Download"
                missing == 0 -> "Downloaded"
                (missing ?: 0) > 0 && state is Offline.State.Going -> "Downloading"
                // It waits, or is not known yet.
                else -> "Kept offline"
            }
            Text(text, Modifier.padding(start = 8.dp), maxLines = 1)
        }
    }
    val left = missing ?: 0
    if (left > 0) {
        Text(tell(state, left, count), Modifier.padding(4.dp, 8.dp, 4.dp, 0.dp), Look.dim, fontSize = 13.sp)
        if (state is Offline.State.Waiting && state.forWifi) {
            TextButton({ settings.offlineMobile = true }) { Text("Use mobile data") }
        }
    }
    if (forgetting) ForgetQuestion(model, list) { forgetting = false }
}

/** How far a playlist is of which `left` songs are missing. */
private fun tell(state: Offline.State, left: Int, count: Int) = when (state) {
    is Offline.State.Waiting -> "Waiting for ${if (state.forWifi) "Wi-Fi" else "a network"}. Missing: ${count(left, "song")}"
    is Offline.State.Full -> "There is no room left on this phone. Missing: ${count(left, "song")}"
    is Offline.State.Failed -> "Missing: ${count(left, "song")}. It is tried again later. ${state.reason}"
    else -> "${count - left} of ${count(count, "song")} are here"
}

/** Lets the user choose what to add to a playlist. */
@Composable
fun FillScreen(model: PlayerModel, id: String) = Column(Modifier.imePadding()) {
    val list = model.playlists.find { it.id == id }
    var query by rememberSaveable { mutableStateOf("") }
    var chosen by rememberSaveable { mutableStateOf(emptyList<String>()) }
    var found by remember { mutableStateOf<List<Song>?>(null) }
    val scroll = rememberLazyListState()
    var shown by rememberSaveable { mutableStateOf("") }
    LaunchedEffect(query, model.songs) {
        found = if (query.isBlank()) null else model.search(query)
        if (query != shown) scroll.requestScrollToItem(0)
        shown = query
    }
    Title(list?.let { "Add to ${it.name}" }.orEmpty(), model.places::back)
    SearchField(query, { query = it }) { Icon(Icons.search, null, Modifier.padding(12.dp).size(24.dp), Look.dim) }
    val songs = found ?: model.songs
    val there = remember(list) { list?.files.orEmpty().toSet() }
    val new = songs.map { it.file }.filter { it !in there }
    if (found != null && new.size > 1) {
        val all = chosen.containsAll(new)
        TextButton({ chosen = if (all) chosen - new.toSet() else (chosen + new).distinct() }, Modifier.padding(start = 8.dp)) {
            Text(if (all) "Choose none of these" else "Choose all ${new.size}")
        }
    }
    if (songs.isEmpty()) Box(Modifier.weight(1f)) {
        if (query.isBlank()) Empty(Icons.note, "No music yet", "") else Empty(Icons.search, "Nothing found", "Try fewer or other words")
    }
    else LazyColumn(Modifier.weight(1f).fillMaxWidth(), scroll) {
        items(songs, { it.file }) { song ->
            val has = song.file in there
            val on = has || song.file in chosen
            val turn = { chosen = if (on) chosen - song.file else chosen + song.file }
            Row(
                Modifier.fillMaxWidth().toggleable(on, !has, Role.Checkbox) { turn() }
                    .background(if (on && !has) Look.accent.copy(alpha = 0.14f) else Color.Transparent)
                    .padding(20.dp, 7.dp, 8.dp, 7.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Cover(song.file, Covers.SMALL, 12.dp, Modifier.size(50.dp))
                Column(Modifier.weight(1f).padding(start = 14.dp)) {
                    Line(song.title, if (has) Look.dim else Look.text, size = 16)
                    Line(if (has) "Already in the playlist" else song.artist, Look.dim, size = 13)
                }
                Checkbox(on, null, Modifier.padding(12.dp), enabled = !has)
            }
        }
    }
    // In the order they were chosen. Another device may have added some meanwhile, or removed them.
    val adding = model.known(chosen).filter { it.file !in there }
    Button(
        {
            list?.let { model.addTo(it, adding) }
            model.places.back()
        },
        Modifier.fillMaxWidth().padding(20.dp, 10.dp), enabled = list != null && adding.isNotEmpty(),
    ) { Text(if (adding.isEmpty()) "Choose songs to add" else "Add ${count(adding.size, "song")}") }
}

@Composable
private fun SearchField(
    query: String, change: (String) -> Unit, modifier: Modifier = Modifier, start: @Composable () -> Unit,
) = Row(
    Modifier.fillMaxWidth().padding(16.dp, 8.dp).height(56.dp).clip(Look.pill).background(Look.raised)
        .padding(horizontal = 6.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    start()
    TextField(
        query, change, modifier.weight(1f),
        placeholder = { Text("Title, artist, album or genre", maxLines = 1) }, singleLine = true,
        colors = TextFieldDefaults.colors(
            focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent,
            focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent,
        ),
    )
    if (query != "") IconButton({ change("") }) { Icon(Icons.close, "Clear", Modifier.size(20.dp)) }
}

@Composable
fun SearchScreen(model: PlayerModel, menu: (Song) -> Unit) = Column(Modifier.imePadding()) {
    var query by rememberSaveable { mutableStateOf("") }
    var found by remember { mutableStateOf<List<Song>?>(null) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (query == "") focus.requestFocus() }
    LaunchedEffect(query, model.songs) { found = if (query.isBlank()) null else model.search(query) }
    SearchField(query, { query = it }, Modifier.focusRequester(focus)) {
        IconButton(model.places::back) { Icon(Icons.back, "Back") }
    }
    val songs = found ?: return@Column
    if (songs.isEmpty()) Empty(Icons.search, "Nothing found", "Try fewer or other words")
    else Songs(model, songs, menu)
}

/** A list of tracks; a tap plays it from there on. */
@Composable
private fun Songs(
    model: PlayerModel,
    songs: List<Song>,
    menu: (Song) -> Unit,
    numbered: Boolean = false,
    list: SongList? = null,
    head: (@Composable () -> Unit)? = null,
) {
    // Follows the finger before the library knows.
    var order by remember(songs) { mutableStateOf(songs) }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = 6.dp, bottom = 12.dp)) {
    head?.let { item { Box(Modifier.padding(horizontal = 16.dp)) { it() } } }
    itemsIndexed(order, { _, song -> song.file }) { place, song ->
        val marking = model.marked.isNotEmpty()
        SongRow(
            song, model.current == song.file, { menu(song) }, { model.mark(song) },
            number = if (numbered) song.trackNumber.toInt() else null,
            marked = if (marking) song.file in model.marked else null,
            handle = if (!marking || list == null) null else ({
                Handle(song.title, {
                    val at = order.indexOfFirst { it.file == song.file }
                    if (order != songs) model.move(list, song.file, order.getOrNull(at + 1)?.file)
                }) { by ->
                    val at = order.indexOfFirst { it.file == song.file }
                    val fits = at + by in order.indices
                    if (fits) order = order.toMutableList().apply { add(at + by, removeAt(at)) }
                    fits
                }
            }),
        ) { if (marking) model.mark(song) else model.play(order, place) }
    }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SongRow(
    song: Song, current: Boolean, menu: () -> Unit, mark: () -> Unit, number: Int?, marked: Boolean?,
    handle: (@Composable () -> Unit)?, play: () -> Unit,
) = Row(
    Modifier.fillMaxWidth().combinedClickable(onLongClick = mark, onClick = play)
        .background(if (marked == true) Look.accent.copy(alpha = 0.14f) else Color.Transparent)
        .padding(start = 20.dp, top = 7.dp, bottom = 7.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    if (number == null) Cover(song.file, Covers.SMALL, 12.dp, Modifier.size(50.dp))
    else Text(if (number > 0) "$number" else "", Modifier.width(24.dp), Look.dim)
    Column(Modifier.weight(1f).padding(start = 14.dp)) {
        Line(song.title, if (current) Look.accent else Look.text, size = 16)
        if (song.artist != "") Line(song.artist, Look.dim, size = 13)
    }
    if (song.liked) Icon(Icons.heart, "Liked", Modifier.padding(start = 10.dp).size(13.dp), Look.accent)
    Text(clock(song.durationMs.toLong()), Modifier.padding(start = 10.dp), Look.dim, fontSize = 13.sp)
    if (marked == null) IconButton(menu) { Icon(Icons.more, "More", Modifier.size(20.dp), Look.dim) }
    else {
        handle?.invoke()
        Checkbox(marked, { mark() })
    }
}

@Composable
fun Line(text: String, color: Color, weight: FontWeight? = null, size: Int = 15) =
    Text(text, color = color, fontSize = size.sp, fontWeight = weight, maxLines = 1, overflow = TextOverflow.Ellipsis)

@Composable
fun Empty(icon: ImageVector, title: String, hint: String, button: (@Composable () -> Unit)? = null) = LazyColumn(
    // Scrolls, so that it can be pulled down.
    Modifier.fillMaxSize().padding(32.dp), verticalArrangement = Arrangement.Center,
    horizontalAlignment = Alignment.CenterHorizontally,
) {
    item { Icon(icon, null, Modifier.size(96.dp), Look.dim) }
    item { Text(title, Modifier.padding(top = 18.dp), fontSize = 22.sp, fontWeight = FontWeight.Medium) }
    if (hint != "") item {
        Text(hint, Modifier.padding(top = 6.dp), Look.dim, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
    }
    button?.let { item { Box(Modifier.padding(top = 18.dp)) { it() } } }
}
