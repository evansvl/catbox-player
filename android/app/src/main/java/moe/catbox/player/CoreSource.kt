package moe.catbox.player

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSpec
import java.io.IOException
import java.io.InterruptedIOException
import java.util.concurrent.Callable
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import uniffi.catbox_mobile.Core
import uniffi.catbox_mobile.Sound

/** Lets the player read tracks from the core, which downloads and caches them. */
@OptIn(UnstableApi::class)
class CoreSource(private val core: () -> Core) : BaseDataSource(true) {
    private var uri: Uri? = null
    private var sound: Sound? = null
    private var position = 0L
    private var remaining = 0L
    private var part = ByteArray(0)
    private var used = 0
    // The player interrupts its thread to stop a read, but the core cannot
    // notice that, so it waits for data on another one.
    private var waiter = Executors.newSingleThreadExecutor()

    override fun open(spec: DataSpec): Long {
        uri = spec.uri
        transferInitializing(spec)
        val file = spec.uri.lastPathSegment ?: throw IOException("no track in ${spec.uri}")
        val opened = wait { core().play(file) }
        sound = opened
        position = spec.position
        val left = opened.length().toLong() - position
        if (left < 0) throw IOException("past the end of the track")
        remaining = if (spec.length == C.LENGTH_UNSET.toLong()) left else minOf(left, spec.length)
        transferStarted(spec)
        return remaining
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (remaining == 0L) return C.RESULT_END_OF_INPUT
        if (used == part.size) {
            val sound = sound ?: throw IOException("closed")
            val size = minOf(remaining, PART).toUInt()
            part = wait { sound.read(position.toULong(), size) }
            used = 0
            if (part.isEmpty()) throw IOException("the track ended too early")
        }
        val n = minOf(length, part.size - used, remaining.coerceAtMost(PART).toInt())
        part.copyInto(buffer, offset, used, used + n)
        used += n
        position += n
        remaining -= n
        bytesTransferred(n)
        return n
    }

    override fun getUri() = uri

    override fun close() {
        waiter.shutdown()
        waiter = Executors.newSingleThreadExecutor()
        part = ByteArray(0)
        used = 0
        sound?.let {
            sound = null
            it.cancel()
            it.close()
            transferEnded()
        }
        uri = null
    }

    private fun <T> wait(work: () -> T): T = try {
        waiter.submit(Callable(work)).get()
    } catch (e: ExecutionException) {
        throw IOException(e.cause?.message, e.cause)
    } catch (_: InterruptedException) {
        sound?.cancel()
        throw InterruptedIOException()
    }

    private companion object {
        const val PART = 64L * 1024
    }
}
