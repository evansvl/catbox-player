package moe.catbox.player

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import android.os.SystemClock
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.collectLatest

/** When the music should stop by itself. */
sealed interface Sleep {
    data object AfterTrack : Sleep
    /** `minutes` is what was chosen, `at` the time since the phone was started. */
    data class At(val minutes: Int, val at: Long) : Sleep
}

private const val FADE_MS = 15_000L

/** Waits for the time to come, for as long as the service lives. */
suspend fun MutableStateFlow<Sleep?>.follow(afterTrack: (Boolean) -> Unit, fade: (Float) -> Unit, stop: () -> Unit) =
    collectLatest { plan ->
        afterTrack(plan == Sleep.AfterTrack)
        fade(1f)
        if (plan !is Sleep.At) return@collectLatest
        while (true) {
            val left = plan.at - SystemClock.elapsedRealtime()
            if (left <= 0) break
            if (left < FADE_MS) fade(left.toFloat() / FADE_MS)
            delay(if (left < FADE_MS) 100 else (left - FADE_MS).coerceAtMost(1_000))
        }
        stop()
        // Takes the volume back.
        value = null
    }

@Composable
fun SleepDialog(close: () -> Unit) {
    val plan = App.instance.sleep
    val now by plan.collectAsState()
    AlertDialog(
        close,
        confirmButton = { TextButton(close) { Text("Cancel") } },
        title = { Text("Sleep timer") },
        text = {
            Column {
                @Composable
                fun choice(name: String, on: Boolean, wanted: () -> Sleep?) {
                    val choose = { plan.value = wanted(); close() }
                    Row(
                        Modifier.fillMaxWidth().clip(Look.pill).selectable(on, onClick = choose),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(on, choose)
                        Text(name)
                    }
                }
                choice("Off", now == null) { null }
                listOf(15, 30, 45, 60, 90).forEach { minutes ->
                    choice("In $minutes minutes", (now as? Sleep.At)?.minutes == minutes) {
                        Sleep.At(minutes, SystemClock.elapsedRealtime() + minutes * 60_000L)
                    }
                }
                choice("At the end of the track", now == Sleep.AfterTrack) { Sleep.AfterTrack }
            }
        },
        containerColor = Look.bar,
    )
}
