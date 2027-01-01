package moe.catbox.player

import android.app.Application
import android.content.ComponentName
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.MoreExecutors
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.catbox_mobile.Failure
import uniffi.catbox_mobile.Home
import uniffi.catbox_mobile.Song
import uniffi.catbox_mobile.SongList
import uniffi.catbox_mobile.Span
import uniffi.catbox_mobile.Stats

/** A place in the queue and what is there. */
data class Queued(val place: Int, val file: String)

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
    var queue by mutableStateOf<List<Queued>>(emptyList())
        private set

    init {
        if (signedIn) viewModelScope.launch { refresh() }
        viewModelScope.launch {
            snapshotFlow { app.sync.changes }.drop(1).collect {
                if (!refresh()) return@collect
                // Other devices delete playlists too, and then there is less to keep here.
                val gone = settings.keptLists - playlists.map { it.id }.toSet()
                if (gone.isEmpty()) return@collect
                settings.keptLists -= gone
                attempt { app.trim(listOfNotNull(current)) }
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
        if (planned?.isActive == true) app.sync.soon()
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
        queue = places.map { Queued(it, player.getMediaItemAt(it).mediaId) }
    }

    fun song(queued: Queued): Song? = byFile[queued.file]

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
                app.offline.look()
            }
            busy = false
        }
    }

    // The library

    /** Returns whether the library could be read. */
    private suspend fun refresh(): Boolean {
        val read = attempt { app.core.songs() to app.core.playlists() }
        read?.let { (all, lists) ->
            songs = all
            playlists = lists
        }
        refreshHome()
        loaded = true
        return read != null
    }

    /** What was played since changes these lists. */
    suspend fun refreshHome() {
        attempt { app.core.home() }?.let { home = it }
    }

    suspend fun stats(span: Span): Stats? = attempt { app.core.stats(span) }

    suspend fun cacheUsed(): Long? = attempt { app.core.cacheUsed().toLong() }

    /** Keeps only as much music as the limit allows. */
    suspend fun stopOffline() {
        settings.offline = false
        attempt { app.trim(listOfNotNull(current)) }
        refresh()
    }

    /** Has the songs of a playlist play without internet, now and when there are more. */
    fun keep(list: SongList) {
        settings.keptLists += list.id
    }

    /** Deletes them, unless another playlist needs them. */
    fun stopKeeping(list: SongList) {
        settings.keptLists -= list.id
        if (settings.offline) return
        val others = settings.keptLists.toList()
        viewModelScope.launch {
            app.offline.afterPass {
                attempt {
                    app.core.forget(list.files - app.core.kept(others).files.toSet() - listOfNotNull(current).toSet())
                }
            }
        }
    }

    /** How many songs of a playlist are not on this phone. */
    suspend fun missing(list: SongList): Int? = attempt { app.core.kept(listOf(list.id)).missing.size }

    suspend fun clearCache() {
        // Or it would all come back.
        settings.offline = false
        settings.keptLists = emptySet()
        attempt { app.core.trimCache(0uL, listOfNotNull(current)) }
        refresh()
    }

    fun known(files: List<String>): List<Song> = files.mapNotNull(byFile::get)

    val syncing get() = app.sync.running
    /** Whether the user asked for it. */
    var pulled by mutableStateOf(false)
        private set
    /** Changes when the library does, whatever the reason. */
    val changes get() = app.sync.changes
    private var planned: Job? = null

    fun sync() {
        if (pulled) return
        pulled = true
        viewModelScope.launch {
            app.sync.now().onFailure(::tell)
            pulled = false
        }
    }

    /** Gets what the other devices did, quietly. */
    fun look() = app.sync.look()

    fun lookNow() = app.sync.look(0)

    /** Changes the library here and, a little later, on the other devices. */
    private fun edit(touched: List<SongList> = emptyList(), then: () -> Unit = {}, change: () -> Unit) {
        viewModelScope.launch {
            attempt(change) ?: return@launch
            app.sync.outdate(touched.filter { it.page != null }.map { it.id })
            refresh()
            then()
            planned?.cancel()
            planned = viewModelScope.launch {
                delay(3000)
                app.sync.now().onFailure {
                    tell(it)
                    app.sync.soon()
                }
            }
        }
    }

    private fun listsWith(songs: List<Song>) = playlists.filter { list -> songs.any { it.file in list.files } }

    fun like(song: Song) = like(listOf(song), !song.liked)

    fun like(songs: List<Song>, liked: Boolean) = edit { app.core.setLiked(songs.map { it.file }, liked) }

    fun addTo(list: SongList, songs: List<Song>) =
        edit(listOf(list), { lookFor(list) }) {
            app.core.addToPlaylist(list.id, songs.map { it.file })
        }

    fun removeFrom(list: SongList, songs: List<Song>) =
        edit(listOf(list), { lookFor(list) }) { app.core.removeFromPlaylist(list.id, songs.map { it.file }) }

    /** There is more to download, or less. */
    private fun lookFor(list: SongList) {
        if (list.id in settings.keptLists) app.offline.look()
    }

    /** Puts a song before another one, or at the end. */
    fun move(list: SongList, song: String, before: String?) = edit(listOf(list)) { app.core.moveInPlaylist(list.id, song, before) }

    fun edit(song: Song, title: String, artist: String, album: String, genre: String) = edit(listsWith(listOf(song))) {
        app.core.edit(song.file, title, artist, album, genre)
    }

    /** The files stay on catbox. */
    fun remove(songs: List<Song>) {
        val files = songs.map { it.file }
        player?.let { player ->
            for (i in player.mediaItemCount - 1 downTo 0) {
                if (player.getMediaItemAt(i).mediaId in files) player.removeMediaItem(i)
            }
        }
        edit(listsWith(songs)) { app.core.remove(files) }
    }

    /** What others need to listen to songs, as a text. */
    suspend fun links(songs: List<Song>): String? = attempt {
        songs.joinToString("\n") { song ->
            val name = listOf(song.artist, song.title).filter { it != "" }.joinToString(" — ")
            "$name\n${app.core.link(song.file)}"
        }
    }

    suspend fun link(song: Song): String? = attempt { app.core.link(song.file) }

    /** Makes the page of a playlist and returns its address. */
    suspend fun share(list: SongList): String? = viewModelScope.async {
        // Even if nobody waits for it any more, the page is there then.
        attempt { app.core.sharePlaylist(list.id) }?.also {
            refresh()
            app.sync.soon()
        }
    }.await()

    fun stopSharing(list: SongList) = edit { app.core.stopSharing(list.id) }

    val import = Import(viewModelScope)

    /** Whether the player covers the library. */
    var playerOpen by mutableStateOf(false)

    /** Songs chosen to do something with all of them. */
    val marked = mutableStateListOf<String>()

    fun mark(song: Song) {
        if (!marked.remove(song.file)) marked += song.file
    }

    /** Makes a playlist and shows what can go into it. */
    fun createPlaylist(name: String) {
        var id = ""
        edit(then = {
            places.open(Place.Playlist(id))
            places.open(Place.Fill(id))
        }) { id = app.core.createPlaylist(name) }
    }

    fun rename(list: SongList, name: String) = edit(listOf(list)) { app.core.renamePlaylist(list.id, name) }

    fun remove(list: SongList) = edit(then = { if (list.id in settings.keptLists) stopKeeping(list) }) {
        app.core.removePlaylist(list.id)
    }

    fun addToNew(name: String, songs: List<Song>) = edit {
        app.core.addToPlaylist(app.core.createPlaylist(name), songs.map { it.file })
    }

    suspend fun search(query: String): List<Song> =
        attempt { app.core.search(query) }?.mapNotNull(byFile::get).orEmpty()

    suspend fun lyrics(file: String, online: Boolean) = attempt { app.core.lyrics(file, online) }

    suspend fun findLyrics(query: String) = attempt { app.core.findLyrics(query) }

    suspend fun hasAddedLyrics(file: String) = attempt { app.core.hasAddedLyrics(file) } == true

    /** Changes when other lyrics were chosen. */
    var lyricsChosen by mutableIntStateOf(0)
        private set

    fun setLyrics(song: Song, text: String?) = edit {
        app.core.setLyrics(song.file, text)
        lyricsChosen++
    }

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

    @OptIn(UnstableApi::class)
    fun playNext(songs: List<Song>) {
        val player = player ?: return
        if (player.mediaItemCount == 0) return play(songs, 0)
        // Each goes right after the current one, so the first comes last.
        songs.asReversed().forEach {
            player.sendCustomCommand(PlaybackService.PLAY_NEXT, PlaybackService.item(it).toBundle())
        }
        message = if (songs.size == 1) "“${songs[0].title}” plays next" else "${count(songs.size, "song")} play next"
    }

    fun enqueue(songs: List<Song>) {
        val player = player ?: return
        if (player.mediaItemCount == 0) return play(songs, 0)
        player.addMediaItems(songs.map(PlaybackService::item))
        message = if (songs.size == 1) "“${songs[0].title}” is in the queue" else "${count(songs.size, "song")} are in the queue"
    }

    /** Takes a place out of the queue. */
    fun unqueue(queued: Queued) {
        val player = player ?: return
        // It may have changed since it was drawn.
        if (queued.place < player.mediaItemCount && player.getMediaItemAt(queued.place).mediaId == queued.file) {
            player.removeMediaItem(queued.place)
        }
    }

    /** Has one place of the queue play right after another. */
    @OptIn(UnstableApi::class)
    fun moveQueued(queued: Queued, after: Queued) {
        val places = Bundle().apply {
            putInt("place", queued.place)
            putInt("after", after.place)
        }
        player?.sendCustomCommand(PlaybackService.MOVE, places)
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
            .onFailure(::tell)
            .getOrNull()

    private fun tell(error: Throwable) {
        message = error.message?.replaceFirstChar(Char::uppercase) ?: error.toString()
    }

    private companion object {
        const val QUEUE_SHOWN = 100
        const val UPDATE_INTERVAL_MS = 60 * 60 * 1000L
    }
}
