package moe.catbox.player

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.PowerManager
import android.os.SystemClock
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import java.io.File
import java.io.IOException
import java.util.UUID
import java.util.concurrent.ConcurrentLinkedQueue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.catbox_mobile.Progress

/** What the screens know of uploads. */
class Uploads {
    data class Going(val name: String, val number: Int, val count: Int, val done: Float)

    var going by mutableStateOf<Going?>(null)
    /** The one on its way is the last. */
    var stopping by mutableStateOf(false)
    /** How it went; shown once. */
    var outcome by mutableStateOf<String?>(null)
}

/** Adds music from this phone to the library, also when the app is not on screen. */
class UploadService : Service() {
    private val app get() = application as App
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    /** Something to add: a file on this phone, or a track on another site. */
    private sealed interface Wanted {
        data class Local(val uri: Uri) : Wanted
        data class Online(val item: Fetch.Item, val list: String?) : Wanted
    }

    private val waiting = ArrayDeque<Wanted>()
    /** Playlists made for what is imported, by name. */
    private val lists = mutableMapOf<String, String>()
    private val incoming by lazy { cacheDir.resolve("incoming") }
    private val awake by lazy {
        getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "catbox-player:upload")
            .apply { setReferenceCounted(false) }
    }
    private var work: Job? = null
    private var lastStart = 0
    private var count = 0
    private var added = 0
    private var known = 0
    private val errors = mutableListOf<String>()
    private var shownAt = 0L

    override fun onBind(intent: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        lastStart = startId
        if (intent?.action == STOP) {
            stop()
            return START_NOT_STICKY
        }
        // The system wants to see it at once.
        ServiceCompat.startForeground(
            this, GOING, notification(app.uploads.going), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
        )
        val files = intent?.clipData?.let { clip -> List(clip.itemCount) { clip.getItemAt(it).uri } }.orEmpty()
        val before = waiting.size
        waiting += files.map(Wanted::Local)
        while (true) waiting += imports.poll() ?: break
        count += waiting.size - before
        if (waiting.size > before) app.uploads.stopping = false
        if (work == null) work = scope.launch { work() }
        return START_NOT_STICKY
    }

    /** Android allows this kind of work for six hours a day. */
    override fun onTimeout(startId: Int, type: Int) {
        errors += "Android stopped the upload"
        work?.cancel()
        finish()
    }

    override fun onDestroy() {
        scope.cancel()
        if (awake.isHeld) awake.release()
        app.uploads.going = null
        super.onDestroy()
    }

    private fun stop() {
        count -= waiting.size
        waiting.clear()
        if (work != null) app.uploads.stopping = true else stopSelf(lastStart)
    }

    private suspend fun work() {
        var number = 0
        var unsent = false
        while (true) {
            val next = waiting.removeFirstOrNull()
            if (next == null) {
                if (!unsent) break
                // Now, as Android may not let the app do it later.
                unsent = false
                app.sync.now().onFailure { app.sync.soon() }
                continue
            }
            number++
            awake.acquire(FILE_MS)
            val name = when (next) {
                is Wanted.Local -> withContext(Dispatchers.IO) { runCatching { nameOf(next.uri) }.getOrDefault("music") }
                is Wanted.Online -> next.item.title
            }
            show(Uploads.Going(name, number, count, 0f), true)
            val result = withContext(Dispatchers.IO) { runCatching { add(next, name, number) } }
            // It was told to go meanwhile.
            currentCoroutineContext().ensureActive()
            result.onSuccess { new ->
                if (new) {
                    added++
                    unsent = true
                } else {
                    known++
                }
            }.onFailure { error ->
                // The folder in between is nobody's business.
                val reason = error.message.orEmpty().replace(Regex(Regex.escape("$incoming/") + "[^/]*/"), "").removePrefix("$name: ")
                errors += "$name: ${reason.ifEmpty { error.toString() }}"
            }
        }
        finish()
    }

    private fun finish() {
        val parts = buildList {
            if (added > 0 || known == 0) add("Added ${count(added, "song")}")
            if (known > 0) add("already there: $known")
            if (errors.isNotEmpty()) add("not added: ${errors.size}. ${errors.first()}")
        }
        val outcome = parts.joinToString(", ").replaceFirstChar(Char::uppercase)
        if (app.visible) app.uploads.outcome = outcome else notify(DONE, outcome)
        app.uploads.going = null
        work = null
        count = 0
        added = 0
        known = 0
        errors.clear()
        waiting.clear()
        lists.clear()
        if (awake.isHeld) awake.release()
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        // Unless more music is on its way here.
        stopSelf(lastStart)
    }

    /** Whether it is new to the library. */
    private fun add(wanted: Wanted, name: String, number: Int): Boolean {
        val online = wanted as? Wanted.Online
        online?.let { app.core.imported(it.item.url) }?.let { file ->
            list(online, file)
            app.sync.added()
            return false
        }
        // Each has its own, as one that was told to go may still be at work.
        val folder = incoming.resolve(UUID.randomUUID().toString())
        folder.mkdirs()
        // Of what comes from another site, half of the way is getting it.
        val start = if (wanted is Wanted.Online) 0.5f else 0f
        fun tell(done: Float) {
            scope.launch { show(Uploads.Going(name, number, count, done), done == 1f) }
        }
        try {
            // The core reads files, and takes the title from the name if there are no tags.
            val copy = when (wanted) {
                is Wanted.Local -> File(folder, name).also { copy ->
                    val source = contentResolver.openInputStream(wanted.uri) ?: throw IOException("cannot be opened")
                    source.use { from -> copy.outputStream().use(from::copyTo) }
                }
                is Wanted.Online -> {
                    var percent = -1
                    Fetch.fetch(wanted.item, folder) { done ->
                        if (!scope.isActive) throw IOException("stopped")
                        if (percent != (done * 100).toInt()) {
                            percent = (done * 100).toInt()
                            tell(done * start)
                        }
                    }
                }
            }
            val result = app.core.add(copy.path, app.settings.cacheLimit.toULong(), object : Progress {
                override fun sent(done: Float) = tell(start + done * (1 - start))
            })
            if (online != null) {
                runCatching { app.core.rememberImport(online.item.url, result.file) }
                list(online, result.file)
            }
            if (result.new || online?.list != null) app.sync.added()
            return result.new
        } finally {
            folder.deleteRecursively()
        }
    }

    /** Puts what is in the library into the playlist it was imported for. */
    private fun list(from: Wanted.Online, file: String) {
        val name = from.list ?: return
        runCatching {
            // The rest of an album goes where the first part went.
            val id = lists.getOrPut(name) {
                app.core.playlists().find { it.name == name }?.id ?: app.core.createPlaylist(name)
            }
            if (id != "") app.core.addToPlaylist(id, listOf(file))
        }.onFailure {
            // It was deleted meanwhile, so it is not wanted.
            lists[name] = ""
            scope.launch { errors += "The playlist “$name” is gone" }
        }
    }

    private fun nameOf(uri: Uri): String {
        val told = contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
        // It comes from another app, so it must not lead out of the folder.
        val name = (told ?: uri.lastPathSegment.orEmpty()).substringAfterLast('/').trim('.', ' ').ifEmpty { "music" }
        val own = name.substringAfterLast('.', "")
        if (own.lowercase() in KNOWN) return "${short(name.dropLast(own.length + 1))}.$own"
        val type = contentResolver.getType(uri)
        val extension = EXTENSIONS[type] ?: MimeTypeMap.getSingleton().getExtensionFromMimeType(type)
        return if (extension == null) short(name) else "${short(name)}.$extension"
    }

    /** What fits in the name of a file, which is limited in bytes. */
    private fun short(name: String): String {
        var end = name.length
        while (name.substring(0, end).toByteArray().size > MAX_NAME) {
            end = name.offsetByCodePoints(end, -1)
        }
        return name.substring(0, end)
    }

    private fun show(going: Uploads.Going, now: Boolean) {
        if (work == null) return
        app.uploads.going = going
        // Android drops some if there are too many.
        if (!now && SystemClock.elapsedRealtime() - shownAt < 500) return
        shownAt = SystemClock.elapsedRealtime()
        notify(GOING, notification(going))
    }

    private fun notification(going: Uploads.Going?): Notification {
        val stop = PendingIntent.getService(
            this, 0, Intent(this, UploadService::class.java).setAction(STOP), PendingIntent.FLAG_IMMUTABLE
        )
        return builder().setOngoing(true).setSilent(true)
            .setContentTitle(going?.let { "Adding ${it.number} of ${it.count}" } ?: "Adding music")
            .setContentText(going?.name)
            .setProgress(100, ((going?.done ?: 0f) * 100).toInt(), going == null)
            .addAction(0, "Stop", stop)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .build()
    }

    private fun builder(): NotificationCompat.Builder {
        val channel = NotificationChannelCompat.Builder(CHANNEL, NotificationManagerCompat.IMPORTANCE_LOW)
            .setName("Adding music").build()
        NotificationManagerCompat.from(this).createNotificationChannel(channel)
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        return NotificationCompat.Builder(this, CHANNEL).setSmallIcon(R.drawable.icon_front).setContentIntent(open)
    }

    private fun notify(id: Int, text: String) = notify(
        id, builder().setContentTitle("Adding music").setContentText(text).setAutoCancel(true)
            .setStyle(NotificationCompat.BigTextStyle().bigText(text)).build()
    )

    private fun notify(id: Int, notification: Notification) {
        try {
            NotificationManagerCompat.from(this).notify(id, notification)
        } catch (_: SecurityException) {
            // The user does not want notifications.
        }
    }

    companion object {
        private const val STOP = "stop"
        private const val CHANNEL = "uploads"
        private const val GOING = 2001
        private const val DONE = 2002
        private const val MAX_NAME = 200
        /** More than the longest upload takes. */
        private const val FILE_MS = 4 * 60 * 60_000L
        /** How many addresses fit in one message to the service. */
        private const val PART = 200
        /** Those that the core takes. */
        private val KNOWN = setOf("mp3", "flac", "ogg", "oga", "opus", "m4a", "aac", "wav", "aiff")
        private val EXTENSIONS = mapOf(
            "audio/mpeg" to "mp3", "audio/mp4" to "m4a", "audio/x-m4a" to "m4a", "audio/flac" to "flac",
            "audio/x-flac" to "flac", "audio/ogg" to "ogg", "application/ogg" to "ogg", "audio/opus" to "opus",
            "audio/wav" to "wav", "audio/x-wav" to "wav", "audio/aac" to "aac",
        )

        /** On their way to the service; too much to go with a message. */
        private val imports = ConcurrentLinkedQueue<Wanted>()

        /** Adds tracks of other sites, also to a new playlist if that has a name. */
        fun import(context: Context, items: List<Fetch.Item>, list: String?) {
            imports += items.map { Wanted.Online(it, list) }
            ContextCompat.startForegroundService(context, Intent(context, UploadService::class.java))
        }

        /** Call it while the app is on screen. */
        fun start(context: Context, files: List<Uri>) {
            // Others could name files of this app, which are not theirs to give away.
            val theirs = files.filter { it.scheme == "content" && it.authority?.startsWith(context.packageName) != true }
            val refused = files.size - theirs.size + theirs.chunked(PART).sumOf { part ->
                // One that may not be read holds up all that come with it.
                if (send(context, part)) 0 else part.count { !send(context, listOf(it)) }
            }
            if (refused > 0) App.instance.uploads.outcome = "The other app does not let the player read ${count(refused, "file")}"
        }

        /** Returns whether the service may read them. */
        private fun send(context: Context, files: List<Uri>): Boolean {
            val clip = ClipData.newRawUri(null, files.first())
            files.drop(1).forEach { clip.addItem(ClipData.Item(it)) }
            val intent = Intent(context, UploadService::class.java).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            intent.clipData = clip
            return try {
                ContextCompat.startForegroundService(context, intent)
                true
            } catch (_: SecurityException) {
                false
            }
        }

        fun stop(context: Context) {
            context.startService(Intent(context, UploadService::class.java).setAction(STOP))
        }
    }
}
