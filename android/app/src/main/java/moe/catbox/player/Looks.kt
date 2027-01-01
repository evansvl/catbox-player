package moe.catbox.player

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import android.net.Uri
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import java.io.File
import java.io.IOException
import java.io.InputStream
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.sin
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.catbox_mobile.LookBook
import uniffi.catbox_mobile.LookView
import uniffi.catbox_mobile.NamedLook

/** The look in use, as text and as what it means. The text is the same as on the computer. */
class Looks(private val context: Context) {
    private val folder = context.filesDir.resolve("looks")
    val book: LookBook by lazy {
        folder.mkdirs()
        LookBook.open(folder.path)
    }
    /** None for the usual one, which needs nothing to be read. */
    var view by mutableStateOf<LookView?>(null)
        private set
    var text = ""
        private set
    /** Changes when looks to choose from do. */
    var changes by mutableIntStateOf(0)
        private set

    /** Call once, before anything is shown. */
    fun load() {
        if (folder.resolve("look.conf").exists()) show(book.current())
    }

    /** The text for the editor. */
    fun open(): String {
        if (text == "") show(book.current())
        return text
    }

    private fun show(text: String) {
        this.text = text
        view = book.read(text)
    }

    /** Changes the look in use. */
    fun change(text: String) {
        show(text)
        runCatching { book.saveCurrent(text) }
    }

    fun set(section: String, name: String, value: String) = change(book.with(open(), section, name, value))

    /** Takes another look; the one before is not lost. */
    fun choose(look: NamedLook) {
        show(book.choose(look.text))
        changes++
    }

    fun add(name: String, text: String): String = book.add(name, text).also { changes++ }

    fun remove(look: NamedLook) {
        book.remove(look.name)
        changes++
    }

    /** Puts a picture of the user's behind everything. */
    suspend fun setPicture(uri: Uri) {
        val name = withContext(Dispatchers.IO) {
            val open = { context.contentResolver.openInputStream(uri) }
            val lying = picture(open) ?: throw IOException("This is not a picture that Android can read")
            // Cameras only note how the phone was held.
            val turned = when (runCatching { open()?.use(::ExifInterface)?.getAttributeInt(ExifInterface.TAG_ORIENTATION, 0) }.getOrNull()) {
                ExifInterface.ORIENTATION_ROTATE_90 -> 90f
                ExifInterface.ORIENTATION_ROTATE_180 -> 180f
                ExifInterface.ORIENTATION_ROTATE_270 -> 270f
                else -> 0f
            }
            val picture = if (turned == 0f) lying
            else Bitmap.createBitmap(lying, 0, 0, lying.width, lying.height, Matrix().apply { postRotate(turned) }, true)
            val file = File.createTempFile("picture", null, context.cacheDir)
            try {
                file.outputStream().use { picture.compress(Bitmap.CompressFormat.JPEG, 90, it) }
                book.addPicture(file.path, "jpg")
            } finally {
                file.delete()
            }
        }
        set("wallpaper", "image", name)
    }
}

/** A picture, not larger than a screen needs. Android refuses to draw huge ones. */
private fun picture(open: () -> InputStream?): Bitmap? {
    val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    open()?.use { BitmapFactory.decodeStream(it, null, options) }
    val (short, long) = minOf(options.outWidth, options.outHeight) to maxOf(options.outWidth, options.outHeight)
    var less = 1
    while (short / (less * 2) >= 1080 || long / less > 4096) less *= 2
    options.inJustDecodeBounds = false
    options.inSampleSize = less
    return open()?.use { BitmapFactory.decodeStream(it, null, options) }
}

/** A gradient goes clockwise from upwards, as in CSS. */
fun LookView.brush(size: Size): Brush {
    if (background.size < 2) return SolidColor(Color(background[0].toInt()))
    val angle = Math.toRadians(degrees.toDouble())
    val (x, y) = sin(angle).toFloat() to -cos(angle).toFloat()
    val half = (abs(x) * size.width + abs(y) * size.height) / 2
    val middle = Offset(size.width / 2, size.height / 2)
    return Brush.linearGradient(
        background.map { Color(it.toInt()) }, middle - Offset(x, y) * half, middle + Offset(x, y) * half,
    )
}

/** What is behind everything; `file` is what plays. */
@Composable
fun Backdrop(file: String?, content: @Composable () -> Unit) {
    val view = App.instance.looks.view
    val covers = App.instance.covers
    val cover = file?.takeIf { view?.coverBehind == true }
    val picture by produceState<Bitmap?>(null, view?.picture, cover, view?.blur) {
        value = withContext(Dispatchers.IO) {
            val whole = when {
                cover != null -> covers.get(cover, Covers.TILE)
                else -> view?.picture?.let { path -> runCatching { picture { File(path).inputStream() } }.getOrNull() }
            }
            whole?.let { blurred(it, view?.blur ?: 0f) }
        }
    }
    Box(
        Modifier.fillMaxSize().drawBehind { if (view == null) drawRect(Look.background) else drawRect(view.brush(size)) }
    ) {
        picture?.let {
            Image(
                it.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop,
                alpha = view?.pictureOpacity ?: 1f,
            )
        }
        CompositionLocalProvider(LocalContentColor provides Look.text, content)
    }
}

/** Made small, and smooth again when it is drawn large, which works on every Android. */
private fun blurred(picture: Bitmap, blur: Float): Bitmap {
    if (blur < 1) return picture
    var small = picture
    val wanted = (480 / blur).toInt().coerceIn(8, 480)
    // By halves, so that no pixel is skipped.
    while (minOf(small.width, small.height) / 2 >= wanted) {
        small = Bitmap.createScaledBitmap(small, small.width / 2, small.height / 2, true)
    }
    repeat(4) {
        val (width, height) = small.width to small.height
        small = Bitmap.createScaledBitmap(small, maxOf(1, width * 3 / 4), maxOf(1, height * 3 / 4), true)
        small = Bitmap.createScaledBitmap(small, width, height, true)
    }
    while (maxOf(small.width, small.height) < 480) {
        small = Bitmap.createScaledBitmap(small, small.width * 2, small.height * 2, true)
    }
    return small
}
