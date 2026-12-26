// この端末だけの設定。秘密の値は入れない（`KeyVault` に置く）。

package app.papermagi

import android.content.Context
import android.content.SharedPreferences
import androidx.core.content.edit
import org.json.JSONObject

/** 論文の保存先。 */
sealed interface Place {
    val name: String

    data class Folder(val path: String) : Place {
        override val name get() = path.trimEnd('/').substringAfterLast('/')
    }

    data class Drive(val clientId: String, val id: String, override val name: String) : Place
}

object Prefs {
    private lateinit var saved: SharedPreferences

    fun start(context: Context) {
        saved = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
    }

    private fun text(key: String) = saved.getString(key, null)
    private fun put(key: String, value: String?) = saved.edit { putString(key, value) }

    var language
        get() = text("language")
        set(v) = put("language", v)

    /** 配色（`light` か `dark`）。`null` は端末に合わせる。 */
    var theme
        get() = text("theme")
        set(v) = put("theme", v)

    /** 題名の訳文があっても、一覧に原文を出す。 */
    var titlesOriginal
        get() = saved.getBoolean("titles_original", false)
        set(v) = saved.edit { putBoolean("titles_original", v) }

    /** 抄録の訳文があっても、原文を出す。 */
    var abstractOriginal
        get() = saved.getBoolean("abstract_original", false)
        set(v) = saved.edit { putBoolean("abstract_original", v) }

    /** 左の欄の「すべて」の下を閉じているか。 */
    var scopesClosed
        get() = saved.getBoolean("scopes_closed", false)
        set(v) = saved.edit { putBoolean("scopes_closed", v) }

    /** ラベルの並び順。値は `core/src/cache.rs` の `LabelSort`。 */
    var labelSort
        get() = text("label_sort") ?: "manual"
        set(v) = put("label_sort", v)

    /** 左の欄で閉じているラベル。 */
    var closedLabels: Set<String>
        get() = saved.getStringSet("closed_labels", null).orEmpty().toSet()
        set(v) = saved.edit { putStringSet("closed_labels", v) }

    var clientId
        get() = text("client_id").orEmpty()
        set(v) = put("client_id", v)

    var citationStyle
        get() = text("citation_style") ?: "american-chemical-society"
        set(v) = put("citation_style", v)

    /** 前に見ていた画面。 */
    var lastView: JSONObject?
        get() = text("last_view")?.let { runCatching { JSONObject(it) }.getOrNull() }
        set(v) = put("last_view", v?.toString())

    /** 最後に開いた保存先。 */
    var place: Place?
        get() = text("place")?.let { text ->
            val j = JSONObject(text)
            if (j.has("path")) Place.Folder(j.getString("path"))
            else Place.Drive(j.getString("client_id"), j.getString("id"), j.getString("name"))
        }
        set(v) = put(
            "place",
            when (v) {
                null -> null
                is Place.Folder -> json("path" to v.path)
                is Place.Drive -> json("client_id" to v.clientId, "id" to v.id, "name" to v.name)
            }?.toString(),
        )
}
