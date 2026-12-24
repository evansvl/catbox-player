package moe.catbox.player

import android.content.Context
import androidx.annotation.OptIn
import androidx.core.content.edit
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.ShuffleOrder.DefaultShuffleOrder
import uniffi.catbox_mobile.Song

/** What was playing and what comes after, for when the app starts again. */
@OptIn(UnstableApi::class)
class SavedQueue(context: Context) {
    class Content(
        val items: List<MediaItem>,
        val index: Int,
        val position: Long,
        val repeat: Int,
        val shuffle: Boolean,
        /** Places in the order they play when shuffled. */
        private val order: List<Int>,
    ) {
        fun putInto(player: ExoPlayer) {
            player.repeatMode = repeat
            player.shuffleModeEnabled = shuffle
            player.setMediaItems(items, index, position)
            if (order.size == items.size) player.setShuffleOrder(DefaultShuffleOrder(order.toIntArray(), 0))
        }
    }

    private val kept = context.getSharedPreferences("queue", Context.MODE_PRIVATE)

    fun exists() = kept.contains(FILES)

    fun save(player: Player) {
        val timeline = player.currentTimeline
        if (timeline.isEmpty) return
        val files = List(player.mediaItemCount) { player.getMediaItemAt(it).mediaId }
        val order = mutableListOf<Int>()
        if (player.shuffleModeEnabled) {
            var place = timeline.getFirstWindowIndex(true)
            while (place != C.INDEX_UNSET) {
                order += place
                place = timeline.getNextWindowIndex(place, Player.REPEAT_MODE_OFF, true)
            }
        }
        kept.edit {
            putString(FILES, files.joinToString(" "))
            putString(ORDER, order.joinToString(" "))
            putInt(INDEX, player.currentMediaItemIndex)
            putLong(POSITION, player.currentPosition)
            putInt(REPEAT, player.repeatMode)
            putBoolean(SHUFFLE, player.shuffleModeEnabled)
        }
    }

    /** Without the tracks that were removed from the library since. */
    fun load(library: List<Song>, item: (Song) -> MediaItem): Content? {
        val songs = library.associateBy { it.file }
        val files = kept.getString(FILES, null)?.split(' ') ?: return null
        val left = files.indices.filter { files[it] in songs }
        if (left.isEmpty()) return null
        val index = kept.getInt(INDEX, 0)
        val places = left.withIndex().associate { (new, old) -> old to new }
        return Content(
            items = left.map { item(songs.getValue(files[it])) },
            // If this track is gone, the one after it is next.
            index = left.indexOfFirst { it >= index }.coerceAtLeast(0),
            position = if (index in places) kept.getLong(POSITION, 0) else 0,
            repeat = kept.getInt(REPEAT, Player.REPEAT_MODE_OFF),
            shuffle = kept.getBoolean(SHUFFLE, false),
            order = kept.getString(ORDER, "")!!.split(' ').mapNotNull { places[it.toIntOrNull()] },
        )
    }

    private companion object {
        const val FILES = "files"
        const val ORDER = "order"
        const val INDEX = "index"
        const val POSITION = "position"
        const val REPEAT = "repeat"
        const val SHUFFLE = "shuffle"
    }
}
