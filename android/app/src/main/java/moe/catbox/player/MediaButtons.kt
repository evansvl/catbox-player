package moe.catbox.player

import android.content.Context
import android.content.Intent
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaButtonReceiver

/** The play button of headphones, when the player is not running. */
@OptIn(UnstableApi::class)
class MediaButtons : MediaButtonReceiver() {
    // The system expects sound from a service that is started this way.
    override fun shouldStartForegroundService(context: Context, intent: Intent) = SavedQueue(context).exists()
}
