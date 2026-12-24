package moe.catbox.player

import android.app.Application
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

    override fun onCreate() {
        super.onCreate()
        instance = this
    }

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
