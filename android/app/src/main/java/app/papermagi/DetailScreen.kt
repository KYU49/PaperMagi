// 1つの論文の書誌情報、ラベル、メモ、ファイル。

package app.papermagi

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.delay

/** 入力が止まってから、メモを保存するまでの時間（ミリ秒）。 */
private const val MEMO_DELAY = 1500L

/** 削除したPDFが、ゴミ箱に残る日数。Google Driveでは、Googleのゴミ箱を使う。 */
private fun trashDays() = if (Store.place is Place.Drive) 30 else 7

@Composable
fun DetailScreen(id: String) {
    // PDFから戻ったときなどに、読み直す
    LaunchedEffect(id) { Store.attempt { Store.loadDetail(id) } }
    val paper = Store.detail?.takeIf { it.id == id }
    val trashed = Store.shown.type == "trash"
    Page("", {
        if (paper == null) return@Page
        if (!trashed) PicButton(R.drawable.ic_bookmark, tr("mark.change")) { Store.popup = Popup.MarksOf(listOf(id)) }
        PicButton(R.drawable.ic_quote, tr("cite.title")) { Store.open(Screen.Cite(listOf(id))) }
        PicButton(R.drawable.ic_pencil, tr("paper.edit")) { Store.open(Screen.Edit(id)) }
        if (trashed) {
            PicButton(R.drawable.ic_restore, tr("list.restore")) {
                Store.back()
                Store.change("restore", "ids" to listOf(id))
            }
        } else {
            PicButton(R.drawable.ic_trash, tr("paper.trash_file")) {
                Store.popup = Popup.Confirm(tr("list.to_trash", "n" to 1), paper.title, tr("paper.trash_file")) {
                    Store.back()
                    Store.toTrash(listOf(id))
                }
            }
        }
    }) {
        if (paper != null) Box(Modifier.background(Side)) {
            Scroll(PaddingValues(10.dp)) { Body(paper) }
        }
    }
}

/** 著者名。2行に収まらなければ、続きを畳んでおく。 */
@Composable
private fun Authors(id: String, names: String) {
    var open by remember(id) { mutableStateOf(false) }
    var long by remember(id) { mutableStateOf(false) }
    Row(
        Modifier.fillMaxWidth().padding(top = 8.dp).clickable(long) { open = !open },
        verticalAlignment = Alignment.Bottom,
    ) {
        Text(
            names, Modifier.weight(1f),
            maxLines = if (open) Int.MAX_VALUE else 2, overflow = TextOverflow.Ellipsis,
            // 全て出している間は、測っても分からない
            onTextLayout = { if (!open) long = it.hasVisualOverflow },
        )
        if (long) Pic(if (open) R.drawable.ic_chevron_up else R.drawable.ic_chevron_down, tint = Muted, size = 20.dp)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Body(p: Paper) {
    val context = LocalContext.current
    val named = p.files.any { !it.main }
    Card(top = 16.dp) {
        SelectionContainer { Text(p.title.ifBlank { tr("list.no_title") }, style = MaterialTheme.typography.titleLarge) }
        p.titleTranslated?.let { SelectionContainer { Text(it, Modifier.padding(top = 4.dp)) } }
        p.retraction?.let { r ->
            val text = if (r.date == null) tr("retraction.note") else tr("retraction.note_date", "date" to r.date)
            if (r.doi == null) Text(text, Modifier.padding(vertical = 4.dp), color = Danger)
            else Link(text, Danger) { context.show("https://doi.org/${r.doi}") }
        }
        Authors(p.id, p.authors)
        val rest = listOf(p.journal, p.issued).filter { it.isNotBlank() }
        if (rest.isNotEmpty()) Text(rest.joinToString("  "), color = Muted)
        p.doi?.let { Link("DOI $it") { context.show("https://doi.org/$it") } }
        p.pmid?.let { Link("PMID $it") { context.show("https://pubmed.ncbi.nlm.nih.gov/$it") } }
        if (p.marks.isNotEmpty() || p.later) {
            FlowRow(Modifier.padding(top = 10.dp), Arrangement.spacedBy(14.dp)) {
                for (m in Store.marks) if (m.id in p.marks) {
                    Row(Modifier, Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
                        MarkPic(m.shape, m.color)
                        Text(m.name, style = MaterialTheme.typography.bodySmall)
                    }
                }
                if (p.later) Row(Modifier, Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
                    Pic(R.drawable.ic_bookmark, tint = Muted, size = 16.dp)
                    Text(tr("scope.read_later"), style = MaterialTheme.typography.bodySmall)
                }
            }
        }
    }

    Card {
        val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) {
            Store.addFiles(p.id, it)
        }
        FieldTitle(tr("paper.files"), main = true) {
            PicButton(R.drawable.ic_plus, tr("paper.add_file"), tint = Muted) { pick.launch(arrayOf("*/*")) }
        }
        if (p.files.isEmpty()) Row(Modifier, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
            Text(tr("paper.no_pdf"), color = Muted)
            if (p.doi != null) Sub(tr("pdf.find")) { Store.findPdfs(listOf(p.id)) }
        }
        for (f in p.files) {
            val role = tr(if (f.main) "paper.main" else "paper.supporting").takeIf { named }
            val promote = { Store.change("make_main", "id" to p.id, "file" to f.id); Unit }.takeIf { !f.main }
            FileLine(f.name, role, { Store.openPdf(p, f) }, promote) {
                askTrash(tr("paper.trash_title"), f.name) { Store.change("delete_file", "id" to p.id, "file" to f.id) }
            }
        }
        for (f in p.others) FileLine(f.name, null, { Store.openAttachment(p.id, f) }, null) {
            askTrash(tr("paper.trash_other_title"), f.name) {
                Store.change("delete_attachment", "id" to p.id, "file" to f.id)
            }
        }
    }

    Card {
        FieldTitle(tr("label.title"), main = true)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (l in Store.labels) if (l.id in p.labels) {
                Surface(shape = RoundedCornerShape(8.dp), color = Hover) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(l.shown, Modifier.padding(start = 12.dp))
                        PicButton(R.drawable.ic_x, tr("label.remove"), tint = Muted) {
                            Store.popup = Popup.Confirm(tr("label.remove_title", "name" to l.shown), null, tr("label.remove")) {
                                Store.change("remove_label", "id" to p.id, "label" to l.id)
                            }
                        }
                    }
                }
            }
            Surface({ Store.popup = Popup.AddLabel(listOf(p.id)) }, shape = RoundedCornerShape(8.dp), color = Hover) {
                Box(Modifier.padding(13.dp)) { Pic(R.drawable.ic_plus, tr("label.add"), Muted) }
            }
        }
    }

    Card {
        Memo(p)

        val notes = p.notes.filter { a -> !a.deleted && a.text.isNotBlank() && p.files.any { it.id == a.file } }
        if (notes.isNotEmpty()) FieldTitle(tr("reader.notes"))
        for (a in notes.sortedWith(compareBy({ it.page }, { it.created }))) NoteLine(a) {
            val file = p.files.first { it.id == a.file }
            Store.openPdf(p, file)
            (Store.screens.last() as Screen.Pdf).reader.showWhenReady(a)
        }
        val waiting = p.notes.filter { it.waiting }
        if (waiting.isNotEmpty()) FieldTitle(tr("note.waiting")) {
            if (p.files.any { it.main }) Sub(tr("note.place")) { Store.attachWaiting(p.id) }
        }
        for (a in waiting.sortedWith(compareBy({ it.page }, { it.created }))) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) { NoteLine(a) }
                PicButton(R.drawable.ic_x, tr("note.delete"), tint = Muted) {
                    Store.popup = Popup.Confirm(tr("note.delete_title"), null, tr("note.delete")) {
                        Store.change("delete_waiting", "id" to p.id, "note" to a.id)
                    }
                }
            }
        }
    }

    if (p.abstract != null || p.keywords.isNotEmpty()) Card {
        p.abstract?.let { Abstract(it, p.abstractTranslated) }
        if (p.keywords.isNotEmpty()) {
            FieldTitle(tr("paper.keywords"), main = p.abstract == null)
            Text(p.keywords.joinToString(", "))
        }
    }
}

@Composable
fun Link(text: String, color: Color = Accent, onClick: () -> Unit) =
    Text(text, Modifier.clickable(onClick = onClick).padding(vertical = 4.dp), color = color, maxLines = 1, overflow = TextOverflow.Ellipsis)

@Composable
fun NoteLine(a: Note, onClick: (() -> Unit)? = null) = Row(
    Modifier.fillMaxWidth().clip(RoundedCornerShape(6.dp)).clickable(onClick != null) { onClick?.invoke() }.padding(vertical = 7.dp).height(IntrinsicSize.Min),
    Arrangement.spacedBy(10.dp),
) {
    Box(Modifier.width(4.dp).fillMaxHeight().background(hex(a.color), RoundedCornerShape(2.dp)))
    val quoted = a.kind.text("text")?.ifBlank { null } ?: if (a.waiting) tr("note.highlight") else ""
    Text(a.text.ifBlank { quoted }, Modifier.weight(1f), color = if (a.text.isBlank()) Muted else Ink, maxLines = 6, overflow = TextOverflow.Ellipsis)
    Text(a.page.toString(), color = Muted, style = MaterialTheme.typography.bodySmall)
}

private fun askTrash(title: String, name: String, run: () -> Unit) {
    val body = "$name\n${tr("web.trash_days", "n" to trashDays())}"
    Store.popup = Popup.Confirm(title, body, tr("paper.trash_file"), run)
}

@Composable
private fun FileLine(
    name: String,
    role: String?,
    onClick: () -> Unit,
    onMain: (() -> Unit)?,
    onTrash: () -> Unit,
) = Box(Modifier.padding(bottom = 6.dp)) {
    var menu by remember { mutableStateOf(false) }
    Choice(
        Modifier.background(Hover, RoundedCornerShape(8.dp)),
        padding = PaddingValues(14.dp, 13.dp),
        onLongClick = { menu = true },
        onClick = onClick,
    ) {
        Pic(R.drawable.ic_file, tint = Accent)
        role?.let { Text(it, color = Muted, maxLines = 1) }
        Text(name, Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
    DropdownMenu(menu, { menu = false }) {
        onMain?.let {
            Item(tr("paper.make_main")) {
                menu = false
                it()
            }
        }
        Item(tr("paper.trash_file")) {
            menu = false
            onTrash()
        }
    }
}

/** 論文全体のメモ。保存のボタンはなく、書くと自動で保存する。 */
@Composable
fun Memo(p: Paper) {
    var saved by remember(p.id) { mutableStateOf(p.memo) }
    var text by remember(p.id) { mutableStateOf(p.memo) }
    // 他の端末での変更。書きかけの文章は置き換えない
    LaunchedEffect(p.memo) {
        if (p.memo != saved && text.trim() == saved) {
            saved = p.memo
            text = p.memo
        }
    }
    val save by rememberUpdatedState {
        val next = text.trim()
        if (next != saved) {
            val before = saved
            saved = next
            Store.memoChanged(p.id, next)
            Store.scope.launchSaving({ Store.run("set_memo", "id" to p.id, "text" to next) }) { saved = before }
        }
    }
    LaunchedEffect(text) {
        delay(MEMO_DELAY)
        save()
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { save() }
    DisposableEffect(p.id) { onDispose { save() } }
    FieldTitle(tr("paper.memo"), main = true)
    Field(text, { text = it }, lines = 3)
}

/** 抄録。訳文があれば、原文と切り替えられる。 */
@Composable
fun Abstract(source: String, translated: String?) {
    var original by remember { mutableStateOf(Prefs.abstractOriginal) }
    if (translated == null) FieldTitle(tr("paper.abstract"), main = true)
    else FieldTitle(tr("paper.abstract"), main = true) {
        PicButton(R.drawable.ic_translate, tr(if (original) "translate.show" else "translate.original"), on = !original, tint = Muted) {
            original = !original
            Prefs.abstractOriginal = original
        }
    }
    SelectionContainer { Text(translated?.takeIf { !original } ?: source) }
}
