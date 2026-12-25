package app.papermagi

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.util.Log
import androidx.core.content.edit
import uniffi.papermagi.Vault
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * クライアントシークレットなどの保管庫。
 *
 * 暗号の鍵は端末のKeystoreの中にあり、取り出せない。保存するのは暗号にした文字だけ。
 */
class KeyVault(context: Context) : Vault {
    private val saved = context.getSharedPreferences("vault", Context.MODE_PRIVATE)

    @Synchronized
    private fun key(): SecretKey {
        val store = KeyStore.getInstance(STORE).apply { load(null) }
        (store.getKey(NAME, null) as SecretKey?)?.let { return it }
        val use = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val spec = KeyGenParameterSpec.Builder(NAME, use)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, STORE)
        return generator.apply { init(spec) }.generateKey()
    }

    // Rustから呼ばれるので、例外を外に出さない。読めなければ、入力し直してもらう
    override fun get(name: String): String? = try {
        saved.getString(name, null)?.let { text ->
            val (iv, data) = text.split(":").map { Base64.decode(it, Base64.NO_WRAP) }
            val cipher = Cipher.getInstance(CIPHER)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, iv))
            cipher.updateAAD(name.toByteArray())
            String(cipher.doFinal(data))
        }
    } catch (e: Exception) {
        Log.w("PaperMagi", "保管庫を読めません", e)
        null
    }

    override fun set(name: String, value: String?) {
        try {
            val text = value?.let {
                val cipher = Cipher.getInstance(CIPHER)
                cipher.init(Cipher.ENCRYPT_MODE, key())
                cipher.updateAAD(name.toByteArray())
                val data = cipher.doFinal(it.toByteArray())
                listOf(cipher.iv, data).joinToString(":") { b -> Base64.encodeToString(b, Base64.NO_WRAP) }
            }
            saved.edit(commit = true) { putString(name, text) }
        } catch (e: Exception) {
            Log.w("PaperMagi", "保管庫に書けません", e)
        }
    }

    private companion object {
        const val STORE = "AndroidKeyStore"
        const val NAME = "papermagi"
        const val CIPHER = "AES/GCM/NoPadding"
    }
}
