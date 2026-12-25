// 画面の状態と、それを変える操作。

package app.papermagi

import android.app.Application
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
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
    data class MarksOf(val ids: List<String>) : Popup
    data class AddLabel(val ids: List<String>) : Popup
    /** `label` は名前を変えるラベル。なければ `parent` の下に作る。 */
    data class NameLabel(val label: Label?, val parent: String?) : Popup
}

data class Status(val text: String, val error: Boolean)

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
    fun fail(text: String) {
        hiding?.cancel()
        status = Status(text, true)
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
            is Screen.Pdf -> scope.launch {
                s.reader.close()
                // 開いた日や注釈が変わっている
                reload()
            }
            is Screen.Detail -> detail = null
            else -> {}
        }
    }

    private fun home() {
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
        reload()
        sync()
        importWaiting()
    }

    /** 今の保存先を閉じて、最初の画面に戻る。 */
    fun leave() {
        home()
        core = null
        rows = emptyList()
    }

    // ---- 同期 ----

    private var syncing = false

    /** 他の端末での変更を取り込む。 */
    suspend fun sync() {
        if (core == null || syncing || signedOut) return
        syncing = true
        try {
            val r = run("sync") as JSONObject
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
            if (core?.signedOut() == true) signedOut = true
            else fail(tr("folder.check_failed", "detail" to reason(e)))
        } finally {
            syncing = false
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
        val s = run("state") as JSONObject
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

    fun openPdf(paper: Paper, file: PaperFile) = open(Screen.Pdf(Reader(paper.id, file)))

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

    fun addIdentifiers(text: String) {
        hiding?.cancel()
        status = Status(tr("import.fetching"), false)
        launch {
            val r = run("add_identifiers", "text" to text) as JSONObject
            report(r.getInt("added"), r.getInt("known"), r.texts("problems"))
            reload()
        }
    }

    private fun report(added: Int, known: Int, problems: List<String>, asking: Boolean = false) {
        val parts = buildList {
            if (added > 0 || (known == 0 && problems.isEmpty() && !asking)) add(tr("import.added", "n" to added))
            if (known > 0) add(tr("import.known", "n" to known))
            if (problems.size == 1) add(problems[0])
            if (problems.size > 1) add(tr("import.failed", "n" to problems.size, "detail" to problems[0]))
        }
        val text = parts.joinToString(" / ")
        if (problems.isNotEmpty()) fail(text) else if (text.isNotEmpty()) say(text) else status = null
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
