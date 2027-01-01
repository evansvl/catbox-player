package moe.catbox.player

import android.app.PendingIntent
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.BitmapLoader
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.CacheBitmapLoader
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionResult
import androidx.compose.runtime.snapshotFlow
import com.google.common.util.concurrent.Futures
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.catbox_mobile.Leveling
import uniffi.catbox_mobile.SoundFilter
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.MoreExecutors
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import uniffi.catbox_mobile.Failure

/** Plays on when the app is not on screen, with controls in the notification. */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
    private lateinit var session: MediaSession
    private val background = MoreExecutors.listeningDecorator(Executors.newSingleThreadExecutor())
    private val listening = Listening()
    private val queue by lazy { SavedQueue(this) }
    private val clock = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var mixer: Mixer
    private val measuring = Executors.newSingleThreadExecutor()
    private val measured = MutableStateFlow(0)
    private var measuresNow = false
    /** Tracks that Android could not measure, not to be tried again. */
    private val unreadable = mutableSetOf<String>()

    override fun onCreate() {
        super.onCreate()
        val app = application as App
        val sources = DataSource.Factory { CoreSource { app.core } }
        val music = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()
        val filter = SoundFilter()
        val factory = DefaultMediaSourceFactory(sources)
        val player = ExoPlayer.Builder(this, renderers(this, filter))
            .setMediaSourceFactory(factory)
            .setAudioAttributes(music, true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()
        player.setShuffleOrder(Mixed(emptyList()))
        mixer = Mixer(this, player, filter, factory, music, scope)
        scope.launch {
            snapshotFlow { if (app.settings.equalizer) app.settings.bands else emptyList() }.collect(mixer::setBands)
        }
        scope.launch {
            // Also when it became known how loud a track is.
            val wanted = snapshotFlow { app.settings.leveling to app.settings.preamp }
            combine(wanted, measured, app.sync.changed) { how, _, _ -> how }.collectLatest { (mode, preamp) ->
                mixer.set(if (mode == Leveling.OFF) null else withContext(Dispatchers.IO) {
                    runCatching { app.core.levels(mode, preamp) }.getOrNull()
                })
            }
        }
        scope.launch {
            app.sleep.follow({ player.pauseAtEndOfMediaItems = it }, mixer::setSleepy, player::pause)
        }
        player.addListener(object : Player.Listener {
            override fun onShuffleModeEnabledChanged(on: Boolean) {
                val count = player.mediaItemCount
                if (on && count > 0) player.setShuffleOrder(Mixed.startingWith(player.currentMediaItemIndex, count))
            }

            override fun onIsPlayingChanged(isPlaying: Boolean) = listening.playing(isPlaying)

            // Not for each time it stops playing, as it also does to load.
            override fun onPlayWhenReadyChanged(ready: Boolean, reason: Int) {
                if (!ready) app.sync.soon(PAUSE_SYNC_MS)
                if (reason == Player.PLAY_WHEN_READY_CHANGE_REASON_END_OF_MEDIA_ITEM) app.sleep.value = null
            }

            override fun onPlaybackStateChanged(state: Int) {
                if (state == Player.STATE_ENDED) app.sync.soon(PAUSE_SYNC_MS)
            }

            override fun onMediaItemTransition(item: MediaItem?, reason: Int) =
                listening.track(item?.mediaId, item?.mediaMetadata?.durationMs ?: 0)

            override fun onPlayerError(error: PlaybackException) {
                if (!unplayable(error)) return
                // Time to read what is wrong, and then the next one.
                clock.postDelayed({
                    if (player.playerError === error && player.hasNextMediaItem()) {
                        player.seekToNextMediaItem()
                        player.prepare()
                    }
                }, SKIP_AFTER_MS)
            }

            override fun onEvents(all: Player, events: Player.Events) {
                queue.save(player)
                // Nothing is downloaded before it is asked to play.
                if (player.playWhenReady && events.containsAny(
                        Player.EVENT_PLAY_WHEN_READY_CHANGED,
                        Player.EVENT_MEDIA_ITEM_TRANSITION,
                        Player.EVENT_TIMELINE_CHANGED,
                        Player.EVENT_SHUFFLE_MODE_ENABLED_CHANGED,
                    )
                ) prepareNext(player)
            }
        })
        clock.postDelayed(object : Runnable {
            override fun run() {
                if (player.isPlaying) {
                    queue.save(player)
                    listening.keep()
                    measure(player)
                }
                clock.postDelayed(this, SAVE_EVERY_MS)
            }
        }, SAVE_EVERY_MS)
        val saved = background.submit(Callable { queue.load(app.core.songs()) { playable(item(it)) } })
        saved.addListener({
            // Unless something was chosen in the meantime.
            if (player.mediaItemCount == 0) runCatching { saved.get() }.getOrNull()?.putInto(player)
        }, mainExecutor)
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        session = MediaSession.Builder(this, player)
            .setSessionActivity(open)
            .setBitmapLoader(CacheBitmapLoader(CoverLoader(app)))
            .setCallback(Callback(saved))
            .build()
    }

    override fun onGetSession(controller: MediaSession.ControllerInfo) = session

    override fun onDestroy() {
        clock.removeCallbacksAndMessages(null)
        scope.cancel()
        mixer.release()
        queue.save(session.player)
        listening.track(null, 0)
        session.player.release()
        session.release()
        background.shutdown()
        measuring.shutdown()
        super.onDestroy()
    }

    private fun prepareNext(player: Player) {
        val current = player.currentMediaItem?.mediaId ?: return
        val next = player.nextMediaItemIndex.takeIf { it != C.INDEX_UNSET }
            ?.let { player.getMediaItemAt(it).mediaId }
        background.execute {
            try {
                val core = (application as App).core
                next?.let(core::prefetch)
                core.trimCache((application as App).settings.cacheLimit.toULong(), listOfNotNull(current, next))
            } catch (_: Failure) {
                // It is tried again when the track is played.
            }
        }
    }

    /** Finds out how loud this track and the next are, if they have been downloaded. */
    private fun measure(player: Player) {
        if ((application as App).settings.leveling == Leveling.OFF || measuresNow) return
        val places = listOf(player.currentMediaItemIndex, player.nextMediaItemIndex)
        val files = places.filter { it in 0 until player.mediaItemCount }.map { player.getMediaItemAt(it).mediaId } - unreadable
        if (files.isEmpty()) return
        measuresNow = true
        measuring.execute {
            android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_BACKGROUND)
            val results = files.associateWith { file -> runCatching { moe.catbox.player.measure(file) } }
            clock.post {
                measuresNow = false
                // Those play as loud as most do.
                unreadable += results.filterValues { it.isFailure }.keys
                if (results.values.any { it.getOrDefault(false) }) measured.value++
            }
        }
    }

    /** How much of each track was heard, for the statistics. */
    private inner class Listening {
        // The service has no application yet when this is made.
        private val app get() = application as App
        private var file: String? = null
        private var length = 0L
        private var since: Long? = null
        private var unwritten = 0L
        private var heard = 0L
        private var counted = false

        fun playing(now: Boolean) {
            stopClock()
            if (now) since = SystemClock.elapsedRealtime() else write()
        }

        /** Call now and then, so that not much is lost if the phone goes off. */
        fun keep() {
            if (since == null) return
            stopClock()
            since = SystemClock.elapsedRealtime()
            if (unwritten >= WRITE_AFTER_MS) write()
        }

        fun track(next: String?, duration: Long) {
            val runs = since != null
            stopClock()
            write()
            file = next
            length = duration
            heard = 0
            counted = false
            if (runs) since = SystemClock.elapsedRealtime()
            app.sync.soon()
        }

        private fun stopClock() {
            since?.let {
                val time = SystemClock.elapsedRealtime() - it
                unwritten += time
                heard += time
            }
            since = null
        }

        private fun write() {
            val file = file ?: return
            // Half of a track is a play, or four minutes, as on the desktop.
            val enough = !counted && length > 0 && heard >= minOf(length / 2, 4 * 60_000L)
            // Skipping through tracks leaves no trace.
            if (heard < 5_000 || (unwritten < 1_000 && !enough)) return
            // Whole seconds are written; the rest waits for the next time.
            val time = unwritten / 1000 * 1000
            unwritten -= time
            counted = counted || enough
            background.execute {
                try {
                    (application as App).core.addListening(file, time.toULong(), enough)
                } catch (_: Failure) {
                    // Statistics are not worth a word.
                }
            }
        }
    }

    /** In the order that plays, shuffled or not. */
    private fun playNext(player: ExoPlayer, item: MediaItem) {
        val current = player.currentMediaItemIndex
        val next = if (player.mediaItemCount == 0) 0 else current + 1
        player.addMediaItem(next, item)
        val order = Mixed.of(player) - next
        val at = order.indexOf(current) + 1
        player.setShuffleOrder(Mixed(order.take(at) + next + order.drop(at)))
    }

    /** Has one place play right after another, shuffled or not. */
    private fun move(player: ExoPlayer, place: Int, after: Int) {
        val count = player.mediaItemCount
        if (place !in 0 until count || after !in 0 until count || place == after) return
        if (!player.shuffleModeEnabled) return player.moveMediaItem(place, if (place < after) after else after + 1)
        val order = Mixed.of(player) - place
        val at = order.indexOf(after) + 1
        player.setShuffleOrder(Mixed(order.take(at) + place + order.drop(at)))
    }

    private inner class Callback(private val saved: ListenableFuture<SavedQueue.Content?>) : MediaSession.Callback {
        override fun onConnect(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): MediaSession.ConnectionResult {
            val answer = MediaSession.ConnectionResult.AcceptedResultBuilder(session)
            if (controller.packageName == packageName) answer.setAvailableSessionCommands(
                MediaSession.ConnectionResult.DEFAULT_SESSION_COMMANDS.buildUpon().add(PLAY_NEXT).add(MOVE).build()
            )
            return answer.build()
        }

        override fun onCustomCommand(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            command: SessionCommand,
            arguments: Bundle,
        ): ListenableFuture<SessionResult> {
            if (command == MOVE) {
                move(session.player as ExoPlayer, arguments.getInt("place"), arguments.getInt("after"))
                return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
            }
            if (command != PLAY_NEXT) return super.onCustomCommand(session, controller, command, arguments)
            playNext(session.player as ExoPlayer, playable(MediaItem.fromBundle(arguments)))
            return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
        }

        override fun onAddMediaItems(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            items: MutableList<MediaItem>,
        ): ListenableFuture<MutableList<MediaItem>> =
            Futures.immediateFuture(items.mapTo(mutableListOf(), ::playable))

        /** Play was pressed outside the app before the queue was there. */
        override fun onPlaybackResumption(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            isForPlayback: Boolean,
        ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> = Futures.transform(saved, {
            val content = it ?: throw UnsupportedOperationException("nothing was playing")
            MediaSession.MediaItemsWithStartPosition(content.items, content.index, content.position)
        }, MoreExecutors.directExecutor())
    }

    private class CoverLoader(private val app: App) : BitmapLoader {
        private val threads = MoreExecutors.listeningDecorator(Executors.newSingleThreadExecutor())

        override fun supportsMimeType(mimeType: String) = false

        override fun decodeBitmap(data: ByteArray): ListenableFuture<Bitmap> =
            Futures.immediateFailedFuture(UnsupportedOperationException())

        override fun loadBitmap(uri: Uri): ListenableFuture<Bitmap> = threads.submit<Bitmap> {
            app.covers.load(uri.lastPathSegment!!, 512) ?: error("no cover")
        }
    }

    companion object {
        private const val SAVE_EVERY_MS = 10_000L
        private const val SKIP_AFTER_MS = 2_000L
        private const val WRITE_AFTER_MS = 30_000L
        private const val PAUSE_SYNC_MS = 15_000L

        /** Puts the track that comes with it after the current one. */
        val PLAY_NEXT = SessionCommand("play next", Bundle.EMPTY)

        /** Has the item at `place` play right after the one at `after`. */
        val MOVE = SessionCommand("move", Bundle.EMPTY)

        /** The track is there, but Android does not know its format. */
        fun unplayable(error: PlaybackException) =
            error.errorCode in PlaybackException.ERROR_CODE_PARSING_CONTAINER_MALFORMED..<5000

        /** The app only sends ids; where the sound is comes from here. */
        private fun playable(item: MediaItem): MediaItem =
            item.buildUpon().setUri("catbox://track/${item.mediaId}").build()

        fun item(song: uniffi.catbox_mobile.Song): MediaItem = MediaItem.Builder()
            .setMediaId(song.file)
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle(song.title)
                    .setArtist(song.artist)
                    .setAlbumTitle(song.album)
                    .setDurationMs(song.durationMs.toLong())
                    .setArtworkUri(Uri.parse("catbox://cover/${song.file}"))
                    .build()
            )
            .build()
    }
}
