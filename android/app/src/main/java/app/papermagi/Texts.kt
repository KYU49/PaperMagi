// 表示する言語と文言。文言は `locales/` にあり、デスクトップ版やWeb版と共通。

package app.papermagi

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject
import uniffi.papermagi.setLanguage
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId
import java.util.Locale

object Texts {
    private var messages = mapOf<String, JSONObject>()
    private lateinit var context: Context

    /** 設定した言語。`null` は端末に合わせる。 */
    var chosen by mutableStateOf<String?>(null)
        private set
    var language by mutableStateOf("en")
        private set

    /** 選べる言語と、その言語での名前。 */
    val languages get() = messages.map { (id, m) -> id to m.getJSONObject("language").getString("name") }

    fun start(context: Context) {
        this.context = context
        val files = context.assets.list("locales").orEmpty().sorted()
        messages = files.associate { file ->
            val text = context.assets.open("locales/$file").bufferedReader().use { it.readText() }
            file.removeSuffix(".json") to JSONObject(text)
        }
        choose(Prefs.language)
    }

    fun choose(id: String?) {
        chosen = id
        Prefs.language = id
        language = id?.takeIf { it in messages } ?: ofDevice()
        setLanguage(language)
    }

    private fun ofDevice(): String {
        val own = Locale.getDefault()
        return when {
            own.language == "ja" -> "ja"
            own.language == "ko" -> "ko"
            // 繁体字の地域では、簡体字より英語のほうが読みやすいことが多い
            own.language == "zh" && own.script != "Hant" && own.country !in setOf("TW", "HK", "MO") -> "zh-CN"
            else -> "en"
        }
    }

    fun find(key: String): String {
        val (section, name) = key.split(".")
        for (id in listOf(language, "en")) {
            messages[id]?.optJSONObject(section)?.optString(name)?.ifEmpty { null }?.let { return it }
        }
        return key
    }
}

private val hole = Regex("""%\{(\w+)\}""")

/** 画面に出す文言。`key` は「区分.名前」。 */
fun tr(key: String, vararg values: Pair<String, Any?>): String {
    val given = values.toMap()
    return hole.replace(Texts.find(key)) { given[it.groupValues[1]]?.toString().orEmpty() }
}

/** 一覧に出す短い日付。 */
fun shortDate(at: String?): String {
    val time = runCatching { OffsetDateTime.parse(at) }.getOrNull() ?: return ""
    val day = time.atZoneSameInstant(ZoneId.systemDefault()).toLocalDate()
    val now = LocalDate.now()
    if (day == now) return tr("date.today")
    return tr(if (day.year == now.year) "date.this_year" else "date.other_year")
        .replace("%Y", day.year.toString())
        .replace("%-m", day.monthValue.toString())
        .replace("%-d", day.dayOfMonth.toString())
}
