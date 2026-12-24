package moe.catbox.player

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions

@Composable
fun SignInScreen(model: PlayerModel) {
    var new by remember { mutableStateOf(false) }
    // Not kept across restarts of the screen, as it is a password.
    val field = remember { TextFieldState() }
    val secret = field.text.toString()
    val submit = { if (new) model.create(secret) else model.join(secret) }
    val scan = rememberLauncherForActivityResult(ScanContract()) { result ->
        result.contents?.let(model::join)
    }
    Column(
        Modifier.fillMaxSize().safeDrawingPadding().verticalScroll(rememberScrollState())
            .padding(horizontal = 28.dp, vertical = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Image(painterResource(R.drawable.icon_picture), null, Modifier.size(104.dp))
        Spacer(Modifier.height(20.dp))
        Text(
            if (new) "Start a new library" else "Connect to your library",
            fontSize = 24.sp, fontWeight = FontWeight.SemiBold,
        )
        Spacer(Modifier.height(8.dp))
        Text(
            if (new) "Copy your userhash from catbox.moe → Manage Account."
            else "On your computer, open “Connect a device” in the player. Scan the code or type it in.",
            color = Look.dim, textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(28.dp))
        if (!new) {
            Button(
                {
                    scan.launch(
                        ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                            .setBeepEnabled(false).setOrientationLocked(false).setPrompt("")
                    )
                },
                Modifier.fillMaxWidth().height(52.dp), enabled = !model.busy,
            ) { Text("Scan the code") }
            Spacer(Modifier.height(16.dp))
        }
        OutlinedSecureTextField(
            field, Modifier.fillMaxWidth(),
            label = { Text(if (new) "Userhash" else "Pairing code") },
            keyboardOptions = KeyboardOptions(
                autoCorrectEnabled = false, keyboardType = KeyboardType.Password, imeAction = ImeAction.Done,
            ),
            onKeyboardAction = { if (secret.isNotBlank()) submit() },
        )
        Spacer(Modifier.height(12.dp))
        OutlinedButton(
            { submit() }, Modifier.fillMaxWidth().height(52.dp),
            enabled = secret.isNotBlank() && !model.busy,
        ) {
            if (model.busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            else Text(if (new) "Create" else "Connect")
        }
        Spacer(Modifier.height(20.dp))
        TextButton({ new = !new; field.clearText() }, enabled = !model.busy) {
            Text(if (new) "I already have a library" else "I have no library yet")
        }
    }
}
