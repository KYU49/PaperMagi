// Rustの部分から受け取るデータの形。`web/app/src/api.ts` と合わせる。

package app.papermagi

import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

fun json(vararg values: Pair<String, Any?>) = JSONObject().apply {
    for ((k, v) in values) put(k, if (v is Collection<*>) JSONArray(v) else v ?: JSONObject.NULL)
}

fun parse(text: String): Any? = JSONTokener(text).nextValue().takeUnless { it == JSONObject.NULL }

fun JSONObject.text(key: String): String? = if (isNull(key)) null else getString(key)
fun JSONObject.int(key: String): Int? = if (isNull(key)) null else getInt(key)
fun <T> JSONObject.list(key: String, make: (JSONObject) -> T): List<T> = optJSONArray(key)?.map(make).orEmpty()
fun JSONObject.texts(key: String): List<String> =
    optJSONArray(key)?.let { a -> List(a.length()) { a.getString(it) } }.orEmpty()

fun <T> JSONArray.map(make: (JSONObject) -> T): List<T> = List(length()) { make(getJSONObject(it)) }
fun JSONArray.floats() = FloatArray(length()) { getDouble(it).toFloat() }

data class Scope(val type: String, val value: String? = null) {
    fun json() = if (value == null) json("type" to type) else json("type" to type, "value" to value)
}

data class Row(
    val id: String,
    val title: String,
    /** 題名の訳文。デスクトップ版で訳したもの。 */
    val translated: String?,
    val authors: String,
    val year: Int?,
    val journal: String?,
    val marks: List<String>,
    val later: Boolean,
    val hasPdf: Boolean,
    val retracted: Boolean,
) {
    constructor(j: JSONObject) : this(
        j.getString("id"),
        j.getString("title"),
        j.text("title_ja"),
        j.getString("authors"),
        j.int("year"),
        j.text("container_title"),
        j.texts("mark_ids"),
        j.getBoolean("is_read_later"),
        j.getBoolean("has_pdf"),
        j.getBoolean("is_retracted"),
    )
}

data class Label(
    val id: String,
    val name: String,
    val parent: String?,
    val depth: Int,
    val path: String,
    val descendants: Int,
) {
    /** 画面に出す、上位のラベルも含めた名前。 */
    val shown get() = path.replace("/", " / ")

    constructor(j: JSONObject) : this(
        j.getString("id"),
        j.getString("name"),
        j.text("parent"),
        j.getInt("depth"),
        j.getString("path"),
        j.getJSONArray("descendants").length(),
    )
}

data class Mark(val id: String, val name: String, val shape: String, val color: String) {
    constructor(j: JSONObject) : this(
        j.getString("id"),
        j.getString("name"),
        j.getString("shape"),
        j.getString("color"),
    )
}

data class PaperFile(val id: String, val main: Boolean, val path: String) {
    val name get() = path.substringAfterLast('/')
}

/** PDF以外のファイル。 */
data class Attachment(val id: String, val path: String) {
    val name get() = path.substringAfterLast('/')
}

data class Paper(
    val id: String,
    val title: String,
    val titleTranslated: String?,
    val authors: String,
    /** 「雑誌 巻(号), ページ」。 */
    val journal: String,
    val issued: String,
    val retraction: Retraction?,
    val doi: String?,
    val pmid: String?,
    val abstract: String?,
    val abstractTranslated: String?,
    val keywords: List<String>,
    val labels: List<String>,
    val marks: List<String>,
    val later: Boolean,
    val memo: String,
    val files: List<PaperFile>,
    val others: List<Attachment>,
    val notes: List<Note>,
    val trashed: Boolean,
)

/** 重複していそうな論文の組。 */
data class Group(val ids: List<String>, val reasons: List<String>, val certain: Boolean) {
    constructor(j: JSONObject) : this(j.texts("ids"), j.texts("reasons"), j.getBoolean("certain"))
}

/** 重複の画面に出す、論文1件の内容。 */
data class Candidate(
    val id: String,
    val title: String,
    val authors: String,
    val source: String,
    val doi: String?,
    val labels: List<String>,
    val memo: String,
    val notes: Int,
    val pdfs: Int,
) {
    constructor(j: JSONObject) : this(
        j.getString("id"), j.getString("title"), j.getString("authors"), j.getString("source"), j.text("doi"),
        j.texts("labels"), j.getString("memo"), j.getInt("notes"), j.getInt("pdfs"),
    )
}

/** 撤回の知らせ。 */
data class Retraction(val doi: String?, val date: String?)

private fun date(d: JSONObject): String {
    val rest = listOfNotNull(d.int("month"), d.int("day")).map { "%02d".format(it) }
    return (listOf(d.getInt("year").toString()) + rest).joinToString("-")
}

fun authors(biblio: JSONObject) = biblio.list("authors") {
    it.text("literal") ?: listOfNotNull(it.text("family"), it.text("given")).joinToString(" ")
}.joinToString(", ")

/** 「雑誌 巻(号), ページ」。 */
fun journal(biblio: JSONObject) = buildString {
    append(biblio.text("container_title").orEmpty())
    biblio.text("volume")?.let { append(" $it") }
    biblio.text("issue")?.let { append("($it)") }
    biblio.text("page")?.let { append(", $it") }
}

fun paper(j: JSONObject): Paper {
    val p = j.getJSONObject("paper")
    val b = p.getJSONObject("biblio")
    val files = p.getJSONArray("files").map { it }.filter { it.isNull("deleted_at") }
    val others = p.optJSONArray("attachments")?.map { it }.orEmpty().filter { it.isNull("deleted_at") }
    return Paper(
        id = p.getString("id"),
        title = b.getString("title"),
        titleTranslated = j.text("title_ja"),
        authors = authors(b),
        journal = journal(b),
        issued = b.optJSONObject("issued")?.let(::date).orEmpty(),
        retraction = b.optJSONObject("retraction")?.let { Retraction(it.text("doi"), it.optJSONObject("date")?.let(::date)) },
        doi = b.text("doi"),
        pmid = b.text("pmid"),
        abstract = b.text("abstract"),
        abstractTranslated = j.text("abstract_ja"),
        keywords = b.texts("keywords"),
        labels = p.texts("label_ids"),
        marks = p.texts("mark_ids"),
        later = p.optBoolean("is_read_later"),
        memo = p.optJSONObject("memo")?.text("text").orEmpty(),
        files = files.map { PaperFile(it.getString("id"), it.getString("role") == "main", it.getString("path")) },
        others = others.map { Attachment(it.getString("id"), it.getString("path")) },
        notes = j.getJSONArray("notes").map(::Note),
        trashed = !p.isNull("deleted_at"),
    )
}

data class Duplicate(
    val token: Int,
    val file: String,
    val paper: String,
    val title: String,
    val inTrash: Boolean,
    val hasMain: Boolean,
) {
    constructor(j: JSONObject) : this(
        j.getInt("token"),
        j.getString("file"),
        j.getString("paper"),
        j.getString("title"),
        j.getBoolean("in_trash"),
        j.getBoolean("has_main"),
    )
}

/** 登録済みの論文に、足せる情報。 */
data class Fillable(val token: Int, val items: List<Pair<String, String>>) {
    constructor(j: JSONObject) : this(
        j.getInt("token"),
        j.getJSONArray("items").map { it.getString("title") to it.getString("fields") },
    )
}

/** PDFの注釈。知らない項目も残せるように、受け取ったJSONを持っておく。 */
class Note(val json: JSONObject) {
    val id: String = json.getString("id")
    val file: String = json.getString("file_id")
    /** 1から数える。 */
    val page: Int = json.getInt("page")
    val kind: JSONObject = json.getJSONObject("kind")
    val type: String = kind.getString("type")
    val color: String = json.getString("color")
    val text: String = json.text("note").orEmpty()
    val updated: String = json.getString("updated_at")
    val created: String = json.getString("created_at")
    val deleted: Boolean = !json.isNull("deleted_at")
    /** 付いていたPDFが、まだない。 */
    val waiting: Boolean = !deleted && !json.isNull("waiting_for")

    fun with(vararg changes: Pair<String, Any?>): Note {
        val copy = JSONObject(json.toString())
        // 値のない項目は、書かない決まり
        for ((k, v) in changes) if (v == null) copy.remove(k) else copy.put(k, v)
        return Note(copy)
    }
}
