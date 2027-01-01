package moe.catbox.player

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.os.PersistableBundle
import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Shows the pairing code, which is as good as the password. */
@Composable
fun ConnectScreen(model: PlayerModel) = Page("Connect a device", model.places::back) {
    val window = LocalActivity.current?.window
    // It stays out of pictures of the screen and of the list of recent apps.
    DisposableEffect(window) {
        window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        onDispose { window?.clearFlags(WindowManager.LayoutParams.FLAG_SECURE) }
    }
    val context = LocalContext.current
    var code by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) { code = withContext(Dispatchers.IO) { runCatching { App.instance.account.load() }.getOrNull() } }
    Text(
        "Scan the code with the other device, or paste it there. Treat it like a password: " +
            "whoever has it can change and delete your music.",
        Modifier.padding(4.dp, 0.dp, 4.dp, 20.dp), Look.dim,
    )
    val shown = code ?: return@Page
    Box(
        Modifier.align(Alignment.CenterHorizontally).widthIn(max = 320.dp).fillMaxWidth().aspectRatio(1f)
            .clip(rounded(26)).background(Color.White).padding(18.dp),
    ) {
        val picture = remember(shown) { squares(shown) }
        Image(picture.asImageBitmap(), "The code", Modifier.fillMaxSize(), filterQuality = FilterQuality.None)
    }
    Button({
        val clip = ClipData.newPlainText("Pairing code", shown)
        // Not shown by the keyboard or in the preview of the clipboard.
        clip.description.extras = PersistableBundle().apply {
            putBoolean(if (android.os.Build.VERSION.SDK_INT >= 33) ClipDescription.EXTRA_IS_SENSITIVE else "android.content.extra.IS_SENSITIVE", true)
        }
        (context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(clip)
    }, Modifier.align(Alignment.CenterHorizontally).padding(top = 20.dp)) {
        Text("Copy code", textAlign = TextAlign.Center)
    }
}

/** One pixel for each square of the code. */
private fun squares(text: String): Bitmap {
    val squares = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 0, 0)
    val pixels = IntArray(squares.width * squares.height) { at ->
        if (squares[at % squares.width, at / squares.width]) android.graphics.Color.BLACK else android.graphics.Color.WHITE
    }
    return Bitmap.createBitmap(pixels, squares.width, squares.height, Bitmap.Config.ARGB_8888)
}
