package moe.catbox.player

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.Color
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Covers in memory; the core has them on disk. */
class Covers(private val app: App) {
    private val memory = object : LruCache<String, Bitmap>(48 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount
    }
    // A few at a time, or a quick scroll would leave no network for the music.
    private val loading = Dispatchers.IO.limitedParallelism(3)

    private val tints = java.util.concurrent.ConcurrentHashMap<String, Color>()

    fun readyTint(file: String?): Color = file?.let(tints::get) ?: Look.raised

    /** A dark color that goes with the cover. */
    suspend fun tint(file: String): Color = tints[file] ?: withContext(Dispatchers.Default) {
        val cover = get(file, SMALL) ?: return@withContext Look.raised
        val hsv = FloatArray(3)
        val pixels = IntArray(64)
        Bitmap.createScaledBitmap(cover, 8, 8, true).getPixels(pixels, 0, 8, 0, 0, 8, 8)
        // The liveliest one stands for the whole.
        val best = pixels.maxBy {
            android.graphics.Color.colorToHSV(it, hsv)
            hsv[1] * hsv[2]
        }
        android.graphics.Color.colorToHSV(best, hsv)
        Color.hsv(hsv[0], hsv[1].coerceAtMost(0.65f), 0.36f).also { tints[file] = it }
    }

    fun ready(file: String, size: Int): Bitmap? = memory.get("$size $file")

    suspend fun get(file: String, size: Int): Bitmap? =
        ready(file, size) ?: withContext(loading) { runCatching { load(file, size) }.getOrNull() }

    /** Waits for the network if needed. */
    fun load(file: String, size: Int): Bitmap? {
        val path = app.core.cover(file) ?: return null
        val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, options)
        options.inJustDecodeBounds = false
        options.inSampleSize = 1
        while (minOf(options.outWidth, options.outHeight) / (options.inSampleSize * 2) >= size) {
            options.inSampleSize *= 2
        }
        return BitmapFactory.decodeFile(path, options)?.also { memory.put("$size $file", it) }
    }

    companion object {
        // How wide covers are asked for, in pixels.
        const val SMALL = 150
        const val TILE = 400
        const val WHOLE = 1000
    }
}
