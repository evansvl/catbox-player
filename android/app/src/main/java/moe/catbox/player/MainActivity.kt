package moe.catbox.player

import android.Manifest
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.activity.viewModels
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.core.content.IntentCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val model: PlayerModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (App.instance.looks.view == null) App.instance.looks.load()
        setContent {
            PlayerTheme(model.current) {
                Backdrop(model.current) { Surface(Modifier.fillMaxSize(), color = Color.Transparent, contentColor = Look.text) { Screens(model) } }
            }
        }
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                while (true) {
                    model.look()
                    delay(LOOK_EVERY_MS)
                }
            }
        }
        if (savedInstanceState == null) take(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
    }

    override fun onStart() {
        super.onStart()
        App.instance.visible = true
        App.instance.offline.look()
    }

    override fun onStop() {
        App.instance.visible = false
        super.onStop()
    }

    /** Adds music that another app shares. */
    private fun take(intent: Intent) {
        // Opened again from the list of recent apps, it still has what was shared.
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        if (intent.action == Intent.ACTION_SEND && intent.type == "text/plain") {
            val link = intent.getStringExtra(Intent.EXTRA_TEXT)?.let(Fetch::linkIn)
            when {
                link == null -> model.message = "There is no link in this text"
                !model.signedIn -> model.message = "Connect to your library first, then share the link again"
                else -> {
                    model.playerOpen = false
                    model.places.open(Place.Import)
                    model.import.open(link)
                }
            }
            return
        }
        val files = when (intent.action) {
            Intent.ACTION_SEND ->
                listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE ->
                IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
            else -> return
        }
        if (model.signedIn) UploadService.start(this, files)
        else model.message = "Connect to your library first, then share the music again"
    }

    private companion object {
        const val LOOK_EVERY_MS = 5 * 60_000L
    }
}

@Composable
private fun Screens(model: PlayerModel) {
    val messages = remember { SnackbarHostState() }
    LaunchedEffect(model.message) {
        model.message?.let {
            messages.showSnackbar(it)
            model.message = null
        }
    }
    val uploads = App.instance.uploads
    LaunchedEffect(uploads.outcome) {
        uploads.outcome?.let {
            model.message = it
            uploads.outcome = null
        }
    }
    var side by rememberSaveable { mutableStateOf(Side.Cover) }
    Box {
        if (model.signedIn) {
            AskForNotifications()
            LibraryScreen(model) { shown ->
                side = shown
                model.playerOpen = true
            }
            AnimatedVisibility(
                model.playerOpen && model.song != null,
                enter = slideInVertically { it },
                exit = slideOutVertically { it },
            ) {
                BackHandler { model.playerOpen = false }
                PlayerScreen(model, side, { side = it }, close = { model.playerOpen = false }) { place ->
                    model.playerOpen = false
                    model.places.open(place)
                }
            }
        } else {
            SignInScreen(model)
        }
        SnackbarHost(messages, Modifier.align(Alignment.BottomCenter).safeDrawingPadding().padding(bottom = 76.dp))
    }
}

/** Without it the controls of the player are not shown outside the app. */
@Composable
private fun AskForNotifications() {
    if (Build.VERSION.SDK_INT < 33) return
    val ask = rememberLauncherForActivityResult(RequestPermission()) {}
    LaunchedEffect(Unit) { ask.launch(Manifest.permission.POST_NOTIFICATIONS) }
}
