// 最初の画面と、論文リスト。

package app.papermagi

import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInParent
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.launch
import org.json.JSONObject
import kotlin.math.roundToInt

/** 許可がなくなっていれば、開かずに最初の画面を出す。 */
fun canOpen(place: Place) = place is Place.Drive || Environment.isExternalStorageManager()

/** 端末の中のフォルダを選ぶ。先に、読み書きの許可をもらう。 */
@Composable
fun folderPicker(): () -> Unit {
    val context = LocalContext.current
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        val path = Store.pathOf(uri)
        if (path == null) Store.fail(tr("android.not_local"))
        else Store.launch { Store.load(Place.Folder(path)) }
    }
    val allow = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (Environment.isExternalStorageManager()) pick.launch(null)
    }
    var asking by remember { mutableStateOf(false) }
    if (asking) {
        Ask(tr("android.allow_title"), { asking = false }, tr("ai.open_settings"), {
            asking = false
            val own = Uri.fromParts("package", context.packageName, null)
            allow.launch(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, own))
        }) { Text(tr("android.allow_body")) }
    }
    return { if (Environment.isExternalStorageManager()) pick.launch(null) else asking = true }
}

@Composable
fun StartScreen() {
    val pick = folderPicker()
    val last = Store.place
    Box(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(28.dp), Alignment.Center) {
        if (Store.opening) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
                CircularProgressIndicator()
                Text(tr("folder.opening"), color = Muted)
            }
            return@Box
        }
        Column(Modifier.widthIn(max = 380.dp).verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
            Text("PaperMagi", fontSize = 28.sp, fontWeight = FontWeight.Bold)
            Text(tr("android.welcome"), color = Muted)
            Spacer(Modifier.padding(4.dp))
            if (last != null) {
                val name = tr(if (last is Place.Drive) "drive.open" else "web.reopen", "name" to last.name)
                Main(name, Modifier.fillMaxWidth()) {
                    if (canOpen(last)) Store.launch { reopen(last) } else pick()
                }
            }
            val connect = tr("drive.connect")
            if (last == null) Main(connect, Modifier.fillMaxWidth()) { Store.open(Screen.Drive) }
            else Sub(connect, Modifier.fillMaxWidth()) { Store.open(Screen.Drive) }
            Sub(tr("folder.choose"), Modifier.fillMaxWidth(), onClick = pick)
        }
    }
}

/** 前に開いた保存先を開く。ログインが切れていれば、先にログインする。 */
private suspend fun reopen(place: Place) {
    try {
        Store.load(place)
    } catch (e: Exception) {
        if (place !is Place.Drive || reason(e) !in setOf(tr("drive_error.expired"), tr("drive_error.invalid_grant"))) throw e
        if (signIn(place.clientId, null)) Store.load(place)
    }
}

@Composable
private fun scopeName(): String = Store.shown.let { s ->
    when (s.type) {
        "label" -> Store.labels.find { it.id == s.value }?.shown.orEmpty()
        "mark" -> Store.marks.find { it.id == s.value }?.name.orEmpty()
        else -> tr("scope.${s.type}")
    }
}

@Composable
fun HomeScreen() {
    val drawer = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()
    val close: () -> Unit = { scope.launch { drawer.close() } }
    BackHandler(drawer.isOpen, close)
    ModalNavigationDrawer(
        drawerState = drawer,
        drawerContent = {
            ModalDrawerSheet(Modifier.width(310.dp), drawerContainerColor = Side) {
                // 固定する行の位置を測りやすいように、余白とスクロールは外側に付ける
                val scroll = rememberScrollState()
                Box(Modifier.scrollbar(scroll).verticalScroll(scroll).padding(10.dp)) { Sidebar(scroll, close) }
            }
        },
    ) {
        Papers { scope.launch { drawer.open() } }
    }
}

// ---- 分類 ----

@Composable
private fun Sidebar(scroll: ScrollState, close: () -> Unit) {
    var closed by remember { mutableStateOf(Prefs.closedLabels) }
    var folded by remember { mutableStateOf(Prefs.scopesClosed) }
    val edge = with(LocalDensity.current) { 10.dp.roundToPx() }
    val counts = Store.counts
    val go = { s: Scope ->
        Store.choose(s)
        close()
    }
    Column {
        Text(Store.place?.name.orEmpty(), Modifier.padding(14.dp, 10.dp), fontWeight = FontWeight.Bold, fontSize = 17.sp)
        for (type in listOf("all", "read_later", "recently_added", "recently_read", "unsorted", "metadata_only", "retracted", "duplicates", "trash")) {
            // ないことが多いので、あるときだけ出す
            if (type in listOf("retracted", "duplicates") && counts.optInt(type) == 0 && Store.shown.type != type) continue
            // 開いているものは、畳んでも残す
            if (folded && type != "all" && Store.shown.type != type) continue
            val fold: @Composable () -> Unit = {
                val icon = if (folded) R.drawable.ic_chevron_right else R.drawable.ic_chevron_down
                PicButton(icon, tr("label.toggle"), Modifier.size(24.dp), tint = Muted) {
                    folded = !folded
                    Prefs.scopesClosed = folded
                }
            }
            Entry(tr("scope.$type"), counts.optInt(type), Store.shown.type == type, toggle = fold.takeIf { type == "all" }) {
                go(Scope(type))
            }
        }
        val marks = counts.optJSONObject("marks") ?: JSONObject()
        val labels = counts.optJSONObject("labels") ?: JSONObject()

        @Composable
        fun Labels(parent: String?, at: Pinning) {
            for (l in Store.labels) {
                if (l.parent != parent) continue
                Group(scroll, at, { unpin ->
                    LabelEntry(l, labels.optInt(l.id), l.id in closed, {
                        unpin()
                        closed = if (l.id in closed) closed - l.id else closed + l.id
                        Prefs.closedLabels = closed
                    }) {
                        go(Scope("label", l.id))
                    }
                }) { if (l.id !in closed) Labels(l.id, it) }
            }
        }
        val start = Pinning({ edge }, { 0 })
        Group(scroll, start, {
            Heading(tr("mark.title")) {
                PicButton(R.drawable.ic_pencil, tr("mark.edit"), tint = Muted) {
                    close()
                    Store.open(Screen.Marks)
                }
            }
        }) {
            for (m in Store.marks) {
                Entry(m.name, marks.optInt(m.id), Store.shown.value == m.id, { MarkPic(m.shape, m.color) }) {
                    go(Scope("mark", m.id))
                }
            }
        }
        Group(scroll, start, {
            Heading(tr("label.title")) {
                LabelSortButton()
                PicButton(R.drawable.ic_plus, tr("label.add"), tint = Muted) { Store.popup = Popup.NameLabel(null, null) }
            }
        }) { Labels(null, it) }
        HorizontalDivider(Modifier.padding(vertical = 10.dp), color = Line)
        Entry(tr("settings.title"), null, false, { Pic(R.drawable.ic_settings, tint = Muted, size = 18.dp) }) {
            close()
            Store.open(Screen.Settings)
        }
    }
}

/** 固定する位置を決めるもの。`top` は並びの始まりの位置、`above` はその上に固定される行の高さ。 */
private class Pinning(val top: () -> Int, val above: () -> Int)

/** 見出しと、その下にあるもの。見出しは、下にあるものが見えている間は上に固定する。 */
@Composable
private fun Group(
    scroll: ScrollState,
    at: Pinning,
    /** 固定した見出しを閉じるときは、先に `unpin` を呼ぶ。 */
    head: @Composable (unpin: () -> Unit) -> Unit,
    body: @Composable (Pinning) -> Unit,
) {
    var y by remember { mutableIntStateOf(0) }
    var height by remember { mutableIntStateOf(0) }
    var headHeight by remember { mutableIntStateOf(0) }
    val scope = rememberCoroutineScope()
    val inner = Pinning({ at.top() + y }, { at.above() + headHeight })
    val shift = {
        // 階層が深くても、ほかの行が見えなくならないようにする
        if (inner.above() > scroll.viewportSize / 2) 0
        else (scroll.value + at.above() - inner.top()).coerceIn(0, (height - headHeight).coerceAtLeast(0))
    }
    Column(Modifier.onPlaced { y = it.positionInParent().y.roundToInt() }.onSizeChanged { height = it.height }) {
        Box(
            Modifier.zIndex(1f).offset { IntOffset(0, shift()) }.background(Side).onSizeChanged { headHeight = it.height },
        ) {
            head {
                // 元の行が、ちょうどその位置に来るように戻す
                val home = inner.top() - at.above()
                if (shift() > 0) scope.launch { scroll.scrollTo(home) }
            }
        }
        body(inner)
    }
}

@Composable
private fun Heading(text: String, button: @Composable () -> Unit) = Row(
    Modifier.fillMaxWidth().padding(start = 14.dp, top = 10.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    Text(text, Modifier.weight(1f), color = Muted, fontWeight = FontWeight.Bold, style = MaterialTheme.typography.labelLarge)
    button()
}

@Composable
private fun Entry(
    name: String,
    count: Int?,
    on: Boolean,
    icon: (@Composable () -> Unit)? = null,
    toggle: (@Composable () -> Unit)? = null,
    onClick: () -> Unit,
) =
    Choice(on = on, onClick = onClick) {
        icon?.invoke()
        Text(name, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis)
        toggle?.invoke()
        if (count != null) Text(count.toString(), color = Muted, style = MaterialTheme.typography.bodySmall)
    }

@Composable
private fun LabelSortButton() = Box {
    var open by remember { mutableStateOf(false) }
    PicButton(R.drawable.ic_sort, tr("label.sort"), tint = Muted) { open = true }
    DropdownMenu(open, { open = false }) {
        for ((key, name) in listOf(
            "name" to "label.sort_name", "last_read" to "label.sort_read", "last_edited" to "label.sort_edited",
            "last_added" to "label.sort_added", "manual" to "label.sort_manual",
        )) {
            Item(tr(name), { if (Prefs.labelSort == key) Pic(R.drawable.ic_check, size = 18.dp) }) {
                open = false
                Prefs.labelSort = key
                Store.launch { Store.refreshState() }
            }
        }
    }
}

@Composable
private fun LabelEntry(l: Label, count: Int, closed: Boolean, toggle: () -> Unit, onClick: () -> Unit) = Box {
    var menu by remember { mutableStateOf(false) }
    val left = 14.dp + 16.dp * l.depth
    Choice(
        on = Store.shown.value == l.id,
        padding = PaddingValues(left, 4.dp, 14.dp, 4.dp),
        onLongClick = { menu = true },
        onClick = onClick,
    ) {
        Text(l.name, Modifier.weight(1f).padding(vertical = 7.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (l.descendants > 0) {
            val icon = if (closed) R.drawable.ic_chevron_right else R.drawable.ic_chevron_down
            PicButton(icon, tr("label.toggle"), tint = Muted, onClick = toggle)
        }
        Text(count.toString(), color = Muted, style = MaterialTheme.typography.bodySmall)
    }
    DropdownMenu(menu, { menu = false }) {
        Item(tr("label.add")) {
            menu = false
            Store.popup = Popup.NameLabel(null, l.id)
        }
        Item(tr("label.rename")) {
            menu = false
            Store.popup = Popup.NameLabel(l, null)
        }
        Item(tr("label.delete")) {
            menu = false
            val body = if (l.descendants > 0) tr("label.delete_children", "n" to l.descendants) else tr("label.delete_body")
            Store.popup = Popup.Confirm(tr("label.delete_title", "name" to l.shown), body, tr("label.delete")) {
                Store.change("delete_label", "id" to l.id)
            }
        }
    }
}

@Composable
fun Item(text: String, icon: (@Composable () -> Unit)? = null, onClick: () -> Unit) =
    DropdownMenuItem({ Text(text) }, onClick, leadingIcon = icon)

// ---- 一覧 ----

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Papers(openDrawer: () -> Unit) = Box(Modifier.fillMaxSize()) {
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    var original by remember { mutableStateOf(Prefs.titlesOriginal) }
    var refreshing by remember { mutableStateOf(false) }
    LaunchedEffect(Store.shown, Store.sort, Store.search) { list.scrollToItem(0) }
    BackHandler(Store.selected.isNotEmpty()) { Store.selected = emptySet() }
    Column {
        if (Store.selected.isEmpty()) SearchBar(openDrawer) else SelectionBar()
        SignedOut()
        Row(Modifier.background(Head).padding(start = 18.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            val everywhere = Store.search.isNotBlank() && Store.searchAll
            Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    if (everywhere) tr("scope.all") else scopeName(), Modifier.weight(1f, fill = false),
                    fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                Text(
                    tr("list.count", "n" to Store.rows.size), Modifier.padding(horizontal = 10.dp),
                    color = Muted, style = MaterialTheme.typography.bodySmall, maxLines = 1,
                )
            }
            if (Store.search.isNotBlank() && Store.shown.type != "all") {
                TextButton({ Store.toggleSearchAll() }) {
                    Text(tr(if (everywhere) "list.search_scope" else "list.search_all"), maxLines = 1)
                }
            }
            if (Store.shown.type == "duplicates" && Store.rows.isNotEmpty() && !everywhere) {
                TextButton({ Store.askMerge(emptyList()) }) { Text(tr("merge.merge"), maxLines = 1) }
            }
            if (Store.rows.any { it.translated != null }) {
                PicButton(
                    R.drawable.ic_translate, tr(if (original) "translate.titles" else "translate.titles_original"),
                    on = !original, tint = Muted,
                ) {
                    original = !original
                    Prefs.titlesOriginal = original
                }
            }
            SortButton()
        }
        HorizontalDivider(color = Line)
        PullToRefreshBox(refreshing, {
            refreshing = true
            scope.launch {
                Store.sync()
                refreshing = false
            }
        }, Modifier.fillMaxSize()) {
            LazyColumn(Modifier.fillMaxSize().scrollbar(list), list, PaddingValues(bottom = 110.dp)) {
                items(Store.rows, { it.id }) { PaperRow(it, original) }
                if (Store.rows.isEmpty()) item {
                    Box(Modifier.fillMaxWidth().padding(48.dp), Alignment.Center) {
                        val text = when {
                            Store.filling -> "folder.opening"
                            Store.search.isBlank() -> "list.empty"
                            else -> "list.not_found"
                        }
                        Text(tr(text), color = Muted)
                    }
                }
            }
        }
    }
    if (Store.selected.isEmpty() && Store.shown.type != "trash") {
        AddButton(Modifier.align(Alignment.BottomEnd).navigationBarsPadding().padding(20.dp))
    }
}

@Composable
private fun SearchBar(openDrawer: () -> Unit) = Bar {
    val focus = LocalFocusManager.current
    // 入力中の文字を、読み直した値で上書きしないように、この場所で持つ
    var text by remember(Store.shown) { mutableStateOf(Store.search) }
    PicButton(R.drawable.ic_menu, tr("android.menu"), onClick = openDrawer)
    Field(
        text, {
            text = it
            Store.find(it)
        },
        Modifier.weight(1f).padding(vertical = 5.dp),
        placeholder = tr("list.search"),
        action = ImeAction.Search,
        onDone = { focus.clearFocus() },
        trailing = {
            if (text.isNotEmpty()) PicButton(R.drawable.ic_x, tr("reader.close"), tint = Muted) {
                text = ""
                Store.find("")
            }
        },
    )
    Spacer(Modifier.width(10.dp))
}

@Composable
private fun SelectionBar() = Bar {
    val ids = Store.rows.map { it.id }.filter { it in Store.selected }
    val done = { Store.selected = emptySet() }
    PicButton(R.drawable.ic_x, tr("common.cancel"), onClick = done)
    Text(tr("list.count", "n" to ids.size), Modifier.weight(1f).padding(start = 4.dp), fontWeight = FontWeight.Bold)
    if (Store.shown.type == "trash") {
        PicButton(R.drawable.ic_restore, tr("list.restore")) {
            done()
            Store.change("restore", "ids" to ids)
        }
        PicButton(R.drawable.ic_trash, tr("list.purge")) {
            Store.popup = Popup.Confirm(tr("purge.title", "n" to ids.size), tr("purge.body"), tr("list.purge")) {
                done()
                Store.change("purge", "ids" to ids)
            }
        }
    } else {
        if (Store.shown.type == "metadata_only") PicButton(R.drawable.ic_file, tr("pdf.find")) {
            done()
            Store.findPdfs(ids)
        }
        if (ids.size > 1) PicButton(R.drawable.ic_merge, tr("merge.merge")) { Store.askMerge(ids) }
        PicButton(R.drawable.ic_bookmark, tr("mark.change")) { Store.popup = Popup.MarksOf(ids) }
        LabelButton(ids, done)
        PicButton(R.drawable.ic_quote, tr("cite.title")) { Store.open(Screen.Cite(ids)) }
        PicButton(R.drawable.ic_trash, tr("list.to_trash", "n" to ids.size)) {
            Store.popup = Popup.Confirm(tr("list.to_trash", "n" to ids.size), null, tr("paper.trash_file")) { Store.toTrash(ids) }
        }
    }
}

/** 選んだ論文のラベル。ラベルの一覧を見ているときは、そのラベルを外すこともできる。 */
@Composable
private fun LabelButton(ids: List<String>, done: () -> Unit) = Box {
    var open by remember { mutableStateOf(false) }
    val add = { Store.popup = Popup.AddLabel(ids) }
    val label = Store.labels.find { it.id == Store.shown.value }
    PicButton(R.drawable.ic_tag, tr("label.title")) { if (label == null) add() else open = true }
    if (label != null) DropdownMenu(open, { open = false }) {
        Item(tr("label.add")) {
            open = false
            add()
        }
        Item(tr("label.leave", "name" to label.name)) {
            open = false
            val body = if (label.descendants > 0) tr("label.remove_children") else null
            Store.popup = Popup.Confirm(tr("label.remove_title", "name" to label.shown), body, tr("label.remove")) {
                done()
                Store.change("leave_label", "ids" to ids, "label" to label.id)
            }
        }
    }
}

@Composable
private fun SortButton() = Box {
    var open by remember { mutableStateOf(false) }
    PicButton(R.drawable.ic_sort, tr("android.sort"), tint = Muted) { open = true }
    DropdownMenu(open, { open = false }) {
        val keys = listOf(
            "added_at" to "column.added", "last_read_at" to "column.opened", "title" to "column.title",
            "authors" to "column.authors", "year" to "column.year", "container_title" to "column.journal",
        )
        for ((key, name) in keys) {
            val now = Store.sort
            Item(tr(name), {
                if (now.key == key) Pic(if (now.ascending) R.drawable.ic_chevron_up else R.drawable.ic_chevron_down, size = 18.dp)
            }) {
                open = false
                Store.sortBy(key)
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun PaperRow(row: Row, original: Boolean) {
    val on = row.id in Store.selected
    val toggle = { Store.selected = if (on) Store.selected - row.id else Store.selected + row.id }
    Column(
        Modifier.fillMaxWidth().background(if (on) Selected else Base).combinedClickable(
            onLongClick = toggle,
            onClick = { if (Store.selected.isEmpty()) Store.openPaper(row.id) else toggle() },
        ),
    ) {
        Row(Modifier.padding(18.dp, 11.dp), Arrangement.spacedBy(10.dp)) {
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                Text(
                    row.translated?.takeIf { !original } ?: row.title.ifBlank { tr("list.no_title") }, maxLines = 3, overflow = TextOverflow.Ellipsis,
                    fontWeight = FontWeight.Medium, lineHeight = 21.sp,
                )
                val small = MaterialTheme.typography.bodySmall
                if (row.retracted) Text(tr("retraction.tag"), color = Danger, style = small)
                if (row.authors.isNotEmpty()) {
                    // 最後の著者は、途中で切れないように別の行に出す
                    val others = row.authors.substringBeforeLast(", ", "")
                    if (others.isNotEmpty()) Text(others, color = Muted, style = small, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(row.authors.substringAfterLast(", "), color = Muted, style = small, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                val rest = listOfNotNull(row.year?.toString(), row.journal, tr("paper.no_pdf").takeIf { !row.hasPdf })
                if (rest.isNotEmpty()) {
                    Text(rest.joinToString("  "), color = Muted, style = small, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            Box(Modifier.padding(top = 3.dp)) { MarkPics(row.marks, row.later) }
        }
        HorizontalDivider(color = Line)
    }
}

@Composable
private fun AddButton(modifier: Modifier) = Box(modifier) {
    var open by remember { mutableStateOf(false) }
    val files = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { Store.importFiles(it) }
    FloatingActionButton({ open = true }, shape = RoundedCornerShape(16.dp), containerColor = Accent, contentColor = Color.White) {
        Pic(R.drawable.ic_plus, tr("common.add"))
    }
    DropdownMenu(open, { open = false }) {
        Item(tr("import.files"), { Pic(R.drawable.ic_file, size = 18.dp) }) {
            open = false
            // 文献ファイルの種類は、アプリによって付け方が違うので絞らない
            files.launch(arrayOf("*/*"))
        }
        Item(tr("import.identifier"), { Pic(R.drawable.ic_search, size = 18.dp) }) {
            open = false
            Store.popup = Popup.Identifiers()
        }
    }
}
