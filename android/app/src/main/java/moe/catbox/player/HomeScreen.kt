package moe.catbox.player

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** A list to open, drawn with two of its covers. */
private class Card(
    val title: String,
    val hint: String,
    val files: List<String>,
    val place: Place,
    /** Whose cover is in front, if it is about somebody. */
    val artist: String? = null,
)

@Composable
fun HomeScreen(model: PlayerModel) {
    LaunchedEffect(model.current) { model.refreshHome() }
    val home = model.home ?: return
    val cards = listOf(
        Card("Recently added", "New in your library", home.recent, Place.List(Made.Recent)),
        Card("Rediscover", "Not heard for a month", home.forgotten, Place.List(Made.Forgotten)),
        Card("Most played", "You keep coming back", home.mostPlayed, Place.List(Made.MostPlayed)),
    ).filter { it.files.isNotEmpty() }
    val mixes = home.mixes.map { Card("${it.name} mix", "", it.files, Place.Mix(it.id), it.name) }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = 16.dp, bottom = 24.dp)) {
        model.update?.let { item { Update(it) } }
        item {
            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), Arrangement.SpaceEvenly) {
                Quick(Icons.history, "History", 0xFF27406B, 0xFFBBD2FF) { model.places.open(Place.List(Made.History)) }
                Quick(Icons.heartOutline, "Liked", 0xFF63304A, 0xFFFFC6DD) { model.places.open(Place.Liked) }
                Quick(Icons.trend, "Most played", 0xFF56400F, 0xFFFFD98A) {
                    model.places.open(Place.List(Made.MostPlayed))
                }
                Quick(Icons.shuffle, "Shuffle", 0xFF124A3A, 0xFF8FEBC8) { model.playShuffled(model.songs) }
            }
        }
        item { Cards(model, cards, Modifier.padding(top = 28.dp)) }
        if (mixes.isNotEmpty()) item {
            Column(Modifier.padding(20.dp, 32.dp, 20.dp, 16.dp)) {
                Text("Daily mixes", fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
                Text("Around the artists you like, new every day", color = Look.dim, fontSize = 14.sp)
            }
            Cards(model, mixes, Modifier)
        }
    }
}

@Composable
private fun Update(version: String) {
    val browser = LocalUriHandler.current
    Row(
        Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 22.dp).clip(RoundedCornerShape(22.dp))
            .background(Look.accent.copy(alpha = 0.16f)).clickable { browser.openUri(NEW_VERSION) }
            .padding(18.dp, 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("Version $version is out", Modifier.weight(1f), fontWeight = FontWeight.Medium)
        Text("Download", color = Look.accent, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun Quick(icon: ImageVector, name: String, back: Long, front: Long, click: () -> Unit) = Column(
    Modifier.clip(RoundedCornerShape(20.dp)).clickable(onClick = click).padding(8.dp, 6.dp),
    horizontalAlignment = Alignment.CenterHorizontally,
) {
    Box(Modifier.size(62.dp).background(Color(back), CircleShape), Alignment.Center) {
        Icon(icon, null, Modifier.size(28.dp), Color(front))
    }
    Text(name, Modifier.padding(top = 8.dp), fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1)
}

@Composable
private fun Cards(model: PlayerModel, cards: List<Card>, modifier: Modifier) = LazyRow(
    modifier, contentPadding = PaddingValues(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(14.dp),
) {
    items(cards, { it.title }) { card ->
        // Songs of one album look the same, so the second cover is of another.
        val songs = model.known(card.files)
            .sortedByDescending { song -> song.artists.any { it.equals(card.artist, ignoreCase = true) } }
            .distinctBy { it.place() }.take(2)
        val color = tint(songs.firstOrNull()?.file)
        val shape = RoundedCornerShape(28.dp)
        Box(
            Modifier.size(200.dp, 262.dp).clip(shape)
                .background(Brush.linearGradient(listOf(color, lerp(color, Look.background, 0.6f))))
                .border(1.dp, Look.text.copy(alpha = 0.1f), shape)
                .clickable { model.places.open(card.place) }
        ) {
            songs.getOrNull(1)?.let {
                Cover(it.file, Covers.TILE, 18.dp, Modifier.offset(20.dp, 24.dp).rotate(-9f).size(104.dp))
            }
            songs.getOrNull(0)?.let {
                val left = if (songs.size == 1) 42.dp else 64.dp
                Cover(it.file, Covers.TILE, 20.dp, Modifier.offset(left, 36.dp).rotate(8f).size(116.dp))
            }
            Column(Modifier.align(Alignment.BottomStart).padding(18.dp)) {
                if (card.hint != "") {
                    Text(card.hint, Modifier.padding(bottom = 2.dp), Look.text.copy(alpha = 0.7f), fontSize = 12.sp)
                }
                Text(
                    card.title, fontSize = 22.sp, lineHeight = 26.sp, fontWeight = FontWeight.SemiBold,
                    maxLines = 2, overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}
