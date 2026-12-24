package moe.catbox.player

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import androidx.core.content.edit
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Keeps the pairing code, encrypted with a key that never leaves the phone's keystore. */
class AccountStore(context: Context) {
    private val settings = context.getSharedPreferences("account", Context.MODE_PRIVATE)

    fun exists() = settings.contains(CODE)

    fun save(code: String) {
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val sealed = cipher.iv + cipher.doFinal(code.toByteArray())
        settings.edit(commit = true) { putString(CODE, Base64.encodeToString(sealed, Base64.NO_WRAP)) }
    }

    /** Null as well if the key is gone; then the code has to be entered again. */
    fun load(): String? = runCatching {
        val sealed = Base64.decode(settings.getString(CODE, null) ?: return null, Base64.NO_WRAP)
        val cipher = Cipher.getInstance(CIPHER)
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, sealed, 0, IV))
        String(cipher.doFinal(sealed, IV, sealed.size - IV))
    }.getOrNull()

    private fun key(): SecretKey {
        val store = KeyStore.getInstance(STORE).apply { load(null) }
        (store.getKey(KEY, null) as SecretKey?)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE)
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        generator.init(
            KeyGenParameterSpec.Builder(KEY, purposes)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build()
        )
        return generator.generateKey()
    }

    private companion object {
        const val STORE = "AndroidKeyStore"
        const val KEY = "account"
        const val CODE = "code"
        const val CIPHER = "AES/GCM/NoPadding"
        const val IV = 12
    }
}
