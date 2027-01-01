package moe.catbox.player

import android.app.Notification
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.PowerManager
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.catbox_mobile.Missing

/** Keeps all music of the library on this phone, or some playlists, if the user wants that. */
class Offline(private val app: App) {
    sealed interface State {
        data object Looking : State
        /** How many songs are here, of how many. */
        data class Going(val here: Int, val count: Int) : State
        data class Waiting(val left: Int, val forWifi: Boolean) : State
        data class Full(val left: Int) : State
        data class Failed(val left: Int, val reason: String) : State
        data class Done(val count: Int) : State
    }

    private enum class Net { None, Metered, Free }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val net = MutableStateFlow(Net.None)
    private val asked = MutableStateFlow(0)
    /** Held while songs are downloaded. */
    private val pass = Mutex()
    /** When each song last failed to come, counted in failures. */
    private val failures = mutableMapOf<String, Int>()
    private var lastFailure = 0
    private val awake by lazy {
        app.getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "catbox-player:offline").apply { setReferenceCounted(false) }
    }

    var state by mutableStateOf<State>(State.Looking)
        private set

    /** Call it once, from the main thread. */
    fun start() {
        val manager = app.getSystemService(ConnectivityManager::class.java)
        manager.registerDefaultNetworkCallback(
            object : ConnectivityManager.NetworkCallback() {
                override fun onCapabilitiesChanged(network: Network, can: NetworkCapabilities) {
                    net.value = when {
                        !can.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) -> Net.None
                        can.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) -> Net.Free
                        // Most VPNs count as metered, whatever they go through.
                        can.hasTransport(NetworkCapabilities.TRANSPORT_VPN) && goesOverFree(manager, can) -> Net.Free
                        else -> Net.Metered
                    }
                }

                override fun onLost(network: Network) {
                    net.value = Net.None
                }
            }
        )
        scope.launch {
            val wanted = snapshotFlow {
                Wanted(app.settings.offline, app.settings.keptLists, app.settings.offlineMobile)
            }
            combine(wanted, net, app.sync.changed, asked) { wanted, net, _, _ -> wanted to net }
                .collectLatest { (wanted, net) -> if (wanted.any) pass.withLock { keep(wanted, net) } }
        }
    }

    private data class Wanted(val all: Boolean, val lists: Set<String>, val mobile: Boolean) {
        val any get() = all || lists.isNotEmpty()
    }

    /** Whether anything is to be kept. */
    val on get() = app.settings.offline || app.settings.keptLists.isNotEmpty()

    @Suppress("DEPRECATION") // The others need a callback for each network.
    private fun goesOverFree(manager: ConnectivityManager, vpn: NetworkCapabilities): Boolean {
        val ways = listOf(NetworkCapabilities.TRANSPORT_WIFI, NetworkCapabilities.TRANSPORT_ETHERNET).filter(vpn::hasTransport)
        return manager.allNetworks.mapNotNull(manager::getNetworkCapabilities).any {
            it.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN) &&
                it.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) && ways.any(it::hasTransport)
        }
    }

    /** Looks again whether all is here. */
    fun look() {
        asked.value++
    }

    /** Does something once what goes on has stopped. Change what is wanted first. */
    suspend fun afterPass(work: suspend () -> Unit) = pass.withLock { work() }

    private suspend fun keep(wanted: Wanted, net: Net) {
        if (!app.account.exists()) return
        try {
            while (true) {
                val reason = downloadAll(wanted, net) ?: return
                // Something did not come, perhaps only this time.
                val left = (state as? State.Going)?.let { it.count - it.here } ?: 0
                state = State.Failed(left, reason)
                if (awake.isHeld) awake.release()
                delay(AGAIN_MS)
            }
        } finally {
            if (awake.isHeld) awake.release()
        }
    }

    /** Returns why some songs did not come, if the others did. */
    private suspend fun downloadAll(wanted: Wanted, net: Net): String? {
        val (missing, count) = withContext(Dispatchers.IO) {
            runCatching {
                val found = if (wanted.all) app.core.missing() to app.core.songs().size
                else app.core.kept(wanted.lists.toList()).let { it.missing to it.files.size }
                app.core.forgetRemoved()
                found
            }
        }.getOrElse { return it.message.orEmpty() }
        if (missing.isEmpty()) {
            state = State.Done(count)
            return null
        }
        if (net == Net.None || net == Net.Metered && !wanted.mobile) {
            state = State.Waiting(missing.size, net == Net.Metered)
            return null
        }
        var here = count - missing.size
        var reason: String? = null
        var failed = 0
        // Those that failed come last, or a few that are gone would keep all others away.
        for (song in missing.sortedBy { failures[it.file] ?: 0 }) {
            if (app.filesDir.usableSpace < song.size.toLong() + SPARE) {
                state = State.Full(count - here)
                return null
            }
            state = State.Going(here, count)
            OfflineService.show(app)
            awake.acquire(SONG_MS)
            runCatching { download(song) }.onSuccess {
                here++
                failed = 0
                failures -= song.file
            }.onFailure {
                // What is stopped tells of an error of its own, which is not one of the song.
                currentCoroutineContext().ensureActive()
                reason = it.message ?: "$it"
                failures[song.file] = ++lastFailure
                // The network is there, but catbox is not.
                if (++failed == GIVE_UP_AFTER) return reason.also { state = State.Going(here, count) }
            }
        }
        state = if (reason == null) State.Done(count) else State.Going(here, count)
        return reason
    }

    private suspend fun download(song: Missing) = coroutineScope {
        val download = withContext(Dispatchers.IO) { app.core.download(song.file) }
        // The core does not notice when this is told to stop.
        val watch = launch {
            try {
                awaitCancellation()
            } finally {
                download.cancel()
            }
        }
        try {
            withContext(Dispatchers.IO) { download.finish() }
        } finally {
            watch.cancel()
        }
    }

    companion object {
        /** Other apps need some room too. */
        const val SPARE = 500_000_000L
        private const val SONG_MS = 60 * 60_000L
        private const val AGAIN_MS = 10 * 60_000L
        private const val GIVE_UP_AFTER = 5
    }
}

/** Has Android let the downloads go on when the app is not on screen. */
class OfflineService : Service() {
    private val app get() = application as App
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val awake by lazy {
        getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "catbox-player:lull").apply { setReferenceCounted(false) }
    }

    override fun onBind(intent: Intent?) = null

    override fun onCreate() {
        super.onCreate()
        ServiceCompat.startForeground(
            this, GOING, notification(app.offline.state), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
        )
        runs = true
        scope.launch {
            var lull: Job? = null
            var here = -1
            var until = 0L
            snapshotFlow { app.offline.state.takeIf { app.offline.on } }.collect { state ->
                if (state == null || state is Offline.State.Done || state is Offline.State.Full) return@collect stopSelf()
                if (state is Offline.State.Going) {
                    lull?.cancel()
                    lull = null
                    // Only a song that came counts, not another try.
                    if (state.here != here) until = 0
                    here = state.here
                } else if (lull == null) {
                    // The network may be back soon, and then Android would not let this start again.
                    val now = SystemClock.elapsedRealtime()
                    if (until == 0L) until = now + LULL_MS
                    val left = until - now
                    if (left <= 0) return@collect stopSelf()
                    awake.acquire(left)
                    lull = scope.launch {
                        delay(left)
                        stopSelf()
                    }
                }
                try {
                    NotificationManagerCompat.from(this@OfflineService).notify(GOING, notification(state))
                } catch (_: SecurityException) {
                    // The user does not want notifications.
                }
                // Android drops some if there are too many.
                delay(500)
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int) = START_NOT_STICKY

    /** Android allows this kind of work for six hours a day. The rest comes when the app is opened. */
    override fun onTimeout(startId: Int, type: Int) = stopSelf()

    override fun onDestroy() {
        runs = false
        scope.cancel()
        if (awake.isHeld) awake.release()
        super.onDestroy()
    }

    private fun notification(state: Offline.State): Notification {
        val channel = NotificationChannelCompat.Builder(CHANNEL, NotificationManagerCompat.IMPORTANCE_LOW)
            .setName("Downloading music").build()
        NotificationManagerCompat.from(this).createNotificationChannel(channel)
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        val going = state as? Offline.State.Going
        return NotificationCompat.Builder(this, CHANNEL).setSmallIcon(R.drawable.icon_front).setContentIntent(open)
            .setOngoing(true).setSilent(true)
            .setContentTitle("Downloading your music")
            .setContentText(going?.let { "${it.here} of ${count(it.count, "song")}" } ?: tell(state))
            .setProgress(going?.count ?: 0, going?.here ?: 0, going == null)
            .build()
    }

    companion object {
        private const val CHANNEL = "offline"
        private const val GOING = 2003
        private const val LULL_MS = 30 * 60_000L
        private var runs = false

        fun show(app: App) {
            if (runs || !app.visible) return
            // Not allowed if the app has just left the screen. It goes on without, for a while.
            runCatching { ContextCompat.startForegroundService(app, Intent(app, OfflineService::class.java)) }
        }
    }
}
