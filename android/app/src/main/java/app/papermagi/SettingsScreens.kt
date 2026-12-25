// 設定と、Google Driveへの接続。

package app.papermagi

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.util.Log
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject
import uniffi.papermagi.Browser
import uniffi.papermagi.Folder
import uniffi.papermagi.checkClientId
import uniffi.papermagi.driveFolders
import uniffi.papermagi.driveHasSecret
import uniffi.papermagi.driveLogIn
import uniffi.papermagi.driveLogOut
import uniffi.papermagi.importDriveSettings

/** 新しく作るフォルダの名前。coreの `FOLDER_NAME` と同じ。 */
private const val FOLDER_NAME = "PaperLibrary"

/** 書式を読みやすい言葉にする。 */
private fun describe(template: String): String {
    val fields = listOf("title_full", "title", "year", "journal_short", "journal", "author")
    return fields.fold(template.replace(Regex("""[\[\]]"""), "")) { s, f -> s.replace("{$f}", tr("field.$f")) }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsScreen() {
    val pick = folderPicker()
    val place = Store.place
    Page(tr("settings.title")) {
        Scroll {
            FieldTitle(tr("settings.language"))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(Texts.chosen == null, { Texts.choose(null) }, { Text(tr("settings.language_auto")) })
                for ((id, name) in Texts.languages) FilterChip(Texts.chosen == id, { Texts.choose(id) }, { Text(name) })
            }
            FieldTitle(tr("settings.theme"))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for ((theme, name) in listOf(null to "auto", "light" to "light", "dark" to "dark")) {
                    FilterChip(chosenTheme == theme, { chooseTheme(theme) }, { Text(tr("settings.theme_$name")) })
                }
            }
            FieldTitle(tr("android.place"))
            Text(
                when (place) {
                    is Place.Folder -> place.path
                    is Place.Drive -> "${tr("drive.title")}: ${place.name}"
                    null -> ""
                },
                Modifier.padding(bottom = 6.dp),
            )
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Sub(tr("drive.connect")) { Store.open(Screen.Drive) }
                Sub(tr("folder.choose"), onClick = pick)
                if (place is Place.Drive) Sub(tr("drive.sign_out")) {
                    Store.launch {
                        driveLogOut(place.clientId)
                        Store.leave()
                    }
                }
            }
            if (Store.core != null) FileNames()
        }
    }
}

/** PDFのファイル名の書式。 */
@Composable
private fun FileNames() {
    var saved by remember { mutableStateOf("") }
    var presets by remember { mutableStateOf(listOf<String>()) }
    var template by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var example by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        Store.attempt {
            val s = Store.run("settings") as JSONObject
            saved = s.getString("template")
            presets = s.texts("presets")
            template = saved
        }
    }
    LaunchedEffect(template) {
        if (template.isEmpty() && saved.isEmpty()) return@LaunchedEffect
        Store.attempt {
            val paper = Store.rows.firstOrNull()?.id
            val r = Store.run("check_template", "template" to template, "paper" to paper) as JSONObject
            error = r.text("error")
            example = r.text("name")
        }
    }
    val apply = { rename: Boolean ->
        Store.launch {
            val r = Store.run("set_template", "template" to template, "rename" to rename) as? JSONObject
            saved = template
            val failed = r?.text("error")
            when {
                r == null -> Store.say(tr("settings.template_saved"))
                failed == null -> Store.say(tr("settings.renamed", "n" to r.getInt("done")))
                else -> Store.fail(tr("settings.rename_failed", "n" to r.getInt("failed"), "detail" to failed))
            }
            Store.reload()
        }
        Unit
    }
    FieldTitle(tr("settings.pdf_name"))
    for (p in presets) Choice(on = p == template, onClick = { template = p }) { Text(describe(p)) }
    Field(template, { template = it }, error = error != null)
    val note = error ?: example?.let { tr("settings.template_example", "name" to it) }
    if (note != null) {
        Text(note, Modifier.padding(4.dp), color = if (error != null) Danger else Muted, style = MaterialTheme.typography.bodySmall)
    }
    Sub(tr("settings.template_new"), Modifier.padding(top = 6.dp).fillMaxWidth(), error == null && template != saved) { apply(false) }
    Main(tr("settings.template_all"), Modifier.fillMaxWidth(), error == null && template.isNotEmpty()) { apply(true) }
}

// ---- Google Drive ----

/** ログインしている間、やめるための仕事。 */
private var signing: Job? = null

/** ブラウザを、このアプリの画面の上に開く。使えなければ、普通のブラウザを開く。 */
private fun openBrowser(context: Context, url: String) {
    if (BuildConfig.DEBUG) Log.d("PaperMagi", url)
    val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url))
        // これを付けると、対応しているブラウザは、アプリの上に重ねて表示する（Custom Tabs）
        .putExtras(Bundle().apply { putBinder("android.support.customtabs.extra.SESSION", null) })
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    context.startActivity(intent)
}

/** Googleにログインする。途中でやめたら `false`。`secret` は、新しく入力したときだけ渡す。 */
suspend fun signIn(clientId: String, secret: String?): Boolean {
    signing?.cancel()
    val context = Store.app
    var failure: Throwable? = null
    val job = Store.scope.launch {
        LoginService.start(context)
        try {
            driveLogIn(clientId, secret, object : Browser {
                override fun open(url: String) {
                    Store.scope.launch { Store.attempt { openBrowser(context, url) } }
                }
            })
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            failure = e
        } finally {
            LoginService.stop(context)
        }
        // ログインの画面を閉じて、アプリに戻る
        context.startActivity(
            Intent(context, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        )
    }
    signing = job
    job.join()
    if (signing === job) signing = null
    failure?.let { throw it }
    return !job.isCancelled
}

@Composable
fun DriveScreen() {
    val context = LocalContext.current
    var clientId by remember { mutableStateOf(Prefs.clientId) }
    // シークレットは、保管庫のほかには残さない
    var secret by remember { mutableStateOf("") }
    var saved by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    var folders by remember { mutableStateOf<List<Folder>?>(null) }
    LaunchedEffect(clientId) {
        Prefs.clientId = clientId
        delay(200)
        saved = driveHasSecret(clientId.trim())
    }
    val work = { f: suspend () -> Unit ->
        failure = null
        busy = true
        Store.scope.launch {
            try {
                f()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failure = reason(e)
            } finally {
                busy = false
            }
        }
        Unit
    }
    suspend fun open(f: Folder) = Store.load(Place.Drive(clientId, f.id, f.name))
    suspend fun create() = open(driveFolders(clientId, true)[0])
    val import = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) work { clientId = importDriveSettings(Store.read(uri)) }
    }
    Page(tr("drive.connect")) {
        Scroll {
            val found = folders
            if (found != null) {
                Text(tr("drive.choose"), Modifier.padding(bottom = 8.dp))
                for (f in found) Choice(onClick = { if (!busy) work { open(f) } }) {
                    Pic(R.drawable.ic_folder, tint = Accent)
                    Text(f.name)
                }
                if (found.none { it.name == FOLDER_NAME }) Sub(tr("drive.create"), enabled = !busy) { work { create() } }
            } else {
                Text(tr("android.drive_about"), color = Muted)
                FieldTitle(tr("drive.client_id"))
                Field(clientId, { clientId = it }, placeholder = "xxxx.apps.googleusercontent.com", ascii = true)
                FieldTitle(tr("drive.client_secret"))
                Field(secret, { secret = it }, placeholder = if (saved) tr("ai.key_saved") else null, hidden = true)
                Text(tr("drive.warning"), Modifier.padding(vertical = 14.dp), color = Muted, style = MaterialTheme.typography.bodySmall)
                Main(
                    tr(if (busy) "common.working" else "drive.google"), Modifier.fillMaxWidth(),
                    !busy && clientId.isNotBlank() && (secret.isNotBlank() || saved),
                ) {
                    work {
                        clientId = checkClientId(clientId)
                        if (!signIn(clientId, secret.trim().ifEmpty { null })) return@work
                        val list = driveFolders(clientId, false)
                        when (list.size) {
                            0 -> create()
                            1 -> open(list[0])
                            else -> folders = list
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                    if (busy && signing != null) Sub(tr("common.cancel")) { signing?.cancel() }
                    else Sub(tr("drive.import"), enabled = !busy) { import.launch(arrayOf("*/*")) }
                }
            }
            failure?.let { Text(it, Modifier.padding(vertical = 12.dp), color = Danger) }
        }
    }
}
