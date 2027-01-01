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

    fun readyTint(file: String?): Color? = file?.let(tints::get)

    /** A dark color that goes with the cover. */
    suspend fun tint(file: String): Color? = tints[file] ?: withContext(Dispatchers.Default) {
        val (hue, strong, _) = liveliest(file) ?: return@withContext null
        Color.hsv(hue, strong.coerceAtMost(0.65f), 0.36f).also { tints[file] = it }
    }

    /** The color of a cover that stands out, if it has one. */
    suspend fun vivid(file: String, onLight: Boolean): Color? = withContext(Dispatchers.Default) {
        val (hue, strong, bright) = liveliest(file) ?: return@withContext null
        if (strong < 0.25f || bright < 0.2f) return@withContext null
        if (onLight) Color.hsv(hue, strong.coerceAtLeast(0.6f), 0.55f) else Color.hsv(hue, strong.coerceIn(0.4f, 0.7f), 0.95f)
    }

    /** Hue, strength and brightness of the color that stands for the whole. */
    private suspend fun liveliest(file: String): FloatArray? {
        val cover = get(file, SMALL) ?: return null
        val hsv = FloatArray(3)
        val pixels = IntArray(64)
        Bitmap.createScaledBitmap(cover, 8, 8, true).getPixels(pixels, 0, 8, 0, 0, 8, 8)
        val best = pixels.maxBy {
            android.graphics.Color.colorToHSV(it, hsv)
            hsv[1] * hsv[2]
        }
        android.graphics.Color.colorToHSV(best, hsv)
        return hsv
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
