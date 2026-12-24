package moe.catbox.player

import android.app.Application
import android.content.ComponentName
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.MoreExecutors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.catbox_mobile.Failure
import uniffi.catbox_mobile.Home
import uniffi.catbox_mobile.Song
import uniffi.catbox_mobile.SongList
import uniffi.catbox_mobile.Span
import uniffi.catbox_mobile.Stats

/** What the screens show and do. */
class PlayerModel(application: Application) : AndroidViewModel(application) {
    private val app = application as App
    val settings = app.settings
    val places = Places()

    var signedIn by mutableStateOf(app.account.exists())
        private set
    var busy by mutableStateOf(false)
        private set
    /** Something went wrong; shown once. */
    var message by mutableStateOf<String?>(null)
    var loaded by mutableStateOf(false)
        private set
    var songs by mutableStateOf<List<Song>>(emptyList())
        private set
    var playlists by mutableStateOf<List<SongList>>(emptyList())
        private set
    /** Lists that make themselves. */
    var home by mutableStateOf<Home?>(null)
        private set
    val byFile by derivedStateOf { songs.associateBy { it.file } }

    // What plays, as the service tells.
    private var player: MediaController? = null
    var current by mutableStateOf<String?>(null)
        private set
    val song by derivedStateOf { current?.let(byFile::get) }
    var playing by mutableStateOf(false)
        private set
    var waiting by mutableStateOf(false)
        private set
    var position by mutableLongStateOf(0)
        private set
    var shuffle by mutableStateOf(false)
        private set
    var repeat by mutableStateOf(Player.REPEAT_MODE_OFF)
        private set
    /** Files from here on, in the order they will play. */
    var queue by mutableStateOf<List<Int>>(emptyList())
        private set

    init {
        if (signedIn) {
            viewModelScope.launch {
                refresh()
                sync()
            }
        }
        viewModelScope.launch {
            while (true) {
                try {
                    if (settings.updates) askForUpdate()
                } catch (_: Failure) {
                    // Being offline is not worth a message; it is tried again later.
                }
                delay(UPDATE_INTERVAL_MS)
            }
        }
        val token = SessionToken(app, ComponentName(app, PlaybackService::class.java))
        val connecting = MediaController.Builder(app, token).buildAsync()
        connecting.addListener({
            player = runCatching { connecting.get() }.getOrNull()
            player?.let(::follow)
        }, MoreExecutors.directExecutor())
        viewModelScope.launch {
            while (true) {
                if (playing) position = player?.currentPosition ?: 0
                delay(250)
            }
        }
    }

    override fun onCleared() {
        player?.release()
    }

    private fun follow(player: MediaController) {
        val show = {
            current = player.currentMediaItem?.mediaId
            playing = player.isPlaying
            waiting = player.playWhenReady && player.playbackState == Player.STATE_BUFFERING
            position = player.currentPosition
            shuffle = player.shuffleModeEnabled
            repeat = player.repeatMode
        }
        player.addListener(object : Player.Listener {
            override fun onEvents(player: Player, events: Player.Events) {
                show()
                if (events.containsAny(
                        Player.EVENT_TIMELINE_CHANGED,
                        Player.EVENT_MEDIA_ITEM_TRANSITION,
                        Player.EVENT_SHUFFLE_MODE_ENABLED_CHANGED,
                    )
                ) {
                    showQueue()
                }
            }

            override fun onPlayerError(error: PlaybackException) {
                message = if (PlaybackService.unplayable(error)) "This phone cannot play “${song?.title}”"
                else "Cannot play this track: ${error.cause?.message ?: error.errorCodeName}"
            }
        })
        show()
        showQueue()
    }

    private fun showQueue() {
        val player = player ?: return
        val timeline = player.currentTimeline
        val places = mutableListOf<Int>()
        var place = player.currentMediaItemIndex
        while (!timeline.isEmpty && place != C.INDEX_UNSET && places.size < QUEUE_SHOWN) {
            places += place
            place = timeline.getNextWindowIndex(place, Player.REPEAT_MODE_OFF, shuffle)
        }
        queue = places
    }

    fun queued(place: Int): Song? {
        val player = player ?: return null
        if (place >= player.mediaItemCount) return null
        return byFile[player.getMediaItemAt(place).mediaId]
    }

    // The account

    fun create(userhash: String) = signIn { app.core.create(userhash) }

    fun join(code: String) = signIn {
        app.core.join(code)
        code.trim()
    }

    private fun signIn(connect: () -> String) {
        if (busy) return
        busy = true
        viewModelScope.launch {
            attempt { app.account.save(connect()) }?.let {
                refresh()
                signedIn = true
            }
            busy = false
        }
    }

    // The library

    private suspend fun refresh() {
        attempt { app.core.songs() to app.core.playlists() }?.let { (all, lists) ->
            songs = all
            playlists = lists
        }
        refreshHome()
        loaded = true
    }

    /** What was played since changes these lists. */
    suspend fun refreshHome() {
        attempt { app.core.home() }?.let { home = it }
    }

    suspend fun stats(span: Span): Stats? = attempt { app.core.stats(span) }

    suspend fun cacheUsed(): Long? = attempt { app.core.cacheUsed().toLong() }

    suspend fun clearCache() {
        attempt { app.core.trimCache(0uL, listOfNotNull(current)) }
        refresh()
    }

    fun known(files: List<String>): List<Song> = files.mapNotNull(byFile::get)

    var syncing by mutableStateOf(false)
        private set
    private var planned: Job? = null

    fun sync() {
        if (syncing) return
        syncing = true
        viewModelScope.launch {
            if (attempt { app.core.sync() } == true) refresh()
            syncing = false
        }
    }

    /** Changes the library here and, a little later, on the other devices. */
    private fun edit(change: () -> Unit) {
        viewModelScope.launch {
            attempt(change) ?: return@launch
            refresh()
            planned?.cancel()
            planned = viewModelScope.launch {
                delay(3000)
                while (syncing) delay(500)
                sync()
            }
        }
    }

    fun like(song: Song) = edit { app.core.setLiked(song.file, !song.liked) }

    fun addTo(list: SongList, song: Song) = edit { app.core.addToPlaylist(list.id, song.file) }

    fun removeFrom(list: SongList, song: Song) = edit { app.core.removeFromPlaylist(list.id, song.file) }

    fun createPlaylist(name: String) = edit { app.core.createPlaylist(name) }

    fun rename(list: SongList, name: String) = edit { app.core.renamePlaylist(list.id, name) }

    fun remove(list: SongList) = edit { app.core.removePlaylist(list.id) }

    fun addToNew(name: String, song: Song) = edit {
        app.core.addToPlaylist(app.core.createPlaylist(name), song.file)
    }

    suspend fun search(query: String): List<Song> =
        attempt { app.core.search(query) }?.mapNotNull(byFile::get).orEmpty()

    suspend fun lyrics(file: String, online: Boolean) = attempt { app.core.lyrics(file, online) }

    // New versions

    /** One that is newer than this. */
    var update by mutableStateOf<String?>(null)
        private set

    suspend fun askForUpdate(): String? = withContext(Dispatchers.IO) {
        app.core.newerVersion(BuildConfig.VERSION_NAME)
    }.also { update = it }

    // Playback

    fun play(list: List<Song>, start: Int) {
        val player = player ?: return
        player.setMediaItems(list.map(PlaybackService::item), start, 0)
        player.prepare()
        player.play()
    }

    fun playShuffled(list: List<Song>) {
        if (list.isEmpty()) return
        player?.shuffleModeEnabled = true
        play(list, list.indices.random())
    }

    fun playNext(song: Song) {
        val player = player ?: return
        if (player.mediaItemCount == 0) return play(listOf(song), 0)
        player.addMediaItem(player.currentMediaItemIndex + 1, PlaybackService.item(song))
    }

    fun enqueue(song: Song) {
        val player = player ?: return
        if (player.mediaItemCount == 0) return play(listOf(song), 0)
        player.addMediaItem(PlaybackService.item(song))
    }

    fun toggle() {
        val player = player ?: return
        if (player.playWhenReady && player.playbackState != Player.STATE_IDLE) return player.pause()
        // After an error it has to start loading again.
        if (player.playbackState == Player.STATE_IDLE) player.prepare()
        if (player.playbackState == Player.STATE_ENDED) player.seekToDefaultPosition(0)
        player.play()
    }

    fun next() = player?.seekToNext()

    fun previous() = player?.seekToPrevious()

    fun jump(place: Int) = player?.seekToDefaultPosition(place)

    fun seek(to: Long) {
        position = to
        player?.seekTo(to)
    }

    fun toggleShuffle() {
        player?.let { it.shuffleModeEnabled = !it.shuffleModeEnabled }
    }

    fun nextRepeat() {
        player?.let {
            it.repeatMode = when (it.repeatMode) {
                Player.REPEAT_MODE_OFF -> Player.REPEAT_MODE_ALL
                Player.REPEAT_MODE_ALL -> Player.REPEAT_MODE_ONE
                else -> Player.REPEAT_MODE_OFF
            }
        }
    }

    /** Off the main thread, with its failure told to the user. */
    private suspend fun <T : Any> attempt(work: () -> T): T? =
        withContext(Dispatchers.IO) { runCatching(work) }
            .onFailure { message = it.message?.replaceFirstChar(Char::uppercase) ?: it.toString() }
            .getOrNull()

    private companion object {
        const val QUEUE_SHOWN = 100
        const val UPDATE_INTERVAL_MS = 60 * 60 * 1000L
    }
}
