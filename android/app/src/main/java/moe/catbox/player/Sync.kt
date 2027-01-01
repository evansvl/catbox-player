package moe.catbox.player

import android.os.PowerManager
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Exchanges changes with the other devices, with or without a screen. Call it from the main thread. */
class Sync(private val app: App) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val turn = Mutex()
    private var planned: Job? = null
    private var last: Long? = null
    private val awake by lazy {
        app.getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "catbox-player:sync").apply { setReferenceCounted(false) }
    }

    var running by mutableStateOf(false)
        private set
    /** Goes up when the library changes without the screens knowing. */
    var changes by mutableIntStateOf(0)
        private set

    /** The same for what has no screen. */
    val changed = MutableStateFlow(0)

    private fun tellChanged() {
        changes++
        changed.value++
    }

    /** Music was added here. From any thread. */
    fun added() {
        scope.launch {
            tellChanged()
            soon()
        }
    }

    /** What is in shared playlists has changed, so their pages have to. */
    fun outdate(playlists: List<String>) {
        app.settings.stalePages += playlists
    }

    /** Whether all pages are up to date now. */
    private suspend fun refreshPages(): Boolean {
        for (id in app.settings.stalePages) {
            // Before, so that a change that is made meanwhile counts.
            app.settings.stalePages -= id
            val done = withContext(Dispatchers.IO) { runCatching { app.core.refreshPage(id) } }
            if (done.isFailure) app.settings.stalePages += id
        }
        return app.settings.stalePages.isEmpty()
    }

    /** Goes on even if nobody waits for it any more. */
    suspend fun now(): Result<Unit> = scope.async {
        turn.withLock {
            running = true
            last = SystemClock.elapsedRealtime()
            val fresh = refreshPages()
            val result = withContext(Dispatchers.IO) { runCatching { app.core.sync() } }
            running = false
            if (!fresh && planned?.isActive != true) soon()
            result.map { if (it) tellChanged() }
        }
    }.await()

    /** Gets what is new, unless that was done a moment ago. */
    fun look(gap: Long = GAP_MS) {
        if (!app.account.exists() || running || passed() < gap) return
        scope.launch { now() }
    }

    /** Sends what is new here soon, at least `gap` after the last time. Tried again if it does not work. */
    fun soon(gap: Long = GAP_MS) {
        if (!app.account.exists()) return
        planned?.cancel()
        planned = scope.launch {
            // When the music stops, the phone would sleep before this is done.
            awake.acquire(AWAKE_MS)
            val done = try {
                delay((gap - passed()).coerceAtLeast(DELAY_MS))
                send()
            } finally {
                awake.release()
            }
            var again = AGAIN_MS
            while (!done && again <= LAST_AGAIN_MS) {
                delay(again)
                if (send()) break
                again *= 2
            }
        }
    }

    /** Whether there is nothing left to send. */
    private suspend fun send(): Boolean {
        val unsent = withContext(Dispatchers.IO) { runCatching { app.core.hasUnsyncedChanges() } }
        if (unsent.getOrNull() == false && app.settings.stalePages.isEmpty()) return true
        return now().isSuccess && app.settings.stalePages.isEmpty()
    }

    private fun passed() = last?.let { SystemClock.elapsedRealtime() - it } ?: Long.MAX_VALUE

    private companion object {
        const val DELAY_MS = 5_000L
        const val GAP_MS = 2 * 60_000L
        /** The longest wait and a sync. */
        const val AWAKE_MS = 4 * 60_000L
        const val AGAIN_MS = 60_000L
        const val LAST_AGAIN_MS = 8 * 60_000L
    }
}
