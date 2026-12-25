package app.papermagi

import android.app.Application
import uniffi.papermagi.prepare
import uniffi.papermagi.setEnvironment

class PaperMagi : Application() {
    override fun onCreate() {
        super.onCreate()
        useProxy()
        if (BuildConfig.DEBUG) useFakeGoogle()
        Prefs.start(this)
        Texts.start(this)
        prepare(KeyVault(this))
        Store.start(this)
    }

    /** Wi-Fiに設定してあるプロキシを、Rustの部分にも使わせる。 */
    private fun useProxy() {
        for (scheme in listOf("http", "https")) {
            val host = System.getProperty("$scheme.proxyHost")?.ifBlank { null } ?: continue
            val port = System.getProperty("$scheme.proxyPort") ?: "80"
            setEnvironment("${scheme}_proxy", "http://$host:$port")
        }
    }

    /** `adb shell setprop debug.papermagi.google http://127.0.0.1:8790` で、模擬のGoogleにつなぐ。 */
    private fun useFakeGoogle() {
        val process = Runtime.getRuntime().exec(arrayOf("getprop", "debug.papermagi.google"))
        val url = process.inputStream.bufferedReader().readText().trim()
        if (url.isNotEmpty()) setEnvironment("PAPERMAGI_GOOGLE", url)
    }
}
