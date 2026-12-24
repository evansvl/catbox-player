package moe.catbox.player

import android.app.PendingIntent
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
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
import com.google.common.util.concurrent.Futures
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

    override fun onCreate() {
        super.onCreate()
        val app = application as App
        val sources = DataSource.Factory { CoreSource { app.core } }
        val music = AudioAttributes.Builder()
            .setUsage(C.USAGE_MEDIA)
            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
            .build()
        val player = ExoPlayer.Builder(this)
            .setMediaSourceFactory(DefaultMediaSourceFactory(sources))
            .setAudioAttributes(music, true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()
        player.addListener(object : Player.Listener {
            override fun onIsPlayingChanged(isPlaying: Boolean) = listening.playing(isPlaying)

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
                if (player.isPlaying) queue.save(player)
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
        queue.save(session.player)
        listening.track(null, 0)
        session.player.release()
        session.release()
        background.shutdown()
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

    /** How much of each track was heard, for the statistics. */
    private inner class Listening {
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

        fun track(next: String?, duration: Long) {
            val runs = since != null
            stopClock()
            write()
            file = next
            length = duration
            heard = 0
            counted = false
            if (runs) since = SystemClock.elapsedRealtime()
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
            val time = unwritten
            if (time < 1000) return
            unwritten = 0
            // Half of a track is a play, or four minutes, as on the desktop.
            val enough = !counted && heard >= minOf(length / 2, 4 * 60_000L)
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

    private class Callback(private val saved: ListenableFuture<SavedQueue.Content?>) : MediaSession.Callback {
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
