package moe.catbox.player

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.catbox_mobile.Leveling
import uniffi.catbox_mobile.frequencies
import uniffi.catbox_mobile.presets

private const val MOST = 12f

private fun decibels(it: Float) = (if (it > 0) "+" else "") + "%.1f dB".format(it)

@kotlin.OptIn(ExperimentalLayoutApi::class)
@Composable
fun SoundScreen(model: PlayerModel) = Page("Sound", model.places::back) {
    val settings = App.instance.settings
    Group("Same loudness") {
        Row(Modifier.padding(14.dp, 8.dp), Arrangement.spacedBy(8.dp)) {
            listOf(Leveling.OFF to "Off", Leveling.TRACK to "By track", Leveling.ALBUM to "By album").forEach { (mode, name) ->
                Chip(name, settings.leveling == mode) { settings.leveling = mode }
            }
        }
        Text(
            "Songs play equally loud. By album, its songs keep their differences.",
            Modifier.padding(18.dp, 2.dp, 18.dp, 8.dp), Look.dim, fontSize = 13.sp,
        )
        if (settings.leveling != Leveling.OFF) Amount("Louder or quieter", settings.preamp, -MOST..MOST, ::decibels) {
            settings.preamp = it
        }
    }
    Group("Crossfade") {
        Amount(
            "Songs run into each other", settings.crossfade.toFloat(), 0f..12f,
            { if (it < 0.5f) "Off" else "${Math.round(it)} s" }, 11,
        ) { settings.crossfade = Math.round(it) }
        Text(
            "Songs that follow each other on an album are not mixed.",
            Modifier.padding(18.dp, 0.dp, 18.dp, 8.dp), Look.dim, fontSize = 13.sp,
        )
    }
    Group("Equalizer") {
        Choose("Use the equalizer", "Boosts make the rest quieter, so that nothing is distorted", settings.equalizer) {
            settings.equalizer = it
        }
        val all = remember { presets() }
        FlowRow(Modifier.padding(14.dp, 6.dp), Arrangement.spacedBy(8.dp), Arrangement.spacedBy(8.dp)) {
            all.forEach { preset ->
                Chip(preset.name, settings.equalizer && settings.bands == preset.gains) {
                    settings.bands = preset.gains
                    settings.equalizer = true
                }
            }
        }
        val names = remember { frequencies().map { if (it < 1000) "${it.toInt()}" else "${(it / 1000).toInt()}k" } }
        Row(Modifier.fillMaxWidth().padding(10.dp, 10.dp, 10.dp, 14.dp)) {
            names.forEachIndexed { i, name ->
                Band(name, settings.bands.getOrElse(i) { 0f }, settings.equalizer, Modifier.weight(1f)) { gain ->
                    settings.bands = List(names.size) { if (it == i) gain else settings.bands.getOrElse(it) { 0f } }
                    settings.equalizer = true
                }
            }
        }
    }
}

@Composable
private fun Band(name: String, gain: Float, on: Boolean, modifier: Modifier, change: (Float) -> Unit) = Column(
    modifier, horizontalAlignment = Alignment.CenterHorizontally,
) {
    val now by rememberUpdatedState(gain)
    val changed by rememberUpdatedState(change)
    Text("%+.0f".format(gain).let { if (gain == 0f) "0" else it }, color = Look.dim, fontSize = 11.sp, maxLines = 1)
    Canvas(
        Modifier.fillMaxWidth().height(170.dp).padding(vertical = 8.dp)
            .semantics {
                contentDescription = "$name Hz"
                progressBarRangeInfo = ProgressBarRangeInfo(gain, -MOST..MOST)
                setProgress { changed(it.coerceIn(-MOST, MOST)); true }
            }
            .pointerInput(Unit) {
                // From where it was, so that a touch alone changes nothing.
                var moved = 0f
                detectVerticalDragGestures(onDragStart = { moved = now }) { touch, by ->
                    touch.consume()
                    moved = (moved - by / size.height * 2 * MOST).coerceIn(-MOST, MOST)
                    // Half a decibel at a time.
                    val step = Math.round(moved * 2) / 2f
                    if (step != now) changed(step)
                }
            },
    ) {
        val color = if (on) Look.accent else Look.dim
        val place = center.y - gain / MOST * center.y
        drawLine(Look.raised, Offset(center.x, 0f), Offset(center.x, size.height), 4.dp.toPx(), StrokeCap.Round)
        drawLine(color, center, Offset(center.x, place), 4.dp.toPx(), StrokeCap.Round)
        drawCircle(if (on) Look.text else Look.dim, 8.dp.toPx(), Offset(center.x, place))
    }
    Text(name, color = Look.dim, fontSize = 11.sp, maxLines = 1)
}
