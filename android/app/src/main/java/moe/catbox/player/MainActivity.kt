package moe.catbox.player

import android.Manifest
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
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
import androidx.compose.ui.unit.dp

class MainActivity : ComponentActivity() {
    private val model: PlayerModel by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val dark = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
        enableEdgeToEdge(dark, dark)
        setContent {
            PlayerTheme {
                Surface(Modifier.fillMaxSize(), color = Look.background) { Screens(model) }
            }
        }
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
    var open by rememberSaveable { mutableStateOf(false) }
    var side by rememberSaveable { mutableStateOf(Side.Cover) }
    Box {
        if (model.signedIn) {
            AskForNotifications()
            LibraryScreen(model) { shown ->
                side = shown
                open = true
            }
            AnimatedVisibility(
                open && model.song != null,
                enter = slideInVertically { it },
                exit = slideOutVertically { it },
            ) {
                BackHandler { open = false }
                PlayerScreen(model, side, { side = it }, close = { open = false }) { place ->
                    open = false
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
