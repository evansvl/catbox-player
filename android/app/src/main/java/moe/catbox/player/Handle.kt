package moe.catbox.player

import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

/** Drags a row of a list. `move` takes it one place down or, with -1, up, if there is one. */
@Composable
fun Handle(name: String, done: () -> Unit = {}, move: (Int) -> Boolean) {
    val finished by rememberUpdatedState(done)
    val moved by rememberUpdatedState(move)
    Box(
        Modifier.size(40.dp).semantics {
            customActions = listOf(
                CustomAccessibilityAction("Move up") { moved(-1).also { finished() } },
                CustomAccessibilityAction("Move down") { moved(1).also { finished() } },
            )
        }.pointerInput(Unit) {
            var left = 0f
            val row = ROW.toPx()
            detectVerticalDragGestures({ left = 0f }, { finished() }, { finished() }) { touch, by ->
                touch.consume()
                left += by
                if (left > row * 0.6f && moved(1)) left -= row
                else if (left < -row * 0.6f && moved(-1)) left += row
            }
        },
        Alignment.Center,
    ) { Icon(Icons.handle, "Move $name", Modifier.size(20.dp), Look.dim) }
}

/** About as high as the rows of all lists are. */
private val ROW = 60.dp
