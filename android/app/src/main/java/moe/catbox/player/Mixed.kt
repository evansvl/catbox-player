package moe.catbox.player

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.source.ShuffleOrder
import androidx.media3.exoplayer.source.ShuffleOrder.DefaultShuffleOrder

/**
 * How a shuffled queue plays, as places in the queue. It is as on the desktop:
 * the track it starts with is the first, and what is added later comes last.
 * The player's own order puts both at random places.
 */
@OptIn(UnstableApi::class)
class Mixed(private val order: List<Int>) : ShuffleOrder by DefaultShuffleOrder(order.toIntArray(), 0) {
    override fun cloneAndSet(count: Int, start: Int): ShuffleOrder = startingWith(start, count)

    override fun cloneAndInsert(at: Int, count: Int): ShuffleOrder =
        Mixed(order.map { if (it < at) it else it + count } + (at until at + count))

    override fun cloneAndRemove(from: Int, to: Int): ShuffleOrder =
        Mixed(order.filter { it !in from until to }.map { if (it < to) it else it - (to - from) })

    override fun cloneAndClear(): ShuffleOrder = Mixed(emptyList())

    companion object {
        fun startingWith(start: Int, count: Int): Mixed {
            val (first, rest) = (0 until count).partition { it == start }
            return Mixed(first + rest.shuffled())
        }

        /** The order of what a player has. */
        fun of(player: Player): List<Int> {
            val timeline = player.currentTimeline
            return generateSequence(timeline.getFirstWindowIndex(true).takeIf { it != C.INDEX_UNSET }) { place ->
                timeline.getNextWindowIndex(place, Player.REPEAT_MODE_OFF, true).takeIf { it != C.INDEX_UNSET }
            }.toList()
        }
    }
}
