// 開いているPDF1つの状態と操作。画面は `ReaderScreen.kt` が描く。
// 注釈を書き込む時機などは、Web版の `web/app/src/reader/reader.ts` と合わせる。

package app.papermagi

import android.graphics.Bitmap
import android.graphics.RectF
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.nio.ByteBuffer
import java.time.Instant
import java.time.temporal.ChronoUnit
import java.util.UUID
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

private const val WRITE_DELAY = 1500L
private const val REWRITE_DELAY = 200L
private const val SAVE_DELAY = 1200L
/** ページの画像の幅の上限（画素）。大きくするほど、拡大したときにきれいになるが、メモリを使う。 */
private const val MAX_WIDTH = 3000
const val MAX_ZOOM = 6f
/** ピンの大きさ（pt）。coreの `annotations::PIN_SIZE` と同じ。 */
private const val PIN_SIZE = 18f

/** 選べるハイライトの色と、枠の色。`web/app/src/icons.ts` と同じ。 */
val HIGHLIGHTS = listOf("#FFE45C", "#BFE3FF", "#C9EFC0", "#FFCBDA", "#FFD6A0")
val COLORS = listOf("#C28500", "#CF3F2E", "#2468CC", "#1D7F55", "#7A4FC0", "#C2417C", "#0F8294", "#5C6166")

/** `[幅, 高さ, a, b, c, d, e, f]`。PDFの (x, y) は、表示では (ax + by + c, dx + ey + f)。 */
class PageSize(private val v: FloatArray) {
    val width get() = v[0]
    val height get() = v[1]

    fun toView(x: Float, y: Float) =
        floatArrayOf(v[2] * x + v[3] * y + v[4], v[5] * x + v[6] * y + v[7])

    fun toPdf(x: Float, y: Float): DoubleArray {
        val (a, b, c) = Triple(v[2].toDouble(), v[3].toDouble(), v[4])
        val (d, e, f) = Triple(v[5].toDouble(), v[6].toDouble(), v[7])
        val det = a * e - b * d
        val (p, q) = x - c to y - f
        return doubleArrayOf((e * p - b * q) / det, (a * q - d * p) / det)
    }

    fun toView(r: JSONObject): RectF {
        val (x0, y0) = toView(r.getDouble("x0").toFloat(), r.getDouble("y0").toFloat())
        val (x1, y1) = toView(r.getDouble("x1").toFloat(), r.getDouble("y1").toFloat())
        return RectF(min(x0, x1), min(y0, y1), max(x0, x1), max(y0, y1))
    }

    fun toPdf(r: RectF): JSONObject {
        val (x0, y0) = toPdf(r.left, r.top)
        val (x1, y1) = toPdf(r.right, r.bottom)
        fun round(v: Double) = Math.round(v * 100) / 100.0
        return json(
            "x0" to round(min(x0, x1)),
            "y0" to round(min(y0, y1)),
            "x1" to round(max(x0, x1)),
            "y1" to round(max(y0, y1)),
        )
    }

    /** 注釈の占める範囲。 */
    fun boxes(note: Note): List<RectF> = when (note.type) {
        "highlight" -> note.kind.getJSONArray("quads").map(::toView)
        "area" -> listOf(toView(note.kind.getJSONObject("rect")))
        else -> {
            val (x, y) = toView(note.kind.getDouble("x").toFloat(), note.kind.getDouble("y").toFloat())
            val half = PIN_SIZE / 2
            listOf(RectF(x - half, y - half, x + half, y + half))
        }
    }
}

/** 書き込み先から読んだPDF。差し替わるたびに作り直す。 */
class OpenedPdf(j: JSONObject) {
    val doc = j.getInt("doc")
    val handle = j.getInt("handle")
    val pages = j.getJSONArray("pages").let { a -> List(a.length()) { PageSize(a.getJSONArray(it).floats()) } }
    val digest: String = j.getString("digest")
    val notes = j.getJSONArray("notes").map(::Note)
    /** PDFに書き込んである注釈の色。 */
    val drawn = j.getJSONObject("drawn").let { d -> d.keys().asSequence().associateWith { d.getString(it) } }
    val pending = j.getBoolean("pending")
    val position: JSONObject? = j.optJSONObject("position")
}

class PageImage(val bitmap: Bitmap, val revision: Int, val drawn: Map<String, String>)

data class Selection(val page: Int, val text: String, val rects: List<RectF>)

class Paragraph(j: JSONObject) {
    class Part(val page: Int, val rect: JSONObject, val text: String)

    val size = j.getDouble("size").toFloat()
    val source: String = j.getString("source")
    val text: String = j.getString("text")
    val parts = j.getJSONArray("parts").map {
        Part(it.getInt("page"), it.getJSONObject("rect"), it.getString("text"))
    }
}

/** これより大きい文字は、見出しとみなす。 */
class Translated(val paragraphs: List<Paragraph>, val heading: Float)

data class OutlineItem(val title: String, val page: Int?, /** 表示用の座標。 */ val y: Double?, val depth: Int)

/** 引用文献の1件。 */
class Reference(j: JSONObject) {
    val label: String? = j.text("label")?.ifEmpty { null }
    val text: String = j.getString("text")
    /** 論文を特定できないときに開く、検索のページ。 */
    val searchUrl: String = j.getString("search_url")
    var cited by mutableStateOf<CitedPaper?>(null)
}

/** 引用文献が指す論文。 */
class CitedPaper(j: JSONObject) {
    /** 書誌情報。もう一度調べるときに、そのまま渡す。 */
    val biblio: JSONObject? = j.optJSONObject("biblio")
    val url = j.text("url")
    /** 取り込み済みなら、その論文。 */
    val paper = j.text("paper")
    /** 取り込み済みで、デスクトップ版で訳してあれば、抄録の訳文。 */
    val abstractTranslated = j.text("abstract_ja")
}

/** 点滅させる範囲。同じ場所でも、移動するたびに作り直す。 */
class Flash(val page: Int, val boxes: List<RectF>)

/** `[x, y, 幅, 高さ]` の並び。 */
private fun JSONArray.rects() = List(length()) { i ->
    val (x, y, w, h) = getJSONArray(i).floats()
    RectF(x, y, x + w, y + h)
}

/** ページ上の位置（表示用の座標、pt）。 */
data class Spot(val page: Int, val x: Float, val y: Float)

enum class Tool { Read, Area, Pin }

class Reader(val paper: String, val title: String, val file: PaperFile) {
    private val scope get() = Store.scope

    var pdf by mutableStateOf<OpenedPdf?>(null)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    var outline by mutableStateOf(listOf<OutlineItem>())
        private set
    /** `null` は、まだ調べていない。 */
    var references by mutableStateOf<List<Reference>?>(null)
        private set
    var flash by mutableStateOf<Flash?>(null)
    private var all by mutableStateOf(listOf<Note>())
    /** 今表示しているPDFの、削除されていない注釈。 */
    val notes by derivedStateOf { all.filter { !it.deleted && it.file == file.id } }
    var translation by mutableStateOf<Translated?>(null)
        private set
    var showTranslation by mutableStateOf(false)
    /** 全体の表示と逆にしている段落。 */
    var flipped by mutableStateOf(setOf<Int>())
        private set

    var tool by mutableStateOf(Tool.Read)
    var selection by mutableStateOf<Selection?>(null)
        private set
    /** 囲んでいる途中の範囲。 */
    var area by mutableStateOf<Pair<Int, RectF>?>(null)
    /** 内容を出している注釈。 */
    var opened by mutableStateOf<String?>(null)
    /** 付けたばかりの注釈。開いたら、すぐに入力できるようにする。 */
    var fresh: String? = null
        private set

    var query by mutableStateOf("")
        private set
    var hits by mutableStateOf(listOf<Pair<Int, List<RectF>>>())
        private set
    var hit by mutableIntStateOf(0)
        private set
    var searchError by mutableStateOf<String?>(null)
        private set

    private var closed = false
    private var generation = 0
    private var checked: String? = null
    /** パソコンでの倍率。スマホの倍率は画面の大きさで決まるので、保存しない。 */
    private var savedZoom = 1.0

    init {
        scope.launch { load() }
        scope.launch { loadTranslation() }
    }

    // ---- 読み込み ----

    suspend fun load() {
        val number = ++generation
        error = null
        try {
            val o = OpenedPdf(Store.run("open_pdf", "paper" to paper, "file" to file.id) as JSONObject)
            if (closed || number != generation) return release(o)
            o.position?.let {
                savedZoom = it.getDouble("zoom")
                jump = Spot(it.getInt("page") - 1, 0f, it.getDouble("y").toFloat())
            }
            accept(o)
            val items = withContext(Dispatchers.Default) { parse(Store.core!!.outline(o.handle.toUInt())) }
            outline = (items as JSONArray).map { 
                OutlineItem(
                    it.getString("title"), it.int("page"),
                    if (it.isNull("y")) null else it.getDouble("y"), it.getInt("depth"),
                )
             }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (pdf == null) error = reason(e)
            Store.noticeSignedOut()
        }
    }

    private var revision = 0

    /** 開いたPDFに切り替える。描いてある画像は、新しいものができるまで残しておく。 */
    private fun accept(o: OpenedPdf) {
        pdf?.let(::release)
        revision++
        pdf = o
        merge(o.notes)
        if (o.pending) scheduleWrite(REWRITE_DELAY)
        renderPages()
    }

    private fun release(o: OpenedPdf) {
        scope.launch { runCatching { Store.run("close_pdf", "doc" to o.doc) } }
    }

    /** 他のアプリや端末がPDFを変えていたら、読み直す。 */
    suspend fun checkFile() {
        val pdf = pdf ?: return
        if (busy || closed) return
        val r = runCatching {
            Store.run("check_pdf", "doc" to pdf.doc, "digest" to pdf.digest, "revision" to checked) as? JSONObject
        }.getOrNull() ?: return
        val o = r.optJSONObject("opened")?.let(::OpenedPdf)
        // 待つ間に注釈を付け始めたら、次の機会にする
        if (this.pdf !== pdf || busy || closed) {
            o?.let(::release)
            return
        }
        checked = r.getString("revision")
        o?.let(::accept)
    }

    /** 注釈を操作しているか、まだPDFに書き込んでいない。PDFを差し替えてはいけない。 */
    private val busy get() = (dirty && !refused) || writing != null || opened != null || selection != null || area != null

    suspend fun close() {
        closed = true
        savePosition()
        flush()
        generation++
        pdf?.let(::release)
        pdf = null
        images.clear()
    }

    /** アプリが画面の後ろに回ったとき。 */
    fun pause() {
        savePosition()
        scope.launch { flush() }
    }

    // ---- 配置 ----

    /** 1ptあたりの画素。 */
    var scale by mutableFloatStateOf(0f)
        private set
    /** 画面の左上に見えている、全体の中の位置（画素）。 */
    var left by mutableFloatStateOf(0f)
        private set
    var top by mutableFloatStateOf(0f)
        private set
    private var viewWidth = 0f
    private var viewHeight = 0f
    private var gap = 0f
    private var jump: Spot? = null

    private val widest get() = pdf?.pages?.maxOfOrNull { it.width } ?: 1f
    /** 幅がちょうど収まる大きさ。 */
    private val fitting get() = viewWidth / widest
    val zoom get() = if (viewWidth > 0) scale / fitting else 1f

    /** 各ページの上端（pt）。すき間は含まない。 */
    private val starts by derivedStateOf {
        pdf?.pages.orEmpty().runningFold(0f) { sum, p -> sum + p.height }
    }

    fun pageTop(page: Int) = starts[page] * scale + gap * page
    fun pageLeft(page: Int): Float {
        val room = max(widest * scale, viewWidth)
        return (room - (pdf?.pages?.get(page)?.width ?: 0f) * scale) / 2
    }

    private val height get() = starts.last() * scale + gap * max(starts.size - 2, 0)

    fun resize(width: Float, height: Float, gap: Float) {
        if (pdf == null || width <= 0 || (width == viewWidth && height == viewHeight)) return
        val at = jump ?: position()
        val before = if (scale > 0) zoom else 1f
        viewWidth = width
        viewHeight = height
        this.gap = gap
        jump = null
        scale = fitting * before
        moveTo(left, pageTop(at.page.coerceIn(0, pdf!!.pages.lastIndex)) + at.y * scale)
        val a = target?.takeIf { it.page in 1..pdf!!.pages.size } ?: return
        target = null
        show(a)
    }

    private fun moveTo(x: Float, y: Float) {
        left = x.coerceIn(0f, max(widest * scale - viewWidth, 0f))
        top = y.coerceIn(0f, max(height - viewHeight, 0f))
        renderPages()
        scheduleSave()
    }

    /** 動かした量を返す。端に着いたら、それより少ない。 */
    fun scrollBy(x: Float, y: Float): Boolean {
        val before = left to top
        moveTo(left + x, top + y)
        return before != left to top
    }

    /** 画面の (x, y) に見えているところを動かさずに、大きさを変える。 */
    fun zoomBy(factor: Float, x: Float, y: Float) {
        if (scale <= 0) return
        val at = spot(x, y, nearest = true) ?: return
        scale = (scale * factor).coerceIn(fitting, fitting * MAX_ZOOM)
        moveTo(pageLeft(at.page) + at.x * scale - x, pageTop(at.page) + at.y * scale - y)
    }

    fun toggleZoom(x: Float, y: Float) = zoomBy(if (zoom > 1.2f) 1 / zoom else 2.2f, x, y)

    /** 開き終わって大きさが決まったら、注釈の位置に移る。 */
    fun showWhenReady(a: Note) {
        target = a
    }

    private var target: Note? = null

    fun goTo(page: Int, y: Float = 0f) {
        val last = pdf?.pages?.lastIndex ?: return
        val p = page.coerceIn(0, last)
        moveTo(left, pageTop(p) + y * scale - if (y > 0) viewHeight / 3 else 0f)
    }

    /** 移動して、点滅させる。 */
    fun flashAt(page: Int, boxes: List<RectF>) {
        goTo(page, boxes.firstOrNull()?.top ?: 0f)
        if (boxes.isNotEmpty()) flash = Flash(page, boxes)
    }

    fun show(a: Note) {
        val size = pdf?.pages?.getOrNull(a.page - 1) ?: return
        flashAt(a.page - 1, size.boxes(a))
    }

    /** 目次の見出しに移動する。 */
    fun goTo(item: OutlineItem) {
        val (pdf, page) = (pdf ?: return) to (item.page ?: return)
        // 見出しの文字を探す間に、先に移動しておく
        goTo(page, item.y?.toFloat() ?: 0f)
        Store.launch {
            val found = Store.run("heading", "doc" to pdf.doc, "title" to item.title, "page" to page, "y" to item.y)
            val boxes = (found as JSONArray).rects()
            if (boxes.isNotEmpty()) flashAt(page, boxes)
        }
    }

    suspend fun loadReferences() {
        val pdf = pdf ?: return
        if (references != null) return
        Store.attempt { references = (Store.run("references", "doc" to pdf.doc) as JSONArray).map(::Reference) }
    }

    /** 見えているページ。 */
    fun visible(): IntRange {
        val pages = pdf?.pages ?: return IntRange.EMPTY
        if (scale <= 0) return IntRange.EMPTY
        val first = pages.indices.firstOrNull { pageTop(it) + pages[it].height * scale > top } ?: pages.lastIndex
        val last = pages.indices.lastOrNull { pageTop(it) < top + viewHeight } ?: first
        return first..max(first, last)
    }

    private fun position(): Spot {
        val page = visible().first.coerceAtLeast(0)
        return if (scale <= 0) Spot(0, 0f, 0f) else Spot(page, 0f, (top - pageTop(page)) / scale)
    }

    /** 画面の中央に見えているページ（1から）。 */
    val page: Int get() {
        val pages = pdf?.pages ?: return 1
        val middle = top + viewHeight / 2
        return (pages.indices.lastOrNull { pageTop(it) <= middle } ?: 0) + 1
    }

    /** 画面の位置を、ページの上の位置にする。`nearest` なら、ページの外でも近いページで答える。 */
    fun spot(x: Float, y: Float, nearest: Boolean = false): Spot? {
        val pages = pdf?.pages ?: return null
        val visible = visible()
        if (visible.isEmpty()) return null
        val page = visible.lastOrNull { pageTop(it) <= top + y } ?: visible.first
        val s = onPage(page, x, y)
        val inside = s.x in 0f..pages[page].width && s.y in 0f..pages[page].height
        return s.takeIf { inside || nearest }
    }

    fun onPage(page: Int, x: Float, y: Float) =
        Spot(page, (left + x - pageLeft(page)) / scale, (top + y - pageTop(page)) / scale)

    // ---- 位置の保存 ----

    private var saving: Job? = null

    private fun scheduleSave() {
        saving?.cancel()
        saving = scope.launch {
            delay(SAVE_DELAY)
            savePosition()
        }
    }

    private fun savePosition() {
        if (saving == null || pdf == null || scale <= 0) return
        saving?.cancel()
        saving = null
        val at = position()
        scope.launch {
            runCatching {
                Store.run(
                    "save_position", "paper" to paper, "file" to file.id,
                    "page" to at.page + 1, "y" to at.y.toDouble(), "zoom" to savedZoom,
                )
            }
        }
    }

    // ---- 画像 ----

    val images = mutableStateMapOf<Int, PageImage>()
    private var rendering: Job? = null

    /** 見えているページから順に、1つずつ描く。途中で動いたら、見えなくなったページは飛ばす。 */
    private fun renderPages() {
        if (rendering?.isActive == true || closed) return
        rendering = scope.launch {
            while (true) {
                val (page, width) = nextPage() ?: break
                val (number, pdf) = revision to (pdf ?: break)
                val bitmap = try {
                    withContext(Dispatchers.Default) {
                        val i = Store.core!!.render(pdf.handle.toUInt(), page.toUInt(), width.toUInt())
                        Bitmap.createBitmap(i.width.toInt(), i.height.toInt(), Bitmap.Config.ARGB_8888)
                            .apply { copyPixelsFromBuffer(ByteBuffer.wrap(i.rgba)) }
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Throwable) {
                    // 描く間にPDFが差し替わったときは、新しいPDFで描き直す
                    if (number != revision) continue
                    break
                }
                if (closed) break
                images[page] = PageImage(bitmap, number, pdf.drawn)
                val near = near()
                images.keys.filter { it !in near }.forEach { images.remove(it) }
            }
        }
    }

    private fun near() = visible().let { max(it.first - 1, 0)..it.last + 1 }

    private fun nextPage(): Pair<Int, Int>? {
        val pages = pdf?.pages ?: return null
        val visible = visible()
        if (visible.isEmpty()) return null
        // 今読んでいるページから下、次に上
        for (page in visible.toList() + (visible.last + 1) + (visible.first - 1)) {
            val size = pages.getOrNull(page) ?: continue
            // 見えていないページは、拡大していても、幅に合わせた大きさにとどめる
            val scale = if (page in visible) scale else fitting
            val width = (size.width * scale).roundToInt().coerceIn(1, MAX_WIDTH)
            val image = images[page]
            val enough = image != null && image.revision == revision &&
                (image.bitmap.width == width || (page !in visible && image.bitmap.width > width))
            // 指で拡大している間は、少しの違いで描き直さない
            if (!enough && !(pinching && image != null)) return page to width
        }
        return null
    }

    /** 指で大きさを変えている間。 */
    var pinching = false
        set(value) {
            field = value
            if (!value) renderPages()
        }

    // ---- 検索 ----

    private var searching: Job? = null

    fun find(text: String) {
        query = text
        hits = emptyList()
        hit = 0
        searchError = null
        searching?.cancel()
        val pdf = pdf
        if (text.isBlank() || pdf == null) return
        searching = scope.launch {
            delay(250)
            val origin = position().page
            var jumped = false
            try {
                for (page in pdf.pages.indices) {
                    val doc = this@Reader.pdf?.doc ?: pdf.doc
                    val found = Store.run(
                        "search", "doc" to doc, "page" to page, "query" to text,
                        "case_sensitive" to false, "regex" to false,
                    ) as JSONArray
                    if (found.length() == 0) continue
                    val first = hits.size
                    hits = hits + List(found.length()) { page to found.getJSONArray(it).rects() }
                    // 今読んでいるページ以降で、最初に見つかった箇所へ移動する
                    if (!jumped && page >= origin) {
                        jumped = true
                        hit = first
                        showHit()
                    }
                }
                if (!jumped) showHit()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                searchError = reason(e)
            }
        }
    }

    fun stepSearch(forward: Boolean) {
        if (hits.isEmpty()) return
        hit = (hit + if (forward) 1 else hits.size - 1) % hits.size
        showHit()
    }

    private fun showHit() {
        val (page, boxes) = hits.getOrNull(hit) ?: return
        val box = boxes.firstOrNull() ?: return
        val y = pageTop(page) + box.top * scale
        val x = pageLeft(page) + box.left * scale
        val seen = y > top + 40 && y < top + viewHeight * 0.6f && x > left && x < left + viewWidth * 0.9f
        if (!seen) moveTo(x - viewWidth / 3, y - viewHeight / 3)
    }

    // ---- 訳文 ----

    private suspend fun loadTranslation() {
        val t = runCatching { Store.run("translation", "paper" to paper) as? JSONObject }.getOrNull() ?: return
        if (t.getString("file") != file.id) return
        val list = t.getJSONArray("paragraphs").map(::Paragraph)
        // 文字数で数えた真ん中の大きさを、本文とみなす
        val sizes = list.sortedBy { it.size }
        val half = sizes.sumOf { it.source.length } / 2
        var seen = 0
        val body = sizes.firstOrNull { seen += it.source.length; seen >= half }?.size ?: 10f
        translation = Translated(list, body * 1.15f)
    }

    /** 段落に訳文を表示しているか。 */
    fun translates(i: Int) = showTranslation != (i in flipped) && !translation?.paragraphs?.get(i)?.text.isNullOrEmpty()

    fun toggleTranslation() {
        showTranslation = !showTranslation
        flipped = emptySet()
        clearSelection()
    }

    /** この位置の、訳した段落の番号。なければ -1。 */
    private fun paragraphAt(s: Spot): Int {
        val size = pdf?.pages?.get(s.page) ?: return -1
        return translation?.paragraphs.orEmpty().indexOfFirst { p ->
            p.text.isNotEmpty() && p.parts.any { it.page == s.page + 1 && size.toView(it.rect).contains(s.x, s.y) }
        }
    }

    /** 押した段落だけ、原文と訳文を切り替える。 */
    fun flipAt(s: Spot): Boolean {
        val i = paragraphAt(s)
        if (i < 0 || (!showTranslation && i !in flipped)) return false
        flipped = if (i in flipped) flipped - i else flipped + i
        return true
    }

    // ---- 文字の選択 ----

    /** 選んだ範囲の両端の、文字の間の番号。 */
    private var ends: Pair<Deferred<Int?>, Deferred<Int?>>? = null
    private var selecting: Job? = null

    fun clearSelection() {
        selecting?.cancel()
        selection = null
        ends = null
    }

    private fun selected(page: Int, r: Any?): Selection? {
        val rects = ((r as? JSONObject)?.getJSONArray("rects") ?: return null).rects()
        return if (rects.isEmpty()) null else Selection(page, r.getString("text"), rects)
    }

    private fun caret(page: Int, x: Float, y: Float) = scope.async {
        val doc = pdf?.doc
        runCatching {
            Store.run("caret", "doc" to doc, "page" to page, "x" to x.toDouble(), "y" to y.toDouble()) as? Int
        }.getOrNull()
    }

    /** 長く押した位置の単語を選ぶ。 */
    suspend fun selectWord(s: Spot): Boolean {
        val doc = pdf?.doc ?: return false
        // 訳文の下に隠れている原文は選ばない
        val i = paragraphAt(s)
        if (i >= 0 && translates(i)) return false
        val r = runCatching {
            Store.run("word", "doc" to doc, "page" to s.page, "x" to s.x.toDouble(), "y" to s.y.toDouble())
        }.getOrNull()
        val found = selected(s.page, r) ?: return false
        selection = found
        val (first, last) = found.rects.first() to found.rects.last()
        ends = caret(s.page, first.left, first.centerY()) to caret(s.page, last.right, last.centerY())
        return true
    }

    /** 選んだ範囲の端を、指の位置まで動かす。`start` は始まりの側。待っている間の位置は飛ばす。 */
    fun extend(start: Boolean, x: Float, y: Float) {
        val s = selection ?: return
        val ends = ends ?: return
        if (selecting?.isActive == true) return
        val at = onPage(s.page, x, y)
        selecting = scope.launch {
            val anchor = (if (start) ends.second else ends.first).await() ?: return@launch
            val doc = pdf?.doc ?: return@launch
            val r = runCatching {
                Store.run(
                    "select", "doc" to doc, "page" to s.page, "anchor" to anchor,
                    "x" to at.x.toDouble(), "y" to at.y.toDouble(),
                )
            }.getOrNull()
            selected(s.page, r)?.let { selection = it }
        }
    }

    /** 指を離したとき。次に端を動かせるように、両端を求め直す。 */
    fun finishExtend() {
        scope.launch {
            selecting?.join()
            val s = selection ?: return@launch
            val (first, last) = s.rects.first() to s.rects.last()
            ends = caret(s.page, first.left, first.centerY()) to caret(s.page, last.right, last.centerY())
        }
    }

    // ---- 注釈 ----

    private var dirty = false
    private var refused = false
    private var writing: Job? = null
    private var timer: Job? = null
    private var color = HIGHLIGHTS[0]

    /** 他の端末での変更などを取り込む。手元の新しい変更は残す。 */
    private fun merge(notes: List<Note>) {
        val merged = notes.associateBy { it.id }.toMutableMap()
        for (a in all) {
            val other = merged[a.id]
            if (other == null || Instant.parse(other.updated) < Instant.parse(a.updated)) merged[a.id] = a
        }
        all = merged.values.toList()
    }

    fun note(id: String) = all.find { it.id == id }

    /** 位置にある注釈。重なっていれば、後から付けたもの。 */
    fun noteAt(s: Spot): Note? {
        val size = pdf?.pages?.get(s.page) ?: return null
        // 指で押すので、少し外れていてもよいことにする
        val room = 4f
        return notes.filter { a ->
            a.page == s.page + 1 && size.boxes(a).any {
                s.x > it.left - room && s.x < it.right + room && s.y > it.top - room && s.y < it.bottom + room
            }
        }.maxByOrNull { it.created }
    }

    private fun now() = Instant.now().truncatedTo(ChronoUnit.MILLIS)

    private fun store(a: Note) {
        all = all.filter { it.id != a.id } + a
        dirty = true
        scheduleWrite(if (pdf?.drawn?.containsKey(a.id) == true) REWRITE_DELAY else WRITE_DELAY)
        Store.launch { Store.run("put_note", "paper" to paper, "note" to a.json) }
    }

    fun change(id: String, vararg changes: Pair<String, Any?>) {
        val before = note(id) ?: return
        // 時計が遅れていても、必ず前の値より新しくする
        val at = maxOf(now(), Instant.parse(before.updated).plusMillis(1))
        store(before.with(*changes, "updated_at" to at.toString()))
    }

    fun delete(id: String) = change(id, "deleted_at" to now().toString())

    fun saveText(id: String, text: String) {
        val a = note(id)?.takeIf { !it.deleted } ?: return
        // 何も書かれていないピンは、置く意味がない
        if (a.type == "pin" && text.isBlank()) delete(id)
        else if (a.text != text.trim()) change(id, "note" to text.trim())
    }

    private fun create(page: Int, kind: JSONObject, color: String): String {
        val id = newId()
        val at = now().toString()
        fresh = id
        clearSelection()
        store(
            Note(
                json(
                    "id" to id, "file_id" to file.id, "page" to page + 1, "kind" to kind, "color" to color,
                    "note" to "", "storage" to "pdf", "created_at" to at, "updated_at" to at,
                ),
            ),
        )
        return id
    }

    /** 選んだ文字にハイライトを付ける。`edit` なら、続けてメモを書く。 */
    fun highlight(color: String?, edit: Boolean) {
        val s = selection ?: return
        val size = pdf?.pages?.get(s.page) ?: return
        this.color = color ?: this.color
        val kind = json("type" to "highlight", "quads" to s.rects.map(size::toPdf), "text" to s.text)
        val id = create(s.page, kind, this.color)
        if (edit) opened = id
    }

    fun addArea() {
        val (page, box) = area ?: return
        area = null
        // 小さすぎるものは、押し間違いとみなす
        if (box.width() <= 5 || box.height() <= 5) return
        val rect = pdf!!.pages[page].toPdf(box)
        tool = Tool.Read
        opened = create(page, json("type" to "area", "rect" to rect), COLORS[2])
    }

    fun addPin(s: Spot) {
        val (x, y) = pdf!!.pages[s.page].toPdf(s.x, s.y)
        tool = Tool.Read
        opened = create(s.page, json("type" to "pin", "x" to x, "y" to y), color)
    }

    private fun scheduleWrite(wait: Long) {
        if (refused || closed) return
        timer?.cancel()
        timer = scope.launch {
            delay(wait)
            // 書く途中で次の予定が入っても、書き込みは止めない
            scope.launch { write(true) }
        }
    }

    /** 書き込み待ちの注釈をPDFに書き込む。`reopen` なら、表示も新しいPDFに切り替える。 */
    private suspend fun write(reopen: Boolean) {
        timer?.cancel()
        writing?.let {
            // 終わってから、もう一度書き込む
            if (reopen) return scheduleWrite(WRITE_DELAY)
            it.join()
        }
        dirty = false
        val work = scope.launch {
            try {
                val r = Store.run("write_notes", "paper" to paper, "file" to file.id, "reopen" to reopen) as? JSONObject
                    ?: return@launch
                r.text("refused")?.let {
                    refused = true
                    return@launch Store.fail(this@Reader, "note.refused", it)
                }
                val o = OpenedPdf(r)
                if (closed) release(o) else accept(o)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // 書き込めなくても、JSONには残っている。次に開いたときに書き込む
                dirty = true
                if (reopen) Store.fail(this@Reader, "note.write_failed", reason(e))
            }
        }
        writing = work
        work.join()
        writing = null
    }

    /** 書き込み待ちがあれば、すぐに書き込む。 */
    private suspend fun flush() {
        timer?.cancel()
        if (dirty && !refused) write(false) else writing?.join()
    }
}

/** 作った順に並ぶID（UUIDv7）。 */
private fun newId(): String {
    val random = UUID.randomUUID()
    val time = System.currentTimeMillis()
    val high = (time shl 16) or 0x7000L or (random.mostSignificantBits and 0x0fff)
    return UUID(high, random.leastSignificantBits).toString()
}
