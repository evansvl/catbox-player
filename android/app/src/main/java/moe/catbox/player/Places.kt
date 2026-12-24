package moe.catbox.player

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.vector.ImageVector
import uniffi.catbox_mobile.Home
import uniffi.catbox_mobile.Song

enum class Tab(val title: String, val icon: ImageVector, val chosen: ImageVector) {
    Home("Home", Icons.home, Icons.homeFull),
    Albums("Albums", Icons.album, Icons.albumFull),
    Songs("Songs", Icons.note, Icons.noteFull),
    Playlists("Playlists", Icons.playlist, Icons.playlist),
    Artists("Artists", Icons.artist, Icons.artistFull),
}

/** Lists that make themselves. */
enum class Made(val title: String, val of: (Home) -> List<String>) {
    History("History", Home::history),
    MostPlayed("Most played", Home::mostPlayed),
    Recent("Recently added", Home::recent),
    Forgotten("Rediscover", Home::forgotten),
}

/** Something opened from a tab. */
sealed interface Place {
    data class Album(val name: String, val artist: String) : Place
    data class Artist(val name: String) : Place
    data class Playlist(val id: String) : Place
    data class Mix(val id: String) : Place
    data class List(val made: Made) : Place
    data object Liked : Place
    data object Search : Place
    data object Stats : Place
    data object Settings : Place
}

/** Where in the library the user is. */
class Places {
    var tab by mutableStateOf(Tab.Home)
        private set
    val opened = mutableStateListOf<Place>()

    fun open(place: Place) {
        if (opened.lastOrNull() != place) opened += place
    }

    fun back() {
        opened.removeAt(opened.lastIndex)
    }

    fun open(tab: Tab) {
        opened.clear()
        this.tab = tab
    }
}

fun Song.place() = Place.Album(album, mainArtist)
