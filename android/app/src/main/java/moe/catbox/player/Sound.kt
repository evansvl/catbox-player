package moe.catbox.player

import android.content.Context
import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.source.MediaSource
import java.io.IOException
import java.nio.ByteBuffer
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.catbox_mobile.Levels
import uniffi.catbox_mobile.LoudnessMeter
import uniffi.catbox_mobile.SoundFilter

/** Sends the sound of a player through the core. */
@OptIn(UnstableApi::class)
private class Processor(private val filter: SoundFilter) : BaseAudioProcessor() {
    override fun onConfigure(format: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat =
        if (format.encoding == C.ENCODING_PCM_16BIT && format.channelCount <= 2) format
        // Left as it is.
        else AudioProcessor.AudioFormat.NOT_SET

    @Deprecated("The newer one has nothing of use here")
    override fun onFlush() {
        if (inputAudioFormat.channelCount > 0) {
            filter.start(inputAudioFormat.sampleRate.toUInt(), inputAudioFormat.channelCount.toUInt())
        }
    }

    override fun queueInput(input: ByteBuffer) {
        if (!input.hasRemaining()) return
        val sound = ByteArray(input.remaining()).also(input::get)
        replaceOutputBuffer(sound.size).put(filter.process(sound)).flip()
    }
}

/** What makes players whose sound goes through a filter. */
@OptIn(UnstableApi::class)
fun renderers(context: Context, filter: SoundFilter) = object : DefaultRenderersFactory(context) {
    override fun buildAudioSink(context: Context, floats: Boolean, speeds: Boolean): AudioSink =
        DefaultAudioSink.Builder(context).setEnableFloatOutput(false)
            .setEnableAudioOutputPlaybackParameters(speeds)
            .setAudioProcessors(arrayOf(Processor(filter))).build()
}

/**
 * Sets how loud the player is, which depends on the track, on the sleep timer
 * and on the track before, if that fades into this one.
 */
@OptIn(UnstableApi::class)
class Mixer(
    private val context: Context, private val player: ExoPlayer, private val filter: SoundFilter,
    private val sources: MediaSource.Factory, private val music: AudioAttributes, private val scope: CoroutineScope,
) {
    private val settings = App.instance.settings
    private var levels: Levels? = null
    /** Of the sleep timer. */
    private var sleepy = 1f
    /** How much of the next track has come in. */
    private var come = 1f
    private val tailFilter = SoundFilter()
    private var bands = emptyList<Float>()
    /** Plays the end of the last track below the start of the next. */
    private var tail: ExoPlayer? = null
    private var tailLevel = 1f
    private var fading: Job? = null
    private var moving = false

    init {
        player.addListener(object : Player.Listener {
            override fun onMediaItemTransition(item: MediaItem?, reason: Int) = show()

            // The end of the last track stops when this one does, also for a call.
            override fun onEvents(player: Player, events: Player.Events) {
                if (fading == null) return
                val on = player.playWhenReady && player.playbackSuppressionReason == Player.PLAYBACK_SUPPRESSION_REASON_NONE
                if (on) tail?.play() else tail?.pause()
            }

            override fun onPositionDiscontinuity(
                from: Player.PositionInfo, to: Player.PositionInfo, reason: Int,
            ) {
                // The user went somewhere else, or it is the next track already.
                if (reason in ELSEWHERE && !moving) endFade()
            }
        })
        scope.launch {
            while (true) {
                delay(100)
                if (settings.crossfade > 0 && player.isPlaying) follow()
            }
        }
    }

    fun set(levels: Levels?) {
        this.levels = levels
        show()
    }

    fun setBands(gains: List<Float>) {
        bands = gains
        filter.setBands(gains)
        tailFilter.setBands(gains)
    }

    fun setSleepy(volume: Float) {
        sleepy = volume
        show()
    }

    private fun levelOf(item: MediaItem?) = item?.let { levels?.of(it.mediaId) } ?: 1f

    private fun show() {
        val level = levelOf(player.currentMediaItem)
        // A player cannot be louder than its sound, so the filter does that.
        filter.setBoost(level.coerceAtLeast(1f))
        player.volume = level.coerceAtMost(1f) * sleepy * come
    }

    /** Has the end of a track overlap with the next, if it is time. */
    private fun follow() {
        if (fading != null || player.pauseAtEndOfMediaItems || player.repeatMode == Player.REPEAT_MODE_ONE) return
        val next = player.nextMediaItemIndex
        val length = player.duration
        val fade = settings.crossfade * 1000L
        if (next == C.INDEX_UNSET || length == C.TIME_UNSET || length < 3 * fade) return
        val item = player.currentMediaItem ?: return
        val left = length - player.currentPosition
        if (left > fade + PREPARE_MS) return dropTail()
        if (follows(item, player.getMediaItemAt(next))) return dropTail()
        val ready = tail ?: ExoPlayer.Builder(context, renderers(context, tailFilter)).setMediaSourceFactory(sources)
            .setAudioAttributes(music, false).build().also {
                tail = it
                tailLevel = levelOf(item)
                tailFilter.setBoost(tailLevel.coerceAtLeast(1f))
                it.volume = tailLevel.coerceAtMost(1f) * sleepy
                it.setMediaItem(item, length - fade)
                it.prepare()
            }
        if (left > fade || ready.playbackState != Player.STATE_READY) return
        fading = scope.launch {
            try {
                ready.seekTo(player.currentPosition)
                ready.play()
                // Until it is heard, or there would be a hole.
                val waited = System.nanoTime()
                while (!ready.isPlaying && System.nanoTime() - waited < 1_000_000_000) delay(10)
                // It was paused or changed meanwhile.
                if (!player.isPlaying || !ready.isPlaying || player.nextMediaItemIndex != next ||
                    player.currentMediaItem?.mediaId != item.mediaId
                ) return@launch
                come = 0f
                moving = true
                player.seekToNextMediaItem()
                moving = false
                show()
                var done = 0L
                var last = System.nanoTime()
                while (done < fade) {
                    delay(30)
                    val now = System.nanoTime()
                    // Time stands still while the next track is loading or paused.
                    if (player.isPlaying) done += (now - last) / 1_000_000
                    last = now
                    val part = (done.toFloat() / fade).coerceIn(0f, 1f)
                    come = kotlin.math.sin(part * Math.PI.toFloat() / 2)
                    ready.volume = tailLevel.coerceAtMost(1f) * sleepy * kotlin.math.cos(part * Math.PI.toFloat() / 2)
                    show()
                }
            } finally {
                moving = false
                come = 1f
                fading = null
                dropTail()
                show()
            }
        }
    }

    /** Tracks of an album that come one after another are not mixed. */
    private fun follows(one: MediaItem, other: MediaItem): Boolean {
        val (a, b) = one.mediaMetadata to other.mediaMetadata
        return !player.shuffleModeEnabled && !a.albumTitle.isNullOrEmpty() && "${a.albumTitle}" == "${b.albumTitle}"
    }

    private fun endFade() {
        fading?.cancel()
        if (fading == null) dropTail()
    }

    private fun dropTail() {
        tail?.release()
        tail = null
    }

    fun release() {
        fading?.cancel()
        dropTail()
    }

    private companion object {
        /** How long before the fade its player is made. */
        const val PREPARE_MS = 4_000L
        val ELSEWHERE = setOf(
            Player.DISCONTINUITY_REASON_SEEK, Player.DISCONTINUITY_REASON_REMOVE, Player.DISCONTINUITY_REASON_AUTO_TRANSITION,
        )
    }
}

/**
 * Has the core listen to a track on this phone, to know how loud it is, unless
 * that is known or the track is not here yet. Takes a few seconds. Returns
 * whether something was found out.
 */
fun measure(file: String): Boolean {
    val core = App.instance.core
    val path = core.unmeasured(file) ?: return false
    val source = MediaExtractor()
    var codec: MediaCodec? = null
    try {
        source.setDataSource(path)
        val track = (0 until source.trackCount).first {
            source.getTrackFormat(it).getString(MediaFormat.KEY_MIME)!!.startsWith("audio/")
        }
        source.selectTrack(track)
        val format = source.getTrackFormat(track)
        codec = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)!!)
        codec.configure(format, null, null, 0)
        codec.start()
        var meter: LoudnessMeter? = null
        val about = MediaCodec.BufferInfo()
        var fed = false
        while (about.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM == 0) {
            if (!fed) codec.dequeueInputBuffer(10_000).takeIf { it >= 0 }?.let { place ->
                val size = source.readSampleData(codec.getInputBuffer(place)!!, 0)
                fed = size < 0
                codec.queueInputBuffer(
                    place, 0, size.coerceAtLeast(0), source.sampleTime.coerceAtLeast(0),
                    if (fed) MediaCodec.BUFFER_FLAG_END_OF_STREAM else 0,
                )
                source.advance()
            }
            val place = codec.dequeueOutputBuffer(about, 10_000)
            if (place < 0) continue
            if (about.size > 0) {
                val made = codec.outputFormat
                // Samples of another kind would be noise to the meter.
                if (made.containsKey(MediaFormat.KEY_PCM_ENCODING) &&
                    made.getInteger(MediaFormat.KEY_PCM_ENCODING) != AudioFormat.ENCODING_PCM_16BIT
                ) throw IOException("samples of an unknown kind")
                val heard = meter ?: LoudnessMeter(
                    made.getInteger(MediaFormat.KEY_SAMPLE_RATE).toUInt(), made.getInteger(MediaFormat.KEY_CHANNEL_COUNT).toUInt(),
                ).also { meter = it }
                val sound = ByteArray(about.size)
                codec.getOutputBuffer(place)!!.apply { position(about.offset) }.get(sound)
                heard.add(sound)
            }
            codec.releaseOutputBuffer(place, false)
        }
        core.setMeasured(file, meter ?: throw IOException("there is no sound"))
        return true
    } finally {
        codec?.release()
        source.release()
    }
}
