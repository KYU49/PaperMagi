package app.papermagi

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** 他の端末での変更を確かめる間隔（ミリ秒）。 */
private const val SYNC_INTERVAL = 30_000L

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        // 画面を作り直したときに、同じものを2回取り込まない
        if (savedInstanceState == null) Store.receive(intent)
        val place = Store.place
        if (Store.core == null && place != null && !Store.opening && canOpen(place)) {
            Store.launch { Store.load(place) }
        }
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.RESUMED) {
                while (true) {
                    if (!Store.opening) Store.sync()
                    delay(SYNC_INTERVAL)
                }
            }
        }
        setContent {
            val dark = isDark()
            // 時計などの文字の色も、選んだ配色に合わせる
            SideEffect {
                val bar = SystemBarStyle.auto(0, 0) { dark }
                enableEdgeToEdge(bar, bar)
            }
            Theme { Root() }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        Store.receive(intent)
    }

    override fun onStop() {
        super.onStop()
        Store.remember()
        for (s in Store.screens) if (s is Screen.Pdf) s.reader.pause()
    }
}

@Composable
private fun Root() {
    Surface(Modifier.fillMaxSize(), color = Base) {
        Box {
            val screen = Store.screens.last()
            BackHandler(Store.screens.size > 1) { Store.back() }
            when (screen) {
                Screen.Home -> if (Store.core == null) StartScreen() else HomeScreen()
                is Screen.Detail -> DetailScreen(screen.id)
                is Screen.Pdf -> ReaderScreen(screen.reader)
                is Screen.Edit -> EditScreen(screen.id)
                is Screen.Cite -> CiteScreen(screen.ids)
                Screen.Marks -> MarksScreen()
                Screen.Settings -> SettingsScreen()
                Screen.Drive -> DriveScreen()
            }
            Popups()
            StatusBar(Modifier.align(Alignment.BottomCenter).navigationBarsPadding().imePadding())
        }
    }
}
