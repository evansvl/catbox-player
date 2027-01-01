package moe.catbox.player

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty
import uniffi.catbox_mobile.Leveling

enum class By(val title: String) { Artist("Artist"), Name("Name"), Added("Added"), Tracks("Tracks") }

/** How a tab orders and shows what it has. */
data class Shown(val by: By, val turned: Boolean = false, val grid: Boolean = true)

/** What the user chose on this phone. Screens follow changes at once. */
class Settings(context: Context) {
    private val kept = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    /** Ask the lyrics database without being told to, as the desktop has it: off at first. */
    var autoLyrics by keep("auto_lyrics", false, String::toBoolean)
    /** For importing: as `socks5://name:password@address:port`, [Fetch.FREE], or empty. */
    var proxy by keep("proxy", "") { it }
    var updates by keep("updates", true, String::toBoolean)
    var cacheLimit by keep("cache_limit", 2_500_000_000, String::toLong)
    /** Keep all music on this phone. */
    var offline by keep("offline", false, String::toBoolean)
    /** Playlists to keep on it, by id, if not all music is. */
    var keptLists by keepWords("kept_lists")
    /** Get it over mobile data too. */
    var offlineMobile by keep("offline_mobile", false, String::toBoolean)
    var leveling by keep("leveling", Leveling.OFF, Leveling::valueOf)
    /** In dB, for every song. */
    var preamp by keep("preamp", 0f, String::toFloat)
    /** In seconds. */
    var crossfade by keep("crossfade", 0, String::toInt)
    var equalizer by keep("equalizer", false, String::toBoolean)
    var bands by keep("bands", List(10) { 0f }, { it.joinToString(" ") }) { text -> text.split(' ').map(String::toFloat) }
    /** Shared playlists whose public pages have to be brought up to date. */
    var stalePages by keepWords("stale_pages")
    var songs by keepShown("songs", Shown(By.Artist))
    var albums by keepShown("albums", Shown(By.Artist))
    var artists by keepShown("artists", Shown(By.Name, grid = false))
    var playlists by keepShown("playlists", Shown(By.Name))

    private fun keepWords(name: String) = keep(name, emptySet<String>(), { it.joinToString(" ") }) { text ->
        text.split(' ').filter { it != "" }.toSet()
    }

    private fun keepShown(name: String, start: Shown) =
        keep(name, start, { "${it.by} ${it.turned} ${it.grid}" }) { text ->
            val (by, turned, grid) = text.split(' ')
            Shown(By.valueOf(by), turned.toBoolean(), grid.toBoolean())
        }

    private fun <T> keep(name: String, start: T, read: (String) -> T) = keep(name, start, { "$it" }, read)

    private fun <T> keep(name: String, start: T, write: (T) -> String, read: (String) -> T) =
        object : ReadWriteProperty<Any?, T> {
            // Something unreadable counts as never set.
            private var state by mutableStateOf(
                kept.getString(name, null)?.let { runCatching { read(it) }.getOrNull() } ?: start
            )

            override fun getValue(thisRef: Any?, property: KProperty<*>) = state

            override fun setValue(thisRef: Any?, property: KProperty<*>, value: T) {
                state = value
                kept.edit { putString(name, write(value)) }
            }
        }
}
