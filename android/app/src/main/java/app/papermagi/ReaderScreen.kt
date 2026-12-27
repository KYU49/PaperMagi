// PDFの画面。

package app.papermagi

import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationState
import androidx.compose.animation.core.animateDecay
import androidx.compose.animation.core.tween
import androidx.compose.animation.splineBasedDecay
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.AwaitPointerEventScope
import androidx.compose.ui.input.pointer.PointerEventTimeoutCancellationException
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import org.json.JSONObject

private enum class Sheet { Notes, Outline }

@Composable
fun ReaderScreen(reader: Reader) {
    var searching by remember(reader) { mutableStateOf(false) }
    var sheet by remember(reader) { mutableStateOf<Sheet?>(null) }
    val endSearch = {
        searching = false
        reader.find("")
    }
    BackHandler(searching) { endSearch() }
    // ログインし直したら、開けなかったPDFを読み直す
    LaunchedEffect(Store.signedOut) { if (!Store.signedOut && reader.error != null) reader.load() }
    BackHandler(reader.selection != null) { reader.clearSelection() }
    Column(Modifier.fillMaxSize()) {
        if (searching) SearchTop(reader, endSearch) else TopBar(reader, { searching = true }) { sheet = it }
        SignedOut()
        Box(Modifier.weight(1f).fillMaxWidth().background(Desk).clipToBounds(), Alignment.Center) {
            val error = reader.error
            when {
                // 上に、ログインのボタンと一緒に出している
                error != null && Store.signedOut -> {}
                error != null -> Text(error, Modifier.padding(28.dp), color = Danger)
                reader.pdf == null -> CircularProgressIndicator()
                else -> {
                    Pages(reader)
                    Text(
                        "${reader.page} / ${reader.pdf?.pages?.size ?: 0}",
                        Modifier.align(Alignment.TopEnd).padding(10.dp)
                            .background(PageInk.copy(alpha = 0.6f), RoundedCornerShape(6.dp)).padding(8.dp, 3.dp),
                        color = PageWhite, style = MaterialTheme.typography.labelMedium,
                    )
                    if (reader.selection != null) SelectionMenu(reader, Modifier.align(Alignment.BottomCenter))
                }
            }
        }
    }
    when (sheet) {
        Sheet.Notes -> NoteList(reader) { sheet = null }
        Sheet.Outline -> OutlineList(reader) { sheet = null }
        null -> {}
    }
    reader.opened?.let { NoteSheet(reader, it) }
}

@Composable
private fun TopBar(reader: Reader, search: () -> Unit, show: (Sheet) -> Unit) = Bar {
    PicButton(R.drawable.ic_back, tr("drive.back")) { Store.back() }
    Box(Modifier.weight(1f))
    if (reader.pdf == null) return@Bar
    if (reader.translation != null) {
        val tip = tr(if (reader.showTranslation) "translate.original" else "translate.show")
        PicButton(R.drawable.ic_translate, tip, on = reader.showTranslation) { reader.toggleTranslation() }
    }
    val pick = { t: Tool ->
        reader.clearSelection()
        // もう一度押したら、やめる
        reader.tool = if (reader.tool == t) Tool.Read else t
    }
    PicButton(R.drawable.ic_area, tr("reader.tool_area"), on = reader.tool == Tool.Area) { pick(Tool.Area) }
    PicButton(R.drawable.ic_note, tr("reader.tool_note"), on = reader.tool == Tool.Pin) { pick(Tool.Pin) }
    PicButton(R.drawable.ic_search, tr("reader.search"), onClick = search)
    PicButton(R.drawable.ic_list, tr("reader.outline")) { show(Sheet.Outline) }
    PicButton(R.drawable.ic_notes, tr("reader.notes")) { show(Sheet.Notes) }
}

@Composable
private fun SearchTop(reader: Reader, close: () -> Unit) = Bar {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    PicButton(R.drawable.ic_back, tr("reader.close"), onClick = close)
    Field(
        reader.query, reader::find, Modifier.weight(1f).padding(vertical = 5.dp).focusRequester(focus),
        placeholder = tr("reader.search"), action = ImeAction.Search, error = reader.searchError != null,
        onDone = { reader.stepSearch(true) },
    )
    val n = reader.hits.size
    Text(
        if (reader.query.isBlank()) "" else "${if (n == 0) 0 else reader.hit + 1}/$n",
        Modifier.padding(start = 10.dp), color = Muted, style = MaterialTheme.typography.bodySmall,
    )
    PicButton(R.drawable.ic_chevron_up, tr("android.previous"), enabled = n > 0) { reader.stepSearch(false) }
    PicButton(R.drawable.ic_chevron_down, tr("android.next"), enabled = n > 0) { reader.stepSearch(true) }
}

/** 選んだ文字への操作。指で隠れないように、画面の下に出す。 */
@Composable
private fun SelectionMenu(reader: Reader, modifier: Modifier) = Surface(
    modifier.navigationBarsPadding().padding(14.dp), RoundedCornerShape(12.dp), Popover, shadowElevation = 6.dp,
) {
    Row(Modifier.padding(6.dp), verticalAlignment = Alignment.CenterVertically) {
        for (c in HIGHLIGHTS) Swatch(c, false) { reader.highlight(c, false) }
        PicButton(R.drawable.ic_notes, tr("note.highlight_and_write")) { reader.highlight(null, true) }
        PicButton(R.drawable.ic_copy, tr("note.copy")) {
            reader.selection?.let { Store.copy(it.text) }
            reader.clearSelection()
        }
    }
}

// ---- 注釈の一覧と目次 ----

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun NoteList(reader: Reader, close: () -> Unit) = ModalBottomSheet(close, containerColor = Popover) {
    val pages = reader.pdf?.pages ?: return@ModalBottomSheet
    LaunchedEffect(Unit) { Store.attempt { Store.loadDetail(reader.paper) } }
    val paper = Store.detail?.takeIf { it.id == reader.paper }
    val notes = reader.notes.filter { it.page in 1..pages.size }
        .map { it to (pages[it.page - 1].boxes(it).firstOrNull()?.top ?: 0f) }
        .sortedWith(compareBy({ it.first.page }, { it.second }))
    LazyColumn(Modifier.padding(horizontal = 20.dp).imePadding(), contentPadding = PaddingValues(bottom = 24.dp)) {
        if (paper != null) item {
            Memo(paper)
            FieldTitle(tr("reader.notes"), main = true)
        }
        if (notes.isEmpty()) item { Text(tr("android.no_notes"), color = Muted) }
        items(notes, { it.first.id }) { (a, _) ->
            NoteLine(a) {
                close()
                reader.show(a)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun OutlineList(reader: Reader, close: () -> Unit) = ModalBottomSheet(close, containerColor = Popover) {
    val outlined = reader.outline.isNotEmpty()
    var cited by remember { mutableStateOf(!outlined) }
    LaunchedEffect(cited) { if (cited) reader.loadReferences() }
    var shown by remember { mutableStateOf<Reference?>(null) }
    shown?.let { CitedPopup(it, { shown = null }, close) }
    Row(Modifier.padding(horizontal = 14.dp), Arrangement.spacedBy(8.dp)) {
        if (outlined) FilterChip(!cited, { cited = false }, { Text(tr("reader.outline")) })
        FilterChip(cited, { cited = true }, { Text(tr("reader.references")) })
    }
    LazyColumn(Modifier.fillMaxWidth().padding(horizontal = 10.dp)) {
        if (!cited) items(reader.outline) { o ->
            Choice(Modifier.padding(start = 14.dp * o.depth), onClick = {
                close()
                reader.goTo(o)
            }) {
                Text(o.title, Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis)
                o.page?.let { Text("${it + 1}", color = Muted, style = MaterialTheme.typography.bodySmall) }
            }
        } else {
            val found = reader.references
            if (found.isNullOrEmpty()) item {
                val text = tr(if (found == null) "reader.loading" else "reader.no_references")
                Text(text, Modifier.padding(14.dp), color = Muted)
            } else items(found) { r ->
                Choice(onClick = { shown = r }) {
                    r.label?.let { Text(it, Modifier.align(Alignment.Top), color = Muted) }
                    Text(r.text, Modifier.weight(1f), maxLines = 4, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

/** 引用文献の文献情報。取り込み済みなら、アプリの中で開ける。 */
@Composable
private fun CitedPopup(r: Reference, close: () -> Unit, closeList: () -> Unit) {
    val context = LocalContext.current
    var error by remember(r) { mutableStateOf<String?>(null) }
    LaunchedEffect(r) {
        try {
            r.cited = CitedPaper(Store.run("cited", "text" to r.text, "known" to r.cited?.biblio) as JSONObject)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = e.message
        }
    }
    val found = r.cited
    val biblio = found?.biblio
    val title = biblio?.text("title")?.ifEmpty { null }
    val browse = {
        context.show(found?.url ?: r.searchUrl)
        close()
    }
    val browser = tr(if (found?.url != null) "reader.open_in_browser" else "reader.search_scholar")
    val open = found?.paper?.let {
        {
            close()
            closeList()
            Store.openPaper(it)
        }
    }
    Ask(
        title ?: tr("reader.references"), close,
        ok = if (open != null) tr("reader.open_in_app") else browser,
        run = open ?: browse,
        cancel = if (open != null) browser else null,
        onCancel = browse,
    ) {
        if (title == null) Text(r.text)
        if (biblio == null) {
            Text(error ?: tr(if (found == null) "reader.cited_loading" else "reader.cited_none"), color = Muted)
            return@Ask
        }
        Text(authors(biblio), maxLines = 3, overflow = TextOverflow.Ellipsis)
        val year = biblio.optJSONObject("issued")?.let { " (${it.getInt("year")})" }.orEmpty()
        Text(journal(biblio) + year, color = Muted)
        biblio.text("abstract")?.let { Abstract(it, found.abstractTranslated) }
    }
}

/** 注釈1つの色とメモ。閉じると保存する。 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun NoteSheet(reader: Reader, id: String) {
    val a = reader.note(id)?.takeIf { !it.deleted } ?: run {
        reader.opened = null
        return
    }
    var text by remember(id) { mutableStateOf(a.text) }
    val scope = rememberCoroutineScope()
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val close = {
        reader.opened = null
        reader.saveText(id, text)
    }
    val slideOut: () -> Unit = {
        scope.launch {
            state.hide()
            close()
        }
    }
    ModalBottomSheet(close, sheetState = state, containerColor = Popover) {
        Column(Modifier.padding(horizontal = 18.dp).padding(bottom = 14.dp).imePadding(), Arrangement.spacedBy(8.dp)) {
            val quoted = a.kind.text("text").orEmpty()
            if (quoted.isNotBlank()) {
                Text(quoted, color = Muted, style = MaterialTheme.typography.bodySmall, maxLines = 4, overflow = TextOverflow.Ellipsis)
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                for (c in if (a.type == "area") COLORS.take(5) else HIGHLIGHTS) {
                    Swatch(c, a.color.equals(c, ignoreCase = true)) { reader.change(id, "color" to c) }
                }
                Box(Modifier.weight(1f))
                if (quoted.isNotBlank()) PicButton(R.drawable.ic_copy, tr("note.copy")) { Store.copy(quoted) }
                PicButton(R.drawable.ic_trash, tr("note.delete")) {
                    // まだ何も書いていないピンは、確認せずに消す
                    if (a.type == "pin" && text.isBlank()) {
                        reader.opened = null
                        reader.delete(id)
                    } else {
                        Store.popup = Popup.Confirm(tr("note.delete_title"), null, tr("note.delete")) {
                            reader.opened = null
                            reader.delete(id)
                        }
                    }
                }
            }
            val focus = remember { FocusRequester() }
            LaunchedEffect(id) { if (reader.fresh == id) focus.requestFocus() }
            Field(text, { text = it }, Modifier.heightIn(min = 90.dp).focusRequester(focus), tr("note.placeholder"), lines = 3)
            TextButton(slideOut, Modifier.align(Alignment.End)) { Text(tr("reader.close")) }
        }
    }
}

// ---- ページ ----

@Composable
private fun Pages(reader: Reader) {
    var size by remember { mutableStateOf(IntSize.Zero) }
    val density = LocalDensity.current
    val gap = with(density) { 8.dp.toPx() }
    LaunchedEffect(reader, size, reader.pdf == null) { reader.resize(size.width.toFloat(), size.height.toFloat(), gap) }
    val touch = remember(reader) { Touch(reader) }
    touch.scope = rememberCoroutineScope()
    touch.haptic = LocalHapticFeedback.current
    touch.density = density
    val writer = remember(reader) { TranslationWriter(Typeface.DEFAULT) }
    val description = tr("reader.tool_text")
    val accent = Accent
    val blink = remember(reader) { Animatable(0f) }
    LaunchedEffect(reader.flash) {
        blink.snapTo(0f)
        if (reader.flash == null) return@LaunchedEffect
        repeat(3) {
            blink.animateTo(0.35f, tween(300))
            blink.animateTo(0f, tween(300))
        }
        reader.flash = null
    }
    Canvas(
        Modifier.fillMaxSize().onSizeChanged { size = it }.semantics { contentDescription = description }
            .pointerInput(reader) { awaitEachGesture { with(touch) { gesture() } } },
    ) {
        val pdf = reader.pdf ?: return@Canvas
        for (i in reader.visible()) {
            if (i >= pdf.pages.size) continue
            val page = pdf.pages[i]
            val at = Offset(reader.pageLeft(i) - reader.left, reader.pageTop(i) - reader.top)
            val whole = Size(page.width * reader.scale, page.height * reader.scale)
            drawRect(PageWhite, at, whole)
            val image = reader.images[i]
            if (image != null) {
                drawImage(
                    image.bitmap.asImageBitmap(),
                    dstOffset = IntOffset(at.x.roundToInt(), at.y.roundToInt()),
                    dstSize = IntSize(whole.width.roundToInt(), whole.height.roundToInt()),
                    filterQuality = FilterQuality.Medium,
                )
            }
            val s = reader.scale
            fun DrawScope.fill(r: RectF, color: Color, mode: BlendMode = BlendMode.SrcOver) =
                drawRect(color, at + Offset(r.left * s, r.top * s), Size(r.width() * s, r.height() * s), blendMode = mode)
            // PDFに書き込んであるものは、画像に含まれている
            for (a in reader.notes) {
                if (a.page != i + 1 || image?.drawn?.get(a.id).equals(a.color, ignoreCase = true)) continue
                for (r in page.boxes(a)) when (a.type) {
                    "highlight" -> fill(r, hex(a.color), BlendMode.Multiply)
                    "area" -> drawRect(
                        hex(a.color), at + Offset(r.left * s, r.top * s), Size(r.width() * s, r.height() * s),
                        style = Stroke(1.5f * s),
                    )
                    else -> {
                        fill(r, hex(a.color))
                        drawRect(
                            PageInk, at + Offset(r.left * s, r.top * s), Size(r.width() * s, r.height() * s), style = Stroke(s),
                        )
                    }
                }
            }
            reader.translation?.let { t ->
                for ((n, p) in t.paragraphs.withIndex()) if (reader.translates(n)) for (part in p.parts) {
                    if (part.page == i + 1) with(writer) { write(page.toView(part.rect), part.text, p, t.heading, at, s) }
                }
            }
            fun DrawScope.frame(r: RectF, room: Float, draw: (Offset, Size) -> Unit) =
                draw(at + Offset(r.left * s - room, r.top * s - room), Size(r.width() * s + room * 2, r.height() * s + room * 2))
            // 内容を出している注釈
            reader.opened?.let(reader::note)?.takeIf { it.page == i + 1 && !it.deleted }?.let { a ->
                for (r in page.boxes(a)) frame(r, 2.dp.toPx()) { o, size -> drawRect(accent, o, size, style = Stroke(2.dp.toPx())) }
            }
            reader.flash?.takeIf { it.page == i }?.let { f ->
                for (r in f.boxes) frame(r, 3.dp.toPx()) { o, size -> drawRect(accent, o, size, blink.value) }
            }
            for ((n, h) in reader.hits.withIndex()) if (h.first == i) for (r in h.second) {
                fill(r, if (n == reader.hit) Color(0x80FF8C00) else Color(0x66FFE600))
            }
            reader.selection?.takeIf { it.page == i }?.let { sel ->
                for (r in sel.rects) fill(r, SelectionBlue.copy(alpha = 0.3f))
                for (p in touch.handles(sel)) drawCircle(SelectionBlue, 9.dp.toPx(), p)
            }
            reader.area?.takeIf { it.first == i }?.let { (_, r) ->
                fill(r, SelectionBlue.copy(alpha = 0.1f))
                drawRect(
                    SelectionBlue, at + Offset(r.left * s, r.top * s), Size(r.width() * s, r.height() * s),
                    style = Stroke(1.dp.toPx()),
                )
            }
        }
    }
}

/** 指の操作。1本で動かす、2本で拡大、長く押して文字を選ぶ、2回押して拡大。 */
private class Touch(private val reader: Reader) {
    lateinit var scope: CoroutineScope
    lateinit var haptic: androidx.compose.ui.hapticfeedback.HapticFeedback
    lateinit var density: androidx.compose.ui.unit.Density
    private var fling: Job? = null

    /** 選んだ範囲の両端の、つまみの位置（画面）。 */
    fun handles(s: Selection): List<Offset> {
        val x = reader.pageLeft(s.page) - reader.left
        val y = reader.pageTop(s.page) - reader.top
        val drop = with(density) { 9.dp.toPx() }
        val (first, last) = s.rects.first() to s.rects.last()
        return listOf(
            Offset(x + first.left * reader.scale - drop / 2, y + first.bottom * reader.scale + drop),
            Offset(x + last.right * reader.scale + drop / 2, y + last.bottom * reader.scale + drop),
        )
    }

    suspend fun AwaitPointerEventScope.gesture() {
        val down = awaitFirstDown()
        val moving = fling?.isActive == true
        fling?.cancel()
        down.consume()
        val at = down.position
        val handle = reader.selection?.let(::handles)?.map { (it - at).getDistance() }
        if (handle != null && handle.min() < 28.dp.toPx()) return dragHandle(handle[0] < handle[1])
        if (reader.tool == Tool.Area) return drawArea(at)

        val tracker = VelocityTracker().apply { addPosition(down.uptimeMillis, at) }
        var moved = false
        // 動かさずに押し続けたら、文字を選ぶ
        val up: PointerInputChange? = try {
            withTimeout(viewConfiguration.longPressTimeoutMillis) {
                while (true) {
                    val e = awaitPointerEvent()
                    val c = e.changes.first()
                    tracker.addPosition(c.uptimeMillis, c.position)
                    if (e.changes.size > 1 || (c.position - at).getDistance() > viewConfiguration.touchSlop) {
                        moved = true
                        return@withTimeout null
                    }
                    if (!c.pressed) return@withTimeout c
                }
                @Suppress("UNREACHABLE_CODE")
                null
            }
        } catch (_: PointerEventTimeoutCancellationException) {
            if (reader.tool == Tool.Read && !moving) return selectFrom(at)
            null
        }
        if (moved) return move(tracker)
        if (up == null || moving) return
        up.consume()
        val spot = reader.spot(at.x, at.y)
        if (reader.tool == Tool.Pin) {
            spot?.let(reader::addPin)
            return
        }
        if (reader.selection != null) return reader.clearSelection()
        // 注釈を押したときは、2回目を待たずに開く
        spot?.let(reader::noteAt)?.let {
            reader.opened = it.id
            return
        }
        val again = withTimeoutOrNull(viewConfiguration.doubleTapTimeoutMillis) { awaitFirstDown() }
        if (again == null) {
            spot?.let(reader::flipAt)
            return
        }
        again.consume()
        reader.toggleZoom(at.x, at.y)
        while (awaitPointerEvent().changes.any { it.pressed }) Unit
    }

    /** 指を動かしている間、動かすか拡大する。離したら、勢いで少し進む。 */
    private suspend fun AwaitPointerEventScope.move(tracker: VelocityTracker) {
        var pinched = false
        while (true) {
            val e = awaitPointerEvent()
            val pressed = e.changes.filter { it.pressed }
            if (pressed.size > 1) {
                pinched = true
                reader.pinching = true
                val center = e.calculateCentroid()
                if (center != Offset.Unspecified) reader.zoomBy(e.calculateZoom(), center.x, center.y)
            }
            val pan = e.calculatePan()
            if (pan != Offset.Zero) reader.scrollBy(-pan.x, -pan.y)
            e.changes.forEach {
                if (pressed.size == 1 && it.pressed) tracker.addPosition(it.uptimeMillis, it.position)
                if (it.positionChanged()) it.consume()
            }
            if (pressed.isEmpty()) break
        }
        reader.pinching = false
        if (pinched) return
        val v = tracker.calculateVelocity()
        fling = scope.launch {
            // 縦に読んでいるときに、横へ流れないようにする
            val sideways = abs(v.x) > abs(v.y) * 0.5f
            var before = Offset.Zero
            launch {
                AnimationState(0f, v.y).animateDecay(splineBasedDecay(this@Touch.density)) {
                    if (!reader.scrollBy(0f, before.y - value) && abs(value) > 1f) cancelAnimation()
                    before = before.copy(y = value)
                }
            }
            if (sideways) launch {
                AnimationState(0f, v.x).animateDecay(splineBasedDecay(this@Touch.density)) {
                    reader.scrollBy(before.x - value, 0f)
                    before = before.copy(x = value)
                }
            }
        }
    }

    private suspend fun AwaitPointerEventScope.selectFrom(at: Offset) {
        val spot = reader.spot(at.x, at.y)
        val word = scope.launch {
            if (spot != null && reader.selectWord(spot)) haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        }
        while (true) {
            val c = awaitPointerEvent().changes.first()
            c.consume()
            if (!c.pressed) break
            val far = (c.position - at).getDistance() > viewConfiguration.touchSlop
            // 押した位置より前に動かしたら、始まりの側を広げる
            if (word.isCompleted && far) {
                val back = c.position.y < at.y - 12.dp.toPx() || (abs(c.position.y - at.y) < 12.dp.toPx() && c.position.x < at.x)
                reader.extend(back, c.position.x, c.position.y)
            }
        }
        reader.finishExtend()
    }

    private suspend fun AwaitPointerEventScope.dragHandle(start: Boolean) {
        // つまみは文字の下にあるので、その分だけ上を指しているとみなす
        val lift = 18.dp.toPx()
        while (true) {
            val c = awaitPointerEvent().changes.first()
            c.consume()
            if (!c.pressed) break
            reader.extend(start, c.position.x, c.position.y - lift)
        }
        reader.finishExtend()
    }

    private suspend fun AwaitPointerEventScope.drawArea(at: Offset) {
        val from = reader.spot(at.x, at.y) ?: return
        val page = reader.pdf?.pages?.get(from.page) ?: return
        while (true) {
            val c = awaitPointerEvent().changes.first()
            c.consume()
            if (!c.pressed) break
            val to = reader.onPage(from.page, c.position.x, c.position.y)
            val (x, y) = to.x.coerceIn(0f, page.width) to to.y.coerceIn(0f, page.height)
            reader.area = from.page to RectF(min(from.x, x), min(from.y, y), max(from.x, x), max(from.y, y))
        }
        reader.addArea()
    }
}

/** 訳文を、原文の段落の位置に重ねて書く。Web版の `translation.tsx` と合わせる。 */
private class TranslationWriter(font: Typeface) {
    private val normal = font
    private val bold = Typeface.create(font, Typeface.BOLD)
    private class Fitted(val size: Float, val line: Float)

    private val fitted = HashMap<String, Fitted>()
    private val white = Paint().apply { color = PageWhite.toArgb() }

    private fun paint(size: Float, heading: Boolean) = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        textSize = size
        typeface = if (heading) bold else normal
        color = PageInk.toArgb()
    }

    private fun lay(text: String, paint: TextPaint, width: Int, line: Float): StaticLayout {
        val own = paint.fontMetrics.run { descent - ascent }
        return StaticLayout.Builder.obtain(text, 0, text.length, paint, max(width, 1))
            .setAlignment(Layout.Alignment.ALIGN_NORMAL).setIncludePad(false).setLineSpacing(line - own, 1f).build()
    }

    /** 枠に収まる、文字の大きさと行の高さ（pt）。 */
    private fun fit(text: String, r: RectF, max: Float, heading: Boolean, single: Boolean): Fitted {
        if (single) return min(max, r.height() * 0.95f).let { Fitted(it, it * LOW) }
        val least = max(max * 0.6f, 5f)
        var size = max
        fun count() = lay(text, paint(size * MEASURE, heading), (r.width() * MEASURE * 0.985f).toInt(), size * MEASURE * LOW).lineCount
        var lines = count()
        while (size > least && lines * size * LOW > r.height() + 2) {
            size -= 0.25f
            lines = count()
        }
        return Fitted(size, (r.height() / lines).coerceIn(size * LOW, size * HIGH))
    }

    fun DrawScope.write(r: RectF, text: String, p: Paragraph, heading: Float, at: Offset, scale: Float) {
        val large = p.size > heading
        // 1行の見出しは、右に空きがあるので折り返さない
        val single = p.parts.size == 1 && r.height() < 1.7f * p.size
        val f = fitted.getOrPut("$r$text") { fit(text, r, p.size, large, single) }
        val paint = paint(f.size * scale, large)
        val natural = if (single) paint.measureText(text) + 1 else 0f
        val width = max(r.width() * scale, natural)
        val layout = lay(text, paint, width.toInt() + 1, f.line * scale)
        drawContext.canvas.nativeCanvas.run {
            val (x, y) = at.x + r.left * scale to at.y + r.top * scale
            // 原文の文字が端からはみ出して見えないように、少し広げて隠す
            drawRect(x - scale, y - scale, x + width + scale, y + max(r.height() * scale, layout.height.toFloat()) + scale, white)
            save()
            translate(x, y)
            layout.draw(this)
            restore()
        }
    }

    private companion object {
        const val LOW = 1.4f
        const val HIGH = 1.75f
        /** 測るときの拡大率。小さい文字は、幅が丸められるため。 */
        const val MEASURE = 10
    }
}
