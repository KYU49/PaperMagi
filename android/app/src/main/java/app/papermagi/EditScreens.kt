// 書誌情報、引用、マークの画面。

package app.papermagi

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.fromHtml
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import org.json.JSONArray
import org.json.JSONObject

private val types = listOf(
    "article-journal" to "edit.type_journal",
    "article" to "edit.type_preprint",
    "paper-conference" to "edit.type_conference",
    "chapter" to "edit.type_chapter",
    "book" to "edit.type_book",
    "thesis" to "edit.type_thesis",
)

@Composable
fun EditScreen(id: String) {
    val form = remember(id) { mutableStateMapOf<String, String>() }
    var message by remember(id) { mutableStateOf<String?>(null) }
    var busy by remember(id) { mutableStateOf(false) }
    val fill = { j: JSONObject -> for (k in j.keys()) form[k] = j.getString(k) }
    LaunchedEffect(id) { Store.attempt { fill(Store.run("form", "id" to id) as JSONObject) } }
    val work = { f: suspend () -> Unit ->
        busy = true
        Store.launch {
            try {
                f()
                message = null
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // 直す必要があるときは、画面を開いたままにする
                message = reason(e)
            }
            busy = false
        }
        Unit
    }
    val value = { json(*form.toMap().toList().toTypedArray()) }
    Page(tr("edit.title"), {
        TextButton({
            work {
                Store.run("save_form", "id" to id, "form" to value())
                Store.back()
                Store.reload()
            }
        }, enabled = !busy && form.isNotEmpty()) { Text(tr("common.save")) }
    }) {
        message?.let { Text(it, Modifier.padding(18.dp, 10.dp), color = Danger) }
        if (form.isEmpty()) return@Page
        Scroll {
            TypePicker(form["csl_type"].orEmpty()) { form["csl_type"] = it }
            @Composable
            fun field(key: String, label: String, lines: Int = 1, search: Boolean = false) {
                FieldTitle(label)
                Field(form[key].orEmpty(), { form[key] = it }, lines = lines, ascii = search, trailing = if (search && form[key].orEmpty().isNotBlank()) {
                    {
                        // 番号が入っているときだけ、自動入力のボタンを出す
                        PicButton(R.drawable.ic_search, tr("edit.autofill", "name" to label), enabled = !busy) {
                            message = tr("import.fetching")
                            work { fill(Store.run("fetch_form", "form" to value(), "pmid" to (key == "pmid")) as JSONObject) }
                        }
                    }
                } else null)
            }
            field("title", tr("column.title"), 2)
            field("authors", tr("edit.authors"), 3)
            field("container_title", tr("column.journal"))
            field("container_title_short", tr("field.journal_short"))
            field("issued", tr("edit.issued"))
            field("volume", tr("edit.volume"))
            field("issue", tr("edit.issue"))
            field("page", tr("edit.page"))
            field("doi", "DOI", search = true)
            field("pmid", "PMID", search = true)
            field("publisher", tr("edit.publisher"))
            field("abstract_text", tr("paper.abstract"), 4)
            field("keywords", tr("paper.keywords"))
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TypePicker(now: String, choose: (String) -> Unit) = FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
    for ((type, name) in types) FilterChip(now == type, { choose(type) }, { Text(tr(name)) })
}

// ---- 引用 ----

private class Copyable(j: JSONObject) {
    val plain: String = j.getString("plain")
    val html: String = j.getString("html")
    val markdown: String = j.getString("markdown")
}

private class Cited(j: JSONObject) {
    /** 引用が番号で書かれているか。著者名と年で書く書式もある。 */
    val numeric = j.getBoolean("numeric")
    val citation = Copyable(j.getJSONObject("citation"))
    val references = Copyable(j.getJSONObject("references"))
}

@Composable
fun CiteScreen(ids: List<String>) {
    var styles by remember { mutableStateOf(listOf<Pair<String, String>>()) }
    var style by remember { mutableStateOf(Prefs.citationStyle) }
    var result by remember { mutableStateOf<Cited?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var retracted by remember { mutableStateOf(false) }
    LaunchedEffect(ids) {
        Store.attempt { retracted = ids.any { paper(Store.run("paper", "id" to it) as JSONObject).retraction != null } }
    }
    var choosing by remember { mutableStateOf(false) }
    val choose = { id: String ->
        style = id
        Prefs.citationStyle = id
        choosing = false
    }
    suspend fun loadStyles() {
        styles = (Store.run("styles") as JSONArray).map { it.getString("id") to it.getString("title") }
    }
    LaunchedEffect(Unit) { Store.attempt { loadStyles() } }
    LaunchedEffect(ids, style, Store.version) {
        result = null
        error = null
        try {
            result = Cited(Store.run("cite", "ids" to ids, "style" to style) as JSONObject)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = reason(e)
        }
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) Store.launch {
            val added = parse(Store.core!!.addStyle(Store.read(uri))) as JSONObject
            loadStyles()
            choose(added.getString("id"))
            Store.say(tr("cite.style_added", "name" to added.getString("title")))
        }
    }
    var waiting by remember { mutableStateOf("") }
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
        if (uri != null) Store.launch {
            Store.write(uri, waiting)
            Store.say(tr("cite.exported", "path" to uri.lastPathSegment.orEmpty().substringAfterLast('/').substringAfterLast(':')))
        }
    }

    Page(tr("cite.title")) {
        Scroll {
            Box {
                Sub(styles.find { it.first == style }?.second ?: style) { choosing = true }
                DropdownMenu(choosing, { choosing = false }, Modifier.heightIn(max = 480.dp)) {
                    for ((id, title) in styles) {
                        Item(title, if (id == style) ({ Pic(R.drawable.ic_check, tint = Accent) }) else null) { choose(id) }
                    }
                    Item(tr("cite.add_style"), { Pic(R.drawable.ic_plus) }) {
                        choosing = false
                        pick.launch(arrayOf("*/*"))
                    }
                }
            }
            if (retracted) Text(tr("retraction.cite"), Modifier.padding(top = 14.dp), color = Danger)
            error?.let { Text(it, Modifier.padding(vertical = 14.dp), color = Danger) }
            val r = result
            if (r == null) {
                if (error == null) Text(tr("common.working"), Modifier.padding(vertical = 14.dp), color = Muted)
                return@Scroll
            }
            Part(tr(if (r.numeric) "cite.number" else "cite.author_year"), r.citation)
            Part(tr("cite.references"), r.references)
            FieldTitle(tr("cite.export"))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (format in listOf("BibTeX", "RIS", "CSL-JSON")) Sub(format) {
                    Store.launch {
                        val f = Store.run("export", "ids" to ids, "format" to format) as JSONObject
                        waiting = f.getString("text")
                        save.launch("references.${f.getString("extension")}")
                    }
                }
            }
        }
    }
}

@Composable
private fun Part(title: String, text: Copyable) {
    FieldTitle(title)
    SelectionContainer { Text(remember(text) { AnnotatedString.fromHtml(text.html) }) }
    Row(Modifier.padding(top = 10.dp), Arrangement.spacedBy(8.dp)) {
        Main(tr("note.copy")) { Store.copy(text.plain, text.html) }
        Sub(tr("cite.markdown")) { Store.copy(text.markdown.trimEnd()) }
    }
}

// ---- マークの編集 ----

/** `original` は開いたときの名前。変えていなければ、言語に合わせて変わる名前のままにする。 */
private data class EditedMark(
    val id: String?,
    val name: String,
    val original: String,
    val shape: String,
    val color: String,
    val deleted: Boolean = false,
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun MarksScreen() {
    val list = remember {
        mutableStateListOf(*Store.marks.map { EditedMark(it.id, it.name, it.name, it.shape, it.color) }.toTypedArray())
    }
    var picking by remember { mutableStateOf<Int?>(null) }
    val used = Store.counts.optJSONObject("marks") ?: JSONObject()
    val save = {
        val rows = list.map { m ->
            val name = m.name.trim()
            json(
                "id" to m.id, "shape" to m.shape, "color" to m.color, "deleted" to m.deleted,
                // 空にされたら、元の名前のままにする
                "name" to name.takeIf { it.isNotEmpty() && it != m.original },
            )
        }
        Store.back()
        Store.change("update_marks", "rows" to rows)
        Unit
    }
    Page(tr("mark.edit"), { TextButton(save) { Text(tr("common.save")) } }) {
        Scroll {
            for ((i, m) in list.withIndex()) {
                if (m.deleted) continue
                Row(Modifier.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box {
                        Sub("") { picking = if (picking == i) null else i }
                        Box(Modifier.align(Alignment.Center)) { MarkPic(m.shape, m.color, 20.dp) }
                    }
                    Field(m.name, { list[i] = m.copy(name = it) }, Modifier.weight(1f).padding(start = 8.dp), tr("mark.name"))
                    PicButton(R.drawable.ic_trash, tr("mark.delete"), tint = Muted) {
                        val n = m.id?.let(used::optInt) ?: 0
                        if (n == 0) list[i] = m.copy(deleted = true)
                        else Store.popup = Popup.Confirm(tr("mark.delete"), "${m.name}  ${tr("mark.used", "n" to n)}", tr("label.delete")) {
                            list[i] = m.copy(deleted = true)
                        }
                    }
                }
                if (picking == i) {
                    FlowRow {
                        for (s in SHAPES) Box {
                            PicButton(R.drawable.ic_check, tr("mark.shape"), on = s == m.shape, tint = Color.Transparent) {
                                list[i] = m.copy(shape = s)
                            }
                            Box(Modifier.align(Alignment.Center)) { MarkPic(s, m.color, 20.dp) }
                        }
                    }
                    FlowRow(Modifier.padding(bottom = 8.dp)) {
                        for (c in COLORS) Swatch(c, c.equals(m.color, ignoreCase = true)) { list[i] = m.copy(color = c) }
                    }
                }
            }
            Sub(tr("mark.add"), Modifier.padding(top = 10.dp)) {
                // まだ使っていない形と色を選ぶ
                val n = list.count { !it.deleted }
                picking = list.size
                list += EditedMark(null, tr("mark.new"), "", SHAPES[n % SHAPES.size], COLORS[n % COLORS.size])
            }
        }
    }
}
