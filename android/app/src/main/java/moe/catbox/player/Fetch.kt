package moe.catbox.player

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaFormat as Format
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaMuxer
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.nio.ByteBuffer
import org.schabi.newpipe.extractor.InfoItem
import org.schabi.newpipe.extractor.MediaFormat
import org.schabi.newpipe.extractor.NewPipe
import org.schabi.newpipe.extractor.Page
import org.schabi.newpipe.extractor.ServiceList
import org.schabi.newpipe.extractor.StreamingService.LinkType
import org.schabi.newpipe.extractor.downloader.Downloader
import org.schabi.newpipe.extractor.downloader.Request
import org.schabi.newpipe.extractor.downloader.Response
import org.schabi.newpipe.extractor.exceptions.ReCaptchaException
import org.schabi.newpipe.extractor.localization.Localization
import org.schabi.newpipe.extractor.playlist.PlaylistInfo
import org.schabi.newpipe.extractor.search.SearchInfo
import org.schabi.newpipe.extractor.stream.AudioStream
import org.schabi.newpipe.extractor.stream.AudioTrackType
import org.schabi.newpipe.extractor.stream.DeliveryMethod
import org.schabi.newpipe.extractor.stream.StreamInfo
import org.schabi.newpipe.extractor.stream.StreamInfoItem
import uniffi.catbox_mobile.tag
import uniffi.catbox_mobile.uploadNames

/**
 * Music from other sites, by a link or by words. NewPipe's extractor knows how
 * to read them. Everything here waits for the network.
 */
object Fetch {
    enum class Site(val title: String) { YouTube("YouTube"), SoundCloud("SoundCloud") }

    /** A track on another site. */
    data class Item(val url: String, val title: String, val artist: String, val seconds: Long)

    /** `name` is that of the album or playlist, if the link leads to one. */
    data class Found(val name: String?, val items: List<Item>)

    private const val BROWSER = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0"
    private const val MOST = 500
    /** What catbox takes. */
    private const val MAX_SIZE = 200_000_000L
    private const val PART = 4_000_000L
    private const val MAX_COVER = 800

    private val ready by lazy { NewPipe.init(Web, Localization("en", "US")) }

    private object Web : Downloader() {
        override fun execute(request: Request): Response {
            val connection = open(request.url())
            try {
                connection.requestMethod = request.httpMethod()
                connection.setRequestProperty("User-Agent", BROWSER)
                request.headers().forEach { (name, values) ->
                    connection.setRequestProperty(name, values.joinToString("; "))
                }
                request.dataToSend()?.let { data ->
                    connection.doOutput = true
                    connection.outputStream.use { it.write(data) }
                }
                val code = connection.responseCode
                if (code == 429) throw ReCaptchaException("The site has had too many questions, try again later", request.url())
                val text = (connection.errorStream ?: connection.inputStream)?.use { it.readBytes().decodeToString() }
                val headers = connection.headerFields.filterKeys { it != null }
                return Response(code, connection.responseMessage, headers, text, connection.url.toString())
            } finally {
                connection.disconnect()
            }
        }
    }

    private fun open(address: String): HttpURLConnection {
        val url = URL(address)
        // Lists of parts come from outside, and could name files of this phone.
        if (url.protocol != "https") throw IOException("the address is not a safe one")
        return (url.openConnection() as HttpURLConnection).apply {
            connectTimeout = 20_000
            readTimeout = 20_000
        }
    }

    /** The first link in what another app shares. */
    fun linkIn(text: String): String? = Regex("https?://\\S+").find(text)?.value

    fun find(query: String, site: Site): Found {
        ready
        val link = linkIn(query)
        if (link == null) {
            val service = if (site == Site.YouTube) ServiceList.YouTube else ServiceList.SoundCloud
            val filter = if (site == Site.YouTube) "music_songs" else "tracks"
            val handler = service.searchQHFactory.fromQuery(query, listOf(filter), "")
            return Found(null, SearchInfo.getInfo(service, handler).relatedItems.mapNotNull(::item))
        }
        val address = link.replaceFirst("http://", "https://")
        val service = NewPipe.getServiceByUrl(address)
        return when (service.getLinkTypeByUrl(address)) {
            LinkType.STREAM -> {
                val info = StreamInfo.getInfo(service, address)
                val names = uploadNames(info.name, info.uploaderName.orEmpty())
                Found(null, listOf(Item(info.url, names.title, names.artist, info.duration)))
            }
            LinkType.PLAYLIST -> {
                val info = PlaylistInfo.getInfo(service, address)
                val items = info.relatedItems.mapNotNull(::item).toMutableList()
                var next: Page? = info.nextPage
                while (next != null && Page.isValid(next) && items.size < MOST) {
                    val more = PlaylistInfo.getMoreItems(service, address, next)
                    items += more.items.mapNotNull(::item)
                    next = more.nextPage
                }
                Found(info.name, items.distinctBy { it.url }.take(MOST))
            }
            else -> throw IOException("This link leads to neither a track nor a playlist")
        }
    }

    private fun item(info: InfoItem): Item? {
        if (info !is StreamInfoItem) return null
        val names = uploadNames(info.name, info.uploaderName.orEmpty())
        return Item(info.url, names.title, names.artist, info.duration)
    }

    /** Downloads a track into a folder, with tags. `going` can throw to stop it. */
    fun fetch(item: Item, folder: File, going: (Float) -> Unit): File {
        ready
        val info = StreamInfo.getInfo(NewPipe.getServiceByUrl(item.url), item.url)
        val stream = info.audioStreams.filter { it.isUrl && suits(it) }
            // Rather as it was made than in another language.
            .maxWithOrNull(compareBy({ it.audioTrackType == null || it.audioTrackType == AudioTrackType.ORIGINAL }, ::rank))
            ?: throw IOException("the site gives nothing the player can play")
        val file = folder.resolve("track." + if (stream.format == MediaFormat.M4A) "m4a" else "mp3")
        val inParts = stream.deliveryMethod == DeliveryMethod.HLS
        file.outputStream().use { out ->
            if (inParts) parts(stream.content, out, going) else whole(stream.content, out, going)
        }
        // MP3 can simply be put together, but this would stay in pieces that few programs understand.
        if (inParts && stream.format == MediaFormat.M4A) join(file)
        val cover = folder.resolve("cover.jpg")
        runCatching {
            info.thumbnails.maxByOrNull { it.width.toLong() * it.height }?.let { picture ->
                get(picture.url, 20_000_000).let(::square)?.let { square ->
                    cover.outputStream().use { square.compress(Bitmap.CompressFormat.JPEG, 90, it) }
                }
            }
        }
        // The list may know better than the page who plays.
        tag(file.path, item.title, item.artist, cover.path.takeIf { cover.exists() })
        return file
    }

    private fun suits(stream: AudioStream) = when (stream.deliveryMethod) {
        DeliveryMethod.PROGRESSIVE_HTTP -> stream.format == MediaFormat.M4A || stream.format == MediaFormat.MP3
        DeliveryMethod.HLS -> stream.format == MediaFormat.M4A || stream.format == MediaFormat.MP3
        else -> false
    }

    private fun rank(stream: AudioStream) =
        stream.averageBitrate * 2 + if (stream.deliveryMethod == DeliveryMethod.PROGRESSIVE_HTTP) 1 else 0

    /** In parts, as YouTube is slow with files that are asked for as a whole. */
    private fun whole(address: String, out: java.io.OutputStream, going: (Float) -> Unit) {
        var at = 0L
        var size = Long.MAX_VALUE
        while (at < size) {
            val connection = open(address)
            try {
                connection.setRequestProperty("User-Agent", BROWSER)
                connection.setRequestProperty("Range", "bytes=$at-${at + PART - 1}")
                when (connection.responseCode) {
                    206 -> size = connection.getHeaderField("Content-Range")?.substringAfterLast('/')?.toLongOrNull()
                        ?: throw IOException("the site gave a strange answer")
                    // All of it after all.
                    200 -> {
                        if (at > 0) throw IOException("the site gave a strange answer")
                        size = connection.contentLengthLong.takeIf { it > 0 } ?: Long.MAX_VALUE
                    }
                    else -> throw IOException("the site answered ${connection.responseCode}")
                }
                if (size != Long.MAX_VALUE && size > MAX_SIZE) throw IOException("the file is too large for catbox")
                val all = connection.responseCode == 200
                val before = at
                connection.inputStream.use { from ->
                    val buffer = ByteArray(64 * 1024)
                    while (true) {
                        val n = from.read(buffer)
                        if (n < 0) break
                        out.write(buffer, 0, n)
                        at += n
                        if (at > MAX_SIZE) throw IOException("the file is too large for catbox")
                        if (size != Long.MAX_VALUE) going(at.toFloat() / size)
                    }
                }
                if (all) {
                    if (size != Long.MAX_VALUE && at < size) throw IOException("the connection broke off")
                    return
                }
                if (at == before) throw IOException("the connection broke off")
            } finally {
                connection.disconnect()
            }
        }
    }

    private fun parts(address: String, out: java.io.OutputStream, going: (Float) -> Unit) {
        val list = get(address, 5_000_000).decodeToString().lines().map(String::trim)
        if (list.any { it.startsWith("#EXT-X-KEY") && "METHOD=NONE" !in it }) throw IOException("the site protects this track")
        if (list.any { it.startsWith("#EXT-X-BYTERANGE") || "BYTERANGE=" in it }) {
            throw IOException("the site gives nothing the player can play")
        }
        // What the parts have in common comes before them.
        val first = list.mapNotNull { Regex("^#EXT-X-MAP:.*URI=\"([^\"]+)\"").find(it)?.groupValues?.get(1) }.distinct()
        val parts = first + list.filter { it != "" && !it.startsWith("#") }
        if (first.size > 1 || parts.size == first.size || parts.any { ".m3u8" in it }) throw IOException("the site gives nothing the player can play")
        var size = 0L
        parts.forEachIndexed { i, part ->
            val data = get(URI(address).resolve(part).toString(), MAX_SIZE)
            size += data.size
            if (size > MAX_SIZE) throw IOException("the file is too large for catbox")
            out.write(data)
            going((i + 1f) / parts.size)
        }
    }

    /** Puts the sound of a file into an ordinary one, without changing it. */
    private fun join(file: File) {
        val whole = file.resolveSibling("whole.m4a")
        val source = MediaExtractor()
        var muxer: MediaMuxer? = null
        try {
            source.setDataSource(file.path)
            val track = (0 until source.trackCount).firstOrNull {
                source.getTrackFormat(it).getString(Format.KEY_MIME) == Format.MIMETYPE_AUDIO_AAC
            } ?: throw IOException("the site gives nothing the player can play")
            source.selectTrack(track)
            val target = MediaMuxer(whole.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4).also { muxer = it }
            val to = target.addTrack(source.getTrackFormat(track))
            target.start()
            val buffer = ByteBuffer.allocate(256 * 1024)
            val about = MediaCodec.BufferInfo()
            while (true) {
                val size = source.readSampleData(buffer, 0)
                if (size < 0) break
                about.set(0, size, source.sampleTime, MediaCodec.BUFFER_FLAG_KEY_FRAME)
                target.writeSampleData(to, buffer, about)
                source.advance()
            }
            target.stop()
        } finally {
            muxer?.release()
            source.release()
        }
        if (!whole.renameTo(file)) throw IOException("the file could not be written")
    }

    private fun get(address: String, most: Long): ByteArray {
        val connection = open(address)
        try {
            connection.setRequestProperty("User-Agent", BROWSER)
            if (connection.responseCode != 200) throw IOException("the site answered ${connection.responseCode}")
            val out = ByteArrayOutputStream()
            connection.inputStream.use { from ->
                val buffer = ByteArray(64 * 1024)
                while (true) {
                    val n = from.read(buffer)
                    if (n < 0) break
                    out.write(buffer, 0, n)
                    if (out.size() > most) throw IOException("the answer is too long")
                }
            }
            return out.toByteArray()
        } finally {
            connection.disconnect()
        }
    }

    private fun square(data: ByteArray): Bitmap? {
        val picture = BitmapFactory.decodeByteArray(data, 0, data.size) ?: return null
        val side = minOf(picture.width, picture.height)
        val square = Bitmap.createBitmap(picture, (picture.width - side) / 2, (picture.height - side) / 2, side, side)
        return if (side > MAX_COVER) Bitmap.createScaledBitmap(square, MAX_COVER, MAX_COVER, true) else square
    }
}
