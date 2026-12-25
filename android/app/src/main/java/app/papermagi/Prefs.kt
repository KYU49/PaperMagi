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

    var clientId
        get() = text("client_id").orEmpty()
        set(v) = put("client_id", v)

    var citationStyle
        get() = text("citation_style") ?: "american-chemical-society"
        set(v) = put("citation_style", v)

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
