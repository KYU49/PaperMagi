// 画面の上に重ねて出す、確認と入力。

package app.papermagi

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

private fun close() {
    Store.popup = null
}

@Composable
fun Popups() {
    when (val p = Store.popup) {
        null -> {}
        is Popup.Confirm -> Ask(p.title, ::close, p.ok, {
            close()
            p.run()
        }) { p.body?.let { Text(it) } }
        is Popup.Duplicates -> Duplicates(p)
        is Popup.References -> References(p.list)
        is Popup.Identifiers -> Identifiers(p.text)
        is Popup.Links -> Links(p.list)
        is Popup.Problems -> Problems(p.list)
        is Popup.Merge -> Merge(p)
        is Popup.MarksOf -> MarksOf(p.ids)
        is Popup.AddLabel -> AddLabel(p.ids)
        is Popup.NameLabel -> NameLabel(p)
    }
}

@Composable
private fun Duplicates(p: Popup.Duplicates) {
    val d = p.list[0]
    var busy by remember(d.token) { mutableStateOf(false) }
    val resolve = { type: String ->
        busy = true
        val choice = if (type == "merge") json("type" to type, "paper" to d.paper) else json("type" to type)
        Store.launch {
            Store.attempt {
                val added = Store.run("resolve_duplicate", "token" to d.token, "choice" to choice) as Boolean
                if (!added) Store.say(tr("duplicate.same_pdf"))
            }
            val rest = p.list.drop(1)
            Store.popup = when {
                rest.isNotEmpty() -> Popup.Duplicates(rest, p.fillable)
                p.fillable.isNotEmpty() -> Popup.References(p.fillable)
                else -> null
            }
            Store.reload()
        }
        Unit
    }
    AlertDialog(
        // 追加するかどうかは、必ず選んでもらう
        onDismissRequest = {},
        title = { Text(tr("duplicate.title")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(6.dp)) {
                Text(tr("duplicate.incoming", "file" to d.file))
                Text(tr("duplicate.existing", "title" to d.title))
                if (d.inTrash) Text(tr("duplicate.in_trash"))
                if (p.list.size > 1) Text(tr("duplicate.remaining", "n" to p.list.size), color = Muted)
            }
        },
        confirmButton = {
            Column(Modifier.fillMaxWidth()) {
                Main(tr("duplicate.skip"), Modifier.fillMaxWidth(), !busy) { resolve("skip") }
                val attach = if (d.hasMain) "duplicate.attach" else "duplicate.attach_main"
                Sub(tr(attach), Modifier.fillMaxWidth(), !busy) { resolve("merge") }
                Sub(tr("duplicate.new"), Modifier.fillMaxWidth(), !busy) { resolve("new") }
            }
        },
    )
}

/** 登録済みの論文に、足りない情報を足すかどうか。 */
@Composable
private fun References(list: List<Fillable>) {
    val items = list.flatMap { it.items }
    val finish = { fill: Boolean ->
        close()
        Store.launch {
            var n = 0
            for (f in list) n += Store.run("fill_references", "token" to f.token, "fill" to fill) as Int
            if (fill) {
                Store.say(tr("references.done", "n" to n))
                Store.reload()
            }
        }
        Unit
    }
    Ask(
        tr("references.add_title"), { finish(false) }, tr("references.add"), { finish(true) },
        cancel = tr("references.skip"),
    ) {
        Text(tr("references.add_body"))
        for ((title, fields) in items.take(6)) Text(tr("references.add_item", "title" to title, "fields" to fields))
        if (items.size > 6) Text(tr("references.more", "n" to items.size - 6), color = Muted)
    }
}

@Composable
private fun Identifiers(given: String) {
    var text by remember { mutableStateOf(given) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Ask(tr("import.identifier"), ::close, tr("common.add"), {
        close()
        Store.addIdentifiers(text)
    }, text.isNotBlank()) {
        Field(text, { text = it }, Modifier.focusRequester(focus), tr("import.example"), lines = 4, ascii = true)
    }
}

/** 取得できなかったPDFを、ブラウザで開いてもらう。 */
@Composable
private fun Links(list: List<Pair<String, String>>) {
    val context = LocalContext.current
    Ask(tr("pdf.links_title"), ::close, tr("reader.close"), ::close, cancel = null) {
        Text(tr("pdf.links_body"))
        for ((title, url) in list) Link(title) { context.show(url) }
    }
}

@Composable
private fun Problems(list: List<String>) =
    Ask(tr("import.problems_title"), ::close, tr("reader.close"), ::close, cancel = null) {
        for (p in list) {
            Text(p, Modifier.padding(vertical = 6.dp))
            HorizontalDivider(color = Line)
        }
    }

/** 重複した論文を、1組ずつ確かめて統合する。 */
@Composable
private fun Merge(p: Popup.Merge) {
    var keep by remember(p) { mutableStateOf(p.keep) }
    var busy by remember(p) { mutableStateOf(false) }
    val group = p.groups.first()
    val rest = p.groups.drop(1)
    val step = { f: suspend () -> List<Group> ->
        busy = true
        Store.launch {
            try {
                Store.showGroup(f(), p.chosen)
            } catch (e: Exception) {
                close()
                throw e
            } finally {
                Store.reload()
            }
        }
        Unit
    }
    val certain = p.groups.count { it.certain }
    AlertDialog(
        onDismissRequest = ::close,
        title = { Text(tr("merge.title")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
                val names = mapOf(
                    "doi" to "merge.doi", "pmid" to "merge.pmid", "same_file" to "merge.same_file",
                    "same_content" to "merge.same_content", "title" to "merge.same_title",
                )
                if (rest.isNotEmpty()) Text(tr("merge.remaining", "n" to p.groups.size), color = Muted)
                if (group.reasons.isNotEmpty()) Text(group.reasons.mapNotNull { names[it] }.joinToString("  ") { tr(it) }, color = Muted)
                Text(tr("merge.keep"))
                for (c in p.papers) CandidateCard(
                    c, c.id == keep, { keep = c.id },
                    if (p.papers.size < 3 || p.chosen) null else ({
                        step {
                            val ids = group.ids - c.id
                            Store.run("keep_apart", "ids" to listOf(c.id), "others" to ids)
                            listOf(group.copy(ids = ids)) + rest
                        }
                    }),
                )
            }
        },
        confirmButton = {
            Column(Modifier.fillMaxWidth()) {
                Main(tr("merge.merge"), Modifier.fillMaxWidth(), !busy) {
                    step {
                        Store.run("merge", "keep" to keep, "others" to group.ids - keep)
                        Store.selected = emptySet()
                        rest
                    }
                }
                if (!p.chosen) Sub(tr("merge.apart"), Modifier.fillMaxWidth(), !busy) {
                    step {
                        Store.run("keep_apart", "ids" to group.ids, "others" to group.ids)
                        rest
                    }
                }
                if (certain > 1) Sub(tr("merge.certain", "n" to certain), Modifier.fillMaxWidth(), !busy) {
                    step {
                        val r = Store.run("merge_certain") as JSONObject
                        val error = r.text("error")
                        if (error != null) Store.fail(error) else Store.say(tr("merge.done", "n" to r.getInt("n")))
                        Store.duplicates()
                    }
                }
            }
        },
    )
}

@Composable
private fun CandidateCard(c: Candidate, on: Boolean, choose: () -> Unit, apart: (() -> Unit)?) = Surface(
    choose, Modifier.fillMaxWidth(), shape = RoundedCornerShape(8.dp), color = Popover,
    border = BorderStroke(if (on) 2.dp else 1.dp, if (on) Accent else Line),
) {
    Row {
        Column(Modifier.weight(1f).padding(12.dp)) {
            Text(c.title, fontWeight = FontWeight.Bold)
            Text(c.authors, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val counts = listOfNotNull(
                if (c.pdfs > 0) tr("merge.pdfs", "n" to c.pdfs) else null,
                if (c.notes > 0) tr("merge.notes", "n" to c.notes) else null,
            ) + c.labels.map { it.replace("/", " / ") }
            val facts = listOfNotNull(c.source, c.doi?.let { "DOI $it" }, counts.joinToString("  ")).filter { it.isNotBlank() }
            Text(facts.joinToString("\n"), color = Muted, style = MaterialTheme.typography.bodySmall)
            if (c.memo.isNotBlank()) Text(c.memo, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        if (apart != null) PicButton(R.drawable.ic_x, tr("merge.apart"), tint = Muted, onClick = apart)
    }
}

/** マークを付け外しする。続けて選べるように、開いたままにする。 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MarksOf(ids: List<String>) = ModalBottomSheet(::close, containerColor = Popover) {
    // 複数の論文を選んでいるときは、全部に付いている場合だけチェックを出す
    val now = ids.map { id ->
        val p = Store.detail?.takeIf { it.id == id }
        if (p != null) p.marks to p.later
        else Store.rows.find { it.id == id }.let { it?.marks.orEmpty() to (it?.later ?: false) }
    }
    Column(Modifier.padding(horizontal = 10.dp).navigationBarsPadding()) {
        for (m in Store.marks) {
            val on = now.all { m.id in it.first }
            Choice(onClick = { Store.change("set_mark", "ids" to ids, "mark" to m.id, "on" to !on) }) {
                MarkPic(m.shape, m.color, 18.dp)
                Text(m.name, Modifier.weight(1f))
                if (on) Pic(R.drawable.ic_check, tint = Accent)
            }
        }
        HorizontalDivider(Modifier.padding(vertical = 4.dp), color = Line)
        val later = now.all { it.second }
        Choice(onClick = { Store.change("set_read_later", "ids" to ids, "on" to !later) }) {
            Pic(R.drawable.ic_bookmark, tint = Muted, size = 18.dp)
            Text(tr("scope.read_later"), Modifier.weight(1f))
            if (later) Pic(R.drawable.ic_check, tint = Accent)
        }
        HorizontalDivider(Modifier.padding(vertical = 4.dp), color = Line)
        Choice(onClick = {
            close()
            Store.open(Screen.Marks)
        }) { Text(tr("mark.edit"), color = Muted) }
    }
}

/** 今あるラベルから選ぶか、新しい名前を入力する。 */
@Composable
private fun AddLabel(ids: List<String>) {
    var text by remember { mutableStateOf("") }
    val add = { path: String ->
        close()
        Store.change("add_label", "ids" to ids, "path" to path.trim())
        Unit
    }
    val own = Store.detail?.takeIf { listOf(it.id) == ids }?.labels.orEmpty()
    Ask(tr("label.add"), ::close, tr("common.add"), { add(text) }, text.isNotBlank()) {
        Field(text, { text = it }, placeholder = tr("label.placeholder"), onDone = { if (text.isNotBlank()) add(text) })
        for (l in Store.labels) {
            if (l.id in own || !l.path.contains(text.trim(), ignoreCase = true)) continue
            Choice(onClick = { add(l.path) }) { Text(l.shown, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        }
    }
}

@Composable
private fun NameLabel(p: Popup.NameLabel) {
    var text by remember { mutableStateOf(p.label?.name.orEmpty()) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val finish = {
        close()
        val name = text.trim()
        if (p.label != null) Store.change("rename_label", "id" to p.label.id, "name" to name)
        else Store.change("create_label", "parent" to p.parent, "name" to name)
        Unit
    }
    val title = tr(if (p.label != null) "label.rename" else "label.add")
    Ask(title, ::close, tr(if (p.label != null) "common.save" else "common.add"), finish, text.isNotBlank()) {
        Field(text, { text = it }, Modifier.focusRequester(focus), tr("label.new_placeholder"), onDone = {
            if (text.isNotBlank()) finish()
        })
    }
}
