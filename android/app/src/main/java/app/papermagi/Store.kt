// 画面の状態と、それを変える操作。

package app.papermagi

import android.app.Application
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.FileProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import uniffi.papermagi.Core
import java.io.File

/** 成功の知らせを出しておく時間（ミリ秒）。 */
private const val STATUS_TIME = 5_000L
/** 撤回の確認を続けて行うときに空ける時間（ミリ秒）。 */
private const val RETRACTION_INTERVAL = 1_500L
/** 開いてから最初の同期の間に、読めた論文を画面に出す間隔（ミリ秒）。 */
private const val LOADING_INTERVAL = 1000L

sealed interface Screen {
    data object Home : Screen
    data class Detail(val id: String) : Screen
    data class Pdf(val reader: Reader) : Screen
    data class Edit(val id: String) : Screen
    data class Cite(val ids: List<String>) : Screen
    data object Marks : Screen
    data object Settings : Screen
    data object Drive : Screen
}

/** 画面の上に重ねて出すもの。 */
sealed interface Popup {
    data class Confirm(
        val title: String,
        val body: String?,
        val ok: String,
        val run: () -> Unit,
    ) : Popup

    data class Duplicates(val list: List<Duplicate>, val fillable: List<Fillable>) : Popup
    data class References(val list: List<Fillable>) : Popup
    data class Identifiers(val text: String = "") : Popup
    /** 取得できなかったPDFの、題名とURL。 */
    data class Links(val list: List<Pair<String, String>>) : Popup
    /** 重複の統合。`groups` の先頭が、今出している組。 */
    data class Merge(val groups: List<Group>, val papers: List<Candidate>, val keep: String, val chosen: Boolean) : Popup
    /** 取り込めなかったもの。 */
    data class Problems(val list: List<String>) : Popup
    data class MarksOf(val ids: List<String>) : Popup
    data class AddLabel(val ids: List<String>) : Popup
    /** `label` は名前を変えるラベル。なければ `parent` の下に作る。 */
    data class NameLabel(val label: Label?, val parent: String?) : Popup
}

/** `problems` は取り込めなかったもの。一覧で出す。`reader` があれば、そのPDFを読んでいる間だけ出す。 */
data class Status(
    val text: String,
    val error: Boolean,
    val problems: List<String> = emptyList(),
    val reader: Reader? = null,
)

/** 知らせに入れるタイトルの長さ。 */
private const val TITLE_IN_MESSAGE = 40

data class Sort(val key: String, val ascending: Boolean)

fun reason(e: Throwable): String = e.message ?: e.toString()

object Store {
    lateinit var app: Application
        private set
    val scope = MainScope()

    var core by mutableStateOf<Core?>(null)
        private set
    var place by mutableStateOf<Place?>(null)
        private set
    var opening by mutableStateOf(false)
        private set
    /** 保存先を一度調べ終えた `core`。 */
    private var filled by mutableStateOf<Core?>(null)
    /** 開いた後に、保存先を裏で調べている。 */
    val filling get() = core != null && filled !== core && !signedOut
    /** `filling` の間の進み具合。 */
    var progress by mutableStateOf<String?>(null)
        private set
    /** Google Driveのログインが切れている。 */
    var signedOut by mutableStateOf(false)
        private set

    val screens = mutableStateListOf<Screen>(Screen.Home)
    var popup by mutableStateOf<Popup?>(null)
    var status by mutableStateOf<Status?>(null)
        private set

    var counts by mutableStateOf(JSONObject())
        private set
    var labels by mutableStateOf(listOf<Label>())
        private set
    var marks by mutableStateOf(listOf<Mark>())
        private set
    var shown by mutableStateOf(Scope("all"))
        private set
    var search by mutableStateOf("")
        private set
    /** 検索のとき、開いている分類ではなく全体から探す。 */
    var searchAll by mutableStateOf(false)
        private set
    var sort by mutableStateOf(Sort("added_at", false))
        private set
    var rows by mutableStateOf(listOf<Row>())
        private set
    var selected by mutableStateOf(setOf<String>())
    /** 開いている論文。 */
    var detail by mutableStateOf<Paper?>(null)
        private set
    /** 変えるたびに増える。引用などを作り直すのに使う。 */
    var version by mutableIntStateOf(0)
        private set

    fun start(app: Application) {
        this.app = app
        place = Prefs.place
    }

    // ---- 知らせ ----

    private var hiding: Job? = null

    fun say(text: String) {
        hiding?.cancel()
        status = Status(text, false)
        hiding = scope.launch {
            delay(STATUS_TIME)
            status = null
        }
    }

    /** 失敗は、閉じるまで出しておく。 */
    fun fail(text: String, problems: List<String> = emptyList()) {
        hiding?.cancel()
        status = Status(text, true, problems)
    }

    /** 読んでいる論文についての失敗。離れたら消す。 */
    fun fail(reader: Reader, key: String, detail: String) {
        val title = reader.title.run { if (length > TITLE_IN_MESSAGE) take(TITLE_IN_MESSAGE).trimEnd() + "…" else this }
        hiding?.cancel()
        status = Status(tr(key, "title" to title, "detail" to detail), true, reader = reader)
    }

    /** ログインが切れていたら、画面の上に出す。 */
    fun noticeSignedOut() {
        if (core?.signedOut() == true) signedOut = true
    }

    fun fail(e: Throwable) {
        noticeSignedOut()
        // ログインが切れたことは、画面の上に出している
        if (!signedOut) fail(reason(e))
    }

    fun clearStatus() {
        status = null
    }

    /** 失敗したら知らせる。成功したら `true`。 */
    suspend fun attempt(f: suspend () -> Unit): Boolean = try {
        f()
        true
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        fail(e)
        false
    }

    fun launch(f: suspend () -> Unit): Job = scope.launch { attempt(f) }

    // ---- 画面の行き来 ----

    fun open(screen: Screen) {
        screens += screen
    }

    fun back() {
        if (screens.size == 1) return
        when (val s = screens.removeAt(screens.lastIndex)) {
            is Screen.Pdf -> {
                if (status?.reader === s.reader) status = null
                scope.launch {
                    s.reader.close()
                    // 開いた日や注釈が変わっている
                    reload()
                }
            }
            is Screen.Detail -> detail = null
            else -> {}
        }
    }

    private fun home() {
        library = null
        for (s in screens) if (s is Screen.Pdf) scope.launch { s.reader.close() }
        screens.clear()
        screens += Screen.Home
        detail = null
        selected = emptySet()
    }

    // ---- 保存先 ----

    private val data get() = app.filesDir.path

    suspend fun load(to: Place) {
        opening = true
        core?.stop()
        try {
            val opened = when (to) {
                is Place.Folder -> Core.openFolder(to.path, data)
                is Place.Drive -> Core.openDrive(to.clientId, to.id, data)
            }
            home()
            core = opened
            place = to
            Prefs.place = to
            signedOut = false
            status = null
            shown = Scope("all")
            search = ""
        } finally {
            opening = false
        }
        restore()
        sync()
        importWaiting()
        scope.launch { checkRetractions() }
    }

    /** 今の保存先のID。前の画面を戻すまでは `null`。 */
    private var library: String? = null

    /** 前に見ていた分類と論文に戻す。 */
    private suspend fun restore() {
        val opened = core
        val id = run("library_id") as String
        val last = Prefs.lastView?.takeIf { it.text("library") == id }
        // 開いたとたんに止まるPDFを、何度も開かないようにする
        Prefs.lastView = null
        last?.optJSONObject("scope")?.let { shown = Scope(it.getString("type"), it.text("value")) }
        reload()
        // 消えた論文なら、一覧のままにする
        val p = last?.text("paper")?.let { runCatching { paper(run("paper", "id" to it) as JSONObject) }.getOrNull() }
        if (core !== opened) return
        library = id
        // 待つ間に、別の画面を開いていたとき
        if (p == null || p.trashed || screens.size > 1 || waiting != null) return
        openPaper(p.id)
        p.files.find { it.id == last.text("file") }?.let { openPdf(p, it) }
    }

    /** 次に起動したときのために、見ている画面を残す。 */
    fun remember() {
        val library = library ?: return
        val pdf = screens.firstNotNullOfOrNull { it as? Screen.Pdf }?.reader
        val paper = pdf?.paper ?: screens.firstNotNullOfOrNull { it as? Screen.Detail }?.id
        Prefs.lastView = json("library" to library, "scope" to shown.json(), "paper" to paper, "file" to pdf?.file?.id)
    }

    /** 今の保存先を閉じて、最初の画面に戻る。 */
    fun leave() {
        home()
        core?.stop()
        core = null
        rows = emptyList()
    }

    // ---- 同期 ----

    /** 調べている `core`。 */
    private var syncing: Core? = null

    /** 他の端末での変更を取り込む。 */
    suspend fun sync() {
        val opened = core ?: return
        if (syncing === opened || signedOut) return
        syncing = opened
        val watching = if (filled !== opened) launch { watch(opened) } else null
        try {
            val r = run("sync") as JSONObject
            if (core !== opened) return
            if (core?.signedOut() == true) {
                signedOut = true
                return
            }
            r.text("error")?.let { fail(tr("folder.unreadable", "detail" to it)) }
            if (r.getBoolean("changed")) reload()
            for (s in screens) if (s is Screen.Pdf) s.reader.checkFile()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (core !== opened) return // 別の保存先を開くと、途中でやめる
            if (opened.signedOut()) signedOut = true
            else fail(tr("folder.check_failed", "detail" to reason(e)))
        } finally {
            watching?.cancel()
            if (syncing === opened) syncing = null
            if (core === opened) {
                filled = opened
                progress = null
            }
        }
    }

    /** 開いてから最初の同期の間、読めた論文から一覧に出す。 */
    private suspend fun watch(opened: Core) {
        var last = ""
        while (true) {
            delay(LOADING_INTERVAL)
            val now = run("loading") as? JSONObject ?: continue
            if (core !== opened) return
            val all = now.getInt("all")
            progress = if (all == 0) tr("folder.opening") else tr("folder.reading", "done" to now.getInt("done"), "all" to all)
            if (now.toString() == last) continue
            last = now.toString()
            refreshState()
            refresh()
        }
    }

    fun signedIn() {
        core?.signedIn()
        signedOut = false
        status = null
        launch {
            sync()
            // 切れている間に読めなかったものを、読み直す
            reload()
        }
    }

    // ---- 操作 ----

    /** Rustの部分を呼ぶ。操作の名前と引数は、`app/src/ops.rs` の `Op` に合わせる。 */
    suspend fun run(op: String, vararg args: Pair<String, Any?>): Any? {
        val core = core ?: throw CancellationException()
        val text = json("op" to op, *args).toString()
        return withContext(Dispatchers.Default) { parse(core.run(text)) }
    }

    suspend fun refreshState() {
        val s = run("state", "label_sort" to Prefs.labelSort) as JSONObject
        counts = s.getJSONObject("counts")
        labels = s.getJSONArray("labels").map(::Label)
        marks = s.getJSONArray("marks").map(::Mark)
    }

    private var listing = 0

    /** 一覧を読み直す。続けて呼ばれたら、最後の結果だけを使う。 */
    suspend fun refresh() {
        val number = ++listing
        val everywhere = search.isNotBlank() && searchAll
        val found = run(
            "list",
            "scope" to (if (everywhere) Scope("all") else shown).json(),
            "search" to search,
            "sort" to sort.key,
            "ascending" to sort.ascending,
        ) as JSONArray
        val list = withContext(Dispatchers.Default) { found.map(::Row) }
        if (number == listing) rows = list
    }

    suspend fun loadDetail(id: String) {
        val found = paper(run("paper", "id" to id) as JSONObject)
        if (screens.any { it is Screen.Detail && it.id == id }) detail = found
    }

    /** 同じ欄は、注釈の一覧と論文の画面の両方にある。 */
    fun memoChanged(id: String, text: String) {
        detail = detail?.let { if (it.id == id) it.copy(memo = text) else it }
    }

    suspend fun reload() {
        if (core == null) return
        attempt {
            refreshState()
            val s = shown
            val gone = (s.type == "label" && labels.none { it.id == s.value }) ||
                (s.type == "mark" && marks.none { it.id == s.value })
            // 見ていたラベルやマークを、他の端末で消したとき
            if (gone) shown = Scope("all")
            refresh()
        }
        version++
        val id = screens.firstNotNullOfOrNull { it as? Screen.Detail }?.id ?: return
        attempt { loadDetail(id) }
    }

    /** 論文を変更して、表示を更新する。 */
    fun change(op: String, vararg args: Pair<String, Any?>): Job = scope.launch {
        attempt { run(op, *args) }
        reload()
    }

    fun choose(scope: Scope) {
        shown = scope
        searchAll = false
        selected = emptySet()
        launch { refresh() }
    }

    fun find(text: String) {
        if (text.isBlank()) searchAll = false
        search = text
        launch { refresh() }
    }

    fun toggleSearchAll() {
        searchAll = !searchAll
        launch { refresh() }
    }

    fun sortBy(key: String) {
        // 日付と年は新しい順、文字は昇順から始める
        val first = key in setOf("title", "authors", "container_title")
        sort = if (sort.key == key) Sort(key, !sort.ascending) else Sort(key, first)
        launch { refresh() }
    }

    fun openPaper(id: String) {
        open(Screen.Detail(id))
        launch { loadDetail(id) }
    }

    fun openPdf(paper: Paper, file: PaperFile) = open(Screen.Pdf(Reader(paper.id, paper.title, file)))

    fun toTrash(ids: List<String>) {
        selected = emptySet()
        change("trash", "ids" to ids)
    }

    // ---- 取り込み ----

    /** 保存先を開く前に、他のアプリから渡されたもの。 */
    private var waiting: Intent? = null

    /** 他のアプリの「共有」から渡されたものを取り込む。 */
    fun receive(intent: Intent) {
        if (intent.action != Intent.ACTION_SEND && intent.action != Intent.ACTION_SEND_MULTIPLE) return
        waiting = intent
        if (core != null) importWaiting()
    }

    @Suppress("DEPRECATION")
    private fun importWaiting() {
        val intent = waiting ?: return
        waiting = null
        val files = intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).takeIf {
            intent.action == Intent.ACTION_SEND_MULTIPLE
        } ?: listOfNotNull(intent.getParcelableExtra(Intent.EXTRA_STREAM) as? Uri)
        val text = intent.getStringExtra(Intent.EXTRA_TEXT)
        if (files.isNotEmpty()) importFiles(files)
        else if (!text.isNullOrBlank()) popup = Popup.Identifiers(text.trim())
    }

    private fun nameOf(uri: Uri): String {
        if (uri.scheme == "file") return uri.lastPathSegment.orEmpty()
        val columns = arrayOf(OpenableColumns.DISPLAY_NAME)
        val name = app.contentResolver.query(uri, columns, null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
        return name ?: "document.pdf"
    }

    suspend fun read(uri: Uri): ByteArray = withContext(Dispatchers.IO) {
        app.contentResolver.openInputStream(uri)!!.use { it.readBytes() }
    }

    suspend fun write(uri: Uri, text: String) = withContext(Dispatchers.IO) {
        app.contentResolver.openOutputStream(uri, "wt")!!.use { it.write(text.toByteArray()) }
    }

    fun importFiles(files: List<Uri>) {
        val core = core ?: return
        if (files.isEmpty()) return
        scope.launch {
            hiding?.cancel()
            status = Status(tr("import.running", "n" to files.size), false)
            var added = 0
            var known = 0
            val problems = mutableListOf<String>()
            val duplicates = mutableListOf<Duplicate>()
            val fillable = mutableListOf<Fillable>()
            for (uri in files) {
                var name = uri.lastPathSegment.orEmpty()
                try {
                    name = withContext(Dispatchers.IO) { nameOf(uri) }
                    // 拡張子のない名前で渡すアプリがある
                    val pdf = app.contentResolver.getType(uri) == "application/pdf"
                    if (pdf && !name.endsWith(".pdf", ignoreCase = true)) name += ".pdf"
                    val r = parse(core.importFile(name, read(uri))) as JSONObject
                    added += r.getInt("added")
                    known += r.getInt("known")
                    // 論文のPDFの知らせには、ファイル名が入っている
                    problems += r.texts("problems").map { if (name.endsWith(".pdf", true)) it else "$name: $it" }
                    r.optJSONObject("duplicate")?.let { duplicates += Duplicate(it) }
                    r.optJSONObject("fillable")?.let { fillable += Fillable(it) }
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    problems += "$name: ${reason(e)}"
                }
            }
            report(added, known, problems, asking = duplicates.isNotEmpty() || fillable.isNotEmpty())
            if (duplicates.isNotEmpty()) popup = Popup.Duplicates(duplicates, fillable)
            else if (fillable.isNotEmpty()) popup = Popup.References(fillable)
            reload()
        }
    }

    /** 論文にファイルを付ける。 */
    fun addFiles(id: String, files: List<Uri>) {
        val core = core ?: return
        if (files.isEmpty()) return
        scope.launch {
            hiding?.cancel()
            status = Status(tr("import.running", "n" to files.size), false)
            val problems = mutableListOf<String>()
            for (uri in files) {
                var name = uri.lastPathSegment.orEmpty()
                try {
                    name = withContext(Dispatchers.IO) { nameOf(uri) }
                    if (!core.addFile(id, name, read(uri))) problems += tr("paper.same_file")
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    problems += "$name: ${reason(e)}"
                }
            }
            if (problems.isEmpty()) clearStatus() else fail(problems.joinToString(" / "))
            reload()
        }
    }

    /** PDF以外のファイルを、他のアプリで開く。元のファイルを変えられないように、写しを渡す。 */
    fun openAttachment(paper: String, file: Attachment) {
        val core = core ?: return
        scope.launch {
            attempt {
                val data = core.attachment(paper, file.id)
                val copy = withContext(Dispatchers.IO) {
                    File(app.cacheDir, "opened/${file.id}/${file.name}").apply {
                        parentFile!!.mkdirs()
                        writeBytes(data)
                    }
                }
                val uri = FileProvider.getUriForFile(app, "${app.packageName}.files", copy)
                val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(copy.extension.lowercase())
                val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type ?: "application/octet-stream")
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                try {
                    app.startActivity(intent)
                } catch (_: ActivityNotFoundException) {
                    fail(tr("android.no_app"))
                }
            }
        }
    }

    /** PDFを待っている注釈を、今のPDFに付ける。 */
    fun attachWaiting(id: String) = launch {
        val left = run("attach_waiting", "id" to id) as Int
        if (left > 0) fail(tr("note.place_left", "n" to left))
        reload()
    }

    fun addIdentifiers(text: String) {
        hiding?.cancel()
        status = Status(tr("import.fetching"), false)
        launch {
            val r = run("add_identifiers", "text" to text) as JSONObject
            report(r.getInt("added"), r.getInt("known"), r.texts("problems"))
            reload()
        }
    }

    /** 撤回された論文がないかを、裏で調べる。通信できなければ、次に開いたときに調べる。 */
    private suspend fun checkRetractions() {
        val opened = core
        var found = 0
        try {
            while (true) {
                val r = run("check_retractions") as JSONObject
                if (core !== opened) return
                found += r.getInt("found")
                if (!r.getBoolean("more")) break
                delay(RETRACTION_INTERVAL)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // 急ぐものではないので、知らせない
        }
        if (found == 0 || core !== opened) return
        say(tr("retraction.found", "n" to found))
        reload()
    }

    /** 無料で公開されているPDFを探して追加する。 */
    fun findPdfs(ids: List<String>) {
        hiding?.cancel()
        status = Status(tr("pdf.finding"), false)
        launch {
            val r = run("find_pdfs", "ids" to ids) as JSONObject
            val text = r.getString("text")
            if (r.getBoolean("failed")) fail(text) else if (text.isNotEmpty()) say(text) else status = null
            val links = r.getJSONArray("links").map { it.getString("title") to it.getString("url") }
            if (links.isNotEmpty() && popup == null) popup = Popup.Links(links)
            reload()
        }
    }

    /** 2件以上選んでいればその論文、そうでなければ重複していそうな組を順に出す。 */
    fun askMerge(ids: List<String>) {
        launch {
            val chosen = ids.size > 1
            showGroup(if (chosen) listOf(Group(ids, emptyList(), false)) else duplicates(), chosen)
        }
    }

    suspend fun duplicates() = (run("duplicates") as JSONArray).map(::Group)

    /** 先頭の組を出す。なければ閉じる。 */
    suspend fun showGroup(groups: List<Group>, chosen: Boolean) {
        val first = groups.firstOrNull() ?: run {
            popup = null
            return
        }
        val c = run("duplicate_choices", "ids" to first.ids) as JSONObject
        popup = Popup.Merge(groups, c.getJSONArray("papers").map(::Candidate), c.getString("keep"), chosen)
    }

    private fun report(added: Int, known: Int, problems: List<String>, asking: Boolean = false) {
        val parts = buildList {
            if (added > 0 || (known == 0 && problems.isEmpty() && !asking)) add(tr("import.added", "n" to added))
            if (known > 0) add(tr("import.known", "n" to known))
            if (problems.size == 1) add(problems[0])
            if (problems.size > 1) add(tr("import.failed", "n" to problems.size, "detail" to problems[0]))
        }
        val text = parts.joinToString(" / ")
        if (problems.isNotEmpty()) fail(text, problems.takeIf { it.size > 1 }.orEmpty()) else if (text.isNotEmpty()) say(text) else status = null
    }

    // ---- コピー ----

    /** `html` があれば、貼り付けたときに斜体や太字が残る。 */
    fun copy(plain: String, html: String? = null) {
        val clip = if (html == null) ClipData.newPlainText("PaperMagi", plain)
        else ClipData.newHtmlText("PaperMagi", plain, html)
        app.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        say(tr("cite.copied"))
    }

    // ---- 端末の中のフォルダ ----

    /**
     * フォルダを選ぶ画面の結果を、ファイルの場所にする。
     *
     * クラウドのアプリが見せているだけのフォルダには場所がないので、`null` を返す。
     */
    fun pathOf(tree: Uri): String? {
        if (tree.authority != "com.android.externalstorage.documents") return null
        val id = android.provider.DocumentsContract.getTreeDocumentId(tree)
        val (volume, path) = id.split(":", limit = 2).takeIf { it.size == 2 } ?: return null
        val root = when (volume) {
            "primary" -> android.os.Environment.getExternalStorageDirectory()
            "home" -> File(android.os.Environment.getExternalStorageDirectory(), "Documents")
            else -> File("/storage/$volume")
        }
        return File(root, path).path.takeIf { File(it).isDirectory }
    }
}

/** 画面のない場所から、`Context` で呼ぶときに使う。 */
fun Context.show(url: String) {
    runCatching {
        startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }.onFailure { Store.fail(it) }
}

/** 保存に失敗したら、知らせて `undo` を呼ぶ。画面を閉じても、保存は最後まで行う。 */
fun kotlinx.coroutines.CoroutineScope.launchSaving(save: suspend () -> Unit, undo: () -> Unit) = launch {
    if (!Store.attempt { save() }) undo()
}
