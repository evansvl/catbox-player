package moe.catbox.player

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.NavigationDrawerItemDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import uniffi.catbox_mobile.Song

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LibraryScreen(model: PlayerModel, openPlayer: (Side) -> Unit) {
    val places = model.places
    val drawer = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    val close: () -> Unit = { scope.launch { drawer.close() } }
    ModalNavigationDrawer(
        { Drawer(model, close) { openPlayer(Side.Queue) } },
        drawerState = drawer,
        // Swiping from the edge is the system's gesture for going back.
        gesturesEnabled = drawer.isOpen,
    ) {
        var menu by remember { mutableStateOf<Song?>(null) }
        val states = rememberSaveableStateHolder()
        val place = places.opened.lastOrNull()
        BackHandler(place == null && places.tab != Tab.Home) { places.open(Tab.Home) }
        BackHandler(place != null) { places.back() }
        BackHandler(drawer.isOpen, close)
        val low = lying()
        // Behind the keyboard there is no use for the bars.
        val typing = place == Place.Search && WindowInsets.isImeVisible
        val tabs = place != Place.Settings && place != Place.Stats && !typing
        Row(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))) {
            if (low && tabs) Column(
                Modifier.background(Look.bar).statusBarsPadding().navigationBarsPadding().width(84.dp).fillMaxHeight()
                    .selectableGroup()
            ) { Tabs(places) { Modifier.weight(1f).fillMaxWidth() } }
            Column(Modifier.weight(1f)) {
                Column(Modifier.weight(1f).statusBarsPadding()) {
                    if (place == null) SearchBar(model) { scope.launch { drawer.open() } }
                    // Keeps where each list was scrolled to.
                    states.SaveableStateProvider("${places.opened.size} ${place ?: places.tab}") {
                        when (place) {
                            null -> TabScreen(model) { menu = it }
                            Place.Search -> SearchScreen(model) { menu = it }
                            Place.Stats -> StatsScreen(model)
                            Place.Settings -> SettingsScreen(model)
                            else -> PlaceScreen(model, place) { menu = it }
                        }
                    }
                }
                if (!typing) Column(Modifier.background(Look.bar).navigationBarsPadding()) {
                    model.song?.let { MiniPlayer(model, it) { openPlayer(Side.Cover) } }
                    if (!low && tabs) Row(
                        Modifier.fillMaxWidth().height(76.dp).padding(horizontal = 4.dp).selectableGroup()
                    ) { Tabs(places) { Modifier.weight(1f).fillMaxHeight() } }
                }
            }
        }
        menu?.let { song -> SongMenu(model, song) { menu = null } }
    }
}

@Composable
private fun SearchBar(model: PlayerModel, menu: () -> Unit) = Row(
    Modifier.fillMaxWidth().padding(16.dp, 8.dp).height(56.dp).clip(CircleShape).background(Look.raised)
        .clickable(role = Role.Button) { model.places.open(Place.Search) }.padding(horizontal = 6.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    IconButton(menu) { Icon(Icons.menu, "Menu") }
    Text("Search your music", Modifier.weight(1f).padding(start = 6.dp), Look.dim, fontSize = 17.sp)
    IconButton(model::sync) {
        val turn = if (!model.syncing) 0f else rememberInfiniteTransition("sync").animateFloat(
            0f, 360f, infiniteRepeatable(tween(1100, easing = LinearEasing)), "sync"
        ).value
        Icon(Icons.sync, "Sync", Modifier.graphicsLayer { rotationZ = turn }, Look.dim)
    }
}

/** Only the chosen tab has its name, so that five fit with room between them. */
@Composable
private fun Tabs(places: Places, room: () -> Modifier) {
    Tab.entries.forEach { tab ->
        val on = tab == places.tab
        val width by animateDpAsState(if (on) 66.dp else 40.dp, label = "width")
        val back by animateColorAsState(if (on) Look.accent.copy(alpha = 0.2f) else Color.Transparent, label = "back")
        Column(
            room().selectable(on, remember { MutableInteractionSource() }, null, role = Role.Tab) { places.open(tab) },
            Arrangement.Center, Alignment.CenterHorizontally,
        ) {
            Box(Modifier.size(width, 36.dp).clip(CircleShape).background(back), Alignment.Center) {
                Icon(
                    if (on) tab.chosen else tab.icon, if (on) null else tab.title, Modifier.size(26.dp),
                    if (on) Look.accent else Look.dim,
                )
            }
            AnimatedVisibility(on, enter = fadeIn() + expandVertically(), exit = fadeOut() + shrinkVertically()) {
                Text(
                    tab.title, Modifier.padding(top = 4.dp), Look.text, fontSize = 13.sp,
                    fontWeight = FontWeight.Medium, maxLines = 1,
                )
            }
        }
    }
}

@Composable
private fun MiniPlayer(model: PlayerModel, song: Song, open: () -> Unit) = Column(
    Modifier.padding(start = 8.dp, top = 8.dp, end = 8.dp).fillMaxWidth().clip(RoundedCornerShape(16.dp))
        .background(tint(song.file)).clickable(onClick = open)
) {
    Row(Modifier.padding(8.dp, 7.dp, 4.dp, 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Cover(song.file, Covers.SMALL, 10.dp, Modifier.size(44.dp))
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            Line(song.title, Look.text, FontWeight.Medium)
            Line(song.artist, Look.text.copy(alpha = 0.7f), size = 13)
        }
        PlayButton(model, 46, 22)
        IconButton({ model.next() }) { Icon(Icons.next, "Next", Modifier.size(22.dp)) }
    }
    val length = song.durationMs.toLong().coerceAtLeast(1)
    LinearProgressIndicator(
        { (model.position.toFloat() / length).coerceIn(0f, 1f) }, Modifier.fillMaxWidth().height(2.dp),
        color = Look.accent, trackColor = Color.Transparent, gapSize = 0.dp, drawStopIndicator = {},
    )
}

@Composable
fun PlayButton(model: PlayerModel, size: Int, icon: Int, plain: Boolean = true) = IconButton(
    { model.toggle() },
    Modifier.size(size.dp).background(if (plain) Color.Transparent else Look.text, CircleShape),
) {
    val color = if (plain) Look.text else Look.background
    if (model.waiting) {
        CircularProgressIndicator(Modifier.size(icon.dp), color, strokeWidth = 2.5.dp)
    } else {
        val going = model.playing
        Icon(if (going) Icons.pause else Icons.play, if (going) "Pause" else "Play", Modifier.size(icon.dp), color)
    }
}

@Composable
private fun Drawer(model: PlayerModel, close: () -> Unit, openQueue: () -> Unit) = ModalDrawerSheet(
    Modifier.widthIn(max = 320.dp), drawerContainerColor = Look.bar,
) {
    Row(Modifier.padding(24.dp, 28.dp, 24.dp, 24.dp), verticalAlignment = Alignment.CenterVertically) {
        Image(painterResource(R.drawable.icon_picture), null, Modifier.size(44.dp))
        Text("Catbox Player", Modifier.padding(start = 14.dp), fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
    }
    HorizontalDivider(Modifier.padding(horizontal = 24.dp), color = Look.line)
    Column(Modifier.padding(12.dp)) {
        val places = model.places
        @Composable
        fun entry(icon: ImageVector, text: String, on: Boolean = false, act: () -> Unit) = NavigationDrawerItem(
            { Text(text, fontSize = 16.sp) }, on, { close(); act() }, icon = { Icon(icon, null) },
            colors = NavigationDrawerItemDefaults.colors(
                selectedContainerColor = Look.accent.copy(alpha = 0.2f), unselectedContainerColor = Color.Transparent,
                selectedIconColor = Look.accent, unselectedIconColor = Look.dim,
                selectedTextColor = Look.text, unselectedTextColor = Look.text,
            ),
        )
        entry(Icons.album, "Library", on = true) {}
        entry(Icons.queue, "Playing queue") {
            if (model.song == null) model.message = "Nothing is playing" else openQueue()
        }
        entry(Icons.stats, "Listening stats") { places.open(Place.Stats) }
        entry(Icons.settings, "Settings") { places.open(Place.Settings) }
    }
}
