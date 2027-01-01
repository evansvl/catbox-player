package moe.catbox.player

import android.app.Application
import java.io.File
import kotlin.concurrent.thread
import kotlinx.coroutines.flow.MutableStateFlow
import uniffi.catbox_mobile.Core

class App : Application() {
    /** Made on first use, off the main thread. */
    val core: Core by lazy {
        val core = Core.open(filesDir.resolve("library").path, cacheDir.path, testServer())
        account.load()?.let(core::resume)
        core
    }
    val account by lazy { AccountStore(this) }
    val covers by lazy { Covers(this) }
    val settings by lazy { Settings(this) }
    val looks by lazy { Looks(this) }
    val sync by lazy { Sync(this) }
    val offline by lazy { Offline(this) }
    val uploads = Uploads()
    val sleep = MutableStateFlow<Sleep?>(null)
    /** Whether the app is on screen. */
    var visible = false

    override fun onCreate() {
        super.onCreate()
        instance = this
        offline.start()
        // Left there if the phone went off during an upload.
        val left = cacheDir.resolve("incoming").listFiles().orEmpty()
        if (left.isNotEmpty()) thread { left.forEach(File::deleteRecursively) }
    }

    /** How much room music may take now. Playlists that are kept come on top of the limit. Looks at the disk. */
    fun room(): Long {
        if (!settings.offline) return settings.cacheLimit + kept().bytes.toLong()
        val free = filesDir.usableSpace - Offline.SPARE
        return (core.cacheUsed().toLong() + free).coerceAtLeast(settings.cacheLimit)
    }

    /** Deletes what there is no room for, but neither `playing` nor playlists that are kept. */
    fun trim(playing: List<String>) = core.trimCache(room().toULong(), playing + kept().files)

    private fun kept() = core.kept(settings.keptLists.toList())

    /** Builds for testing can be pointed at the server of the tests. */
    private fun testServer(): String? {
        if (!BuildConfig.FOR_TESTS) return null
        val file = filesDir.resolve("server")
        return if (file.exists()) file.readText().trim() else null
    }

    companion object {
        lateinit var instance: App
            private set
    }
}
