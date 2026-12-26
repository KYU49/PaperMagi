// 画面全体で使う色、書体、部品。画面ごとに色を書かず、必ずここから使う。
// 色はデスクトップ版の `theme.rs` に合わせる。

package app.papermagi

import androidx.annotation.DrawableRes
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.layout
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.graphics.toColorInt

/** 明るい配色と暗い配色。 */
private class Palette(
    val ink: Long,
    val muted: Long,
    val line: Long,
    val base: Long,
    val top: Long,
    val side: Long,
    val head: Long,
    val popover: Long,
    val desk: Long,
    val hover: Long,
    val picked: Long,
    val selected: Long,
    val accent: Long,
    val danger: Long,
    val outline: Long,
)

private val LIGHT = Palette(
    ink = 0xFF17191C,
    muted = 0xFF5B6167,
    line = 0xFFCFD5D8,
    base = 0xFFFFFFFF,
    top = 0xFFD5DBDE,
    side = 0xFFE9EDEF,
    head = 0xFFE3E8EA,
    popover = 0xFFFFFFFF,
    desk = 0xFFDDE2E5,
    hover = 0xFFF0F2F3,
    picked = 0xFFF3D3D5,
    selected = 0xFFFBE9EA,
    accent = 0xFFAB1C23,
    danger = 0xFFB3261E,
    outline = 0xFFB0B7BB,
)

private val DARK = Palette(
    ink = 0xFFE4E6E8,
    muted = 0xFFA0A7AD,
    line = 0xFF3B4044,
    base = 0xFF1F2224,
    top = 0xFF101213,
    side = 0xFF17191B,
    head = 0xFF323739,
    popover = 0xFF2C3033,
    desk = 0xFF131516,
    hover = 0xFF2C3033,
    picked = 0xFF5A2A2E,
    selected = 0xFF40272A,
    accent = 0xFFE0565E,
    danger = 0xFFF2857D,
    outline = 0xFF565D62,
)

private val LocalPalette = staticCompositionLocalOf { LIGHT }

val Ink: Color @Composable get() = Color(LocalPalette.current.ink)
val Muted: Color @Composable get() = Color(LocalPalette.current.muted)
val Line: Color @Composable get() = Color(LocalPalette.current.line)
/** 論文リストなどの地。 */
val Base: Color @Composable get() = Color(LocalPalette.current.base)
/** 上の帯。 */
val Top: Color @Composable get() = Color(LocalPalette.current.top)
/** 左から出す欄。 */
val Side: Color @Composable get() = Color(LocalPalette.current.side)
/** 一覧の見出し。 */
val Head: Color @Composable get() = Color(LocalPalette.current.head)
/** 上に重ねて出すもの。 */
val Popover: Color @Composable get() = Color(LocalPalette.current.popover)
/** PDFの紙の外側。 */
val Desk: Color @Composable get() = Color(LocalPalette.current.desk)
val Hover: Color @Composable get() = Color(LocalPalette.current.hover)
val Picked: Color @Composable get() = Color(LocalPalette.current.picked)
val Selected: Color @Composable get() = Color(LocalPalette.current.selected)
val Accent: Color @Composable get() = Color(LocalPalette.current.accent)
val Danger: Color @Composable get() = Color(LocalPalette.current.danger)

/** PDFの紙と、その上に重ねる色。紙は白いままなので、配色を変えても変えない。 */
val PageWhite = Color.White
val PageInk = Color(LIGHT.ink)
val SelectionBlue = Color(0xFF2468CC)

/** 選んだ配色（`light` か `dark`）。`null` は端末に合わせる。 */
var chosenTheme by mutableStateOf(Prefs.theme)
    private set

fun chooseTheme(theme: String?) {
    chosenTheme = theme
    Prefs.theme = theme
}

@Composable
fun isDark() = when (chosenTheme) {
    null -> isSystemInDarkTheme()
    else -> chosenTheme == "dark"
}

fun hex(text: String): Color = runCatching { Color(text.toColorInt()) }.getOrDefault(Color(0xFF858B90))

@Composable
fun Theme(content: @Composable () -> Unit) =
    CompositionLocalProvider(LocalPalette provides if (isDark()) DARK else LIGHT) { Styled(content) }

@Composable
private fun Styled(content: @Composable () -> Unit) {
    val colors = (if (isDark()) darkColorScheme() else lightColorScheme()).copy(
        primary = Accent,
        onPrimary = Color.White,
        primaryContainer = Picked,
        onPrimaryContainer = Ink,
        secondary = Muted,
        secondaryContainer = Picked,
        onSecondaryContainer = Ink,
        background = Base,
        onBackground = Ink,
        surface = Base,
        onSurface = Ink,
        surfaceVariant = Hover,
        onSurfaceVariant = Muted,
        surfaceContainerLowest = Base,
        surfaceContainerLow = Popover,
        surfaceContainer = Popover,
        surfaceContainerHigh = Popover,
        surfaceContainerHighest = Hover,
        outline = Color(LocalPalette.current.outline),
        outlineVariant = Line,
        error = Danger,
    )
    val base = Typography()
    val type = Typography(
        titleLarge = base.titleLarge.copy(fontSize = 19.sp, fontWeight = FontWeight.Bold),
        titleMedium = base.titleMedium.copy(fontWeight = FontWeight.Bold),
        titleSmall = base.titleSmall.copy(fontWeight = FontWeight.Bold),
        headlineSmall = base.headlineSmall.copy(fontSize = 17.sp, lineHeight = 24.sp, fontWeight = FontWeight.Bold),
        bodyLarge = base.bodyLarge.copy(fontSize = 15.sp, lineHeight = 23.sp, letterSpacing = 0.sp),
        bodyMedium = base.bodyMedium.copy(letterSpacing = 0.sp),
        bodySmall = base.bodySmall.copy(letterSpacing = 0.sp),
        labelLarge = base.labelLarge.copy(letterSpacing = 0.sp),
        labelMedium = base.labelMedium.copy(letterSpacing = 0.sp),
        labelSmall = base.labelSmall.copy(letterSpacing = 0.sp),
    )
    MaterialTheme(colors, typography = type, content = content)
}

@Composable
fun Pic(@DrawableRes id: Int, tip: String? = null, tint: Color = LocalContentColor.current, size: Dp = 22.dp) =
    Icon(painterResource(id), tip, Modifier.size(size), tint)

@Composable
fun PicButton(
    @DrawableRes id: Int,
    tip: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    on: Boolean = false,
    tint: Color = LocalContentColor.current,
    onClick: () -> Unit,
) = IconButton(
    onClick,
    if (on) modifier.padding(4.dp).background(Picked, RoundedCornerShape(8.dp)) else modifier,
    enabled,
) { Pic(id, tip, if (enabled) tint else Muted.copy(alpha = 0.4f)) }

private val shapes = mapOf(
    "star" to R.drawable.mark_star,
    "flag" to R.drawable.mark_flag,
    "circle" to R.drawable.mark_circle,
    "diamond" to R.drawable.mark_diamond,
    "square" to R.drawable.mark_square,
    "triangle" to R.drawable.mark_triangle,
    "heart" to R.drawable.mark_heart,
    "cross" to R.drawable.mark_cross,
)

/** 選べるマークの形。 */
val SHAPES = shapes.keys.toList()

@Composable
fun MarkPic(shape: String, color: String, size: Dp = 16.dp) =
    Pic(shapes[shape] ?: R.drawable.mark_circle, null, hex(color), size)

/** 論文に付いているマークと、「あとで読む」。 */
@Composable
fun MarkPics(ids: List<String>, later: Boolean) = Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
    for (m in Store.marks) if (m.id in ids) MarkPic(m.shape, m.color)
    if (later) Pic(R.drawable.ic_bookmark, tr("scope.read_later"), Muted, 16.dp)
}

@Composable
fun Swatch(color: String, on: Boolean, onClick: () -> Unit) = Box(
    Modifier.size(40.dp).clip(CircleShape).clickable(onClick = onClick),
    Alignment.Center,
) {
    Box(
        Modifier.size(26.dp).background(hex(color), CircleShape)
            .then(if (on) Modifier.border(2.dp, Ink, CircleShape) else Modifier),
    )
}

/** 上に戻るボタンと題名のある画面。 */
@Composable
fun Page(title: String, actions: @Composable RowScope.() -> Unit = {}, content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxSize()) {
        Bar {
            PicButton(R.drawable.ic_back, tr("drive.back")) { Store.back() }
            Text(
                title, Modifier.weight(1f).padding(horizontal = 4.dp),
                style = MaterialTheme.typography.titleMedium,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            actions()
        }
        SignedOut()
        content()
    }

/** ログインが切れたときの知らせ。 */
@Composable
fun SignedOut() {
    val place = Store.place as? Place.Drive ?: return
    // ログインの画面には、ボタンがもうある
    if (!Store.signedOut || Store.screens.last() == Screen.Drive) return
    Row(
        Modifier.fillMaxWidth().background(Selected).padding(start = 18.dp, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(tr("drive_error.expired"), Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
        TextButton({ Store.launch { if (signIn(place.clientId, null)) Store.signedIn() } }) { Text(tr("drive.sign_in")) }
    }
}

@Composable
fun Bar(content: @Composable RowScope.() -> Unit) = Column(Modifier.background(Top).statusBarsPadding()) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 54.dp).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
    HorizontalDivider(color = Line)
}

/** スクロールできるときに、右端に今の位置を出す。`place` は、先頭の位置と見えている長さ（全体を1とする）。 */
@Composable
private fun Modifier.bar(place: () -> Pair<Float, Float>?): Modifier {
    val color = Muted.copy(alpha = 0.55f)
    return drawWithContent {
        drawContent()
        val (from, length) = place() ?: return@drawWithContent
        val (width, tall) = 4.dp.toPx() to maxOf(size.height * length, 32.dp.toPx())
        val top = (size.height - tall) * (from / (1 - length)).coerceIn(0f, 1f)
        drawRoundRect(
            color, Offset(size.width - width - 2.dp.toPx(), top), Size(width, tall), CornerRadius(width / 2),
        )
    }
}

@Composable
fun Modifier.scrollbar(state: ScrollState) = bar {
    val all = (state.maxValue + state.viewportSize).toFloat()
    if (state.maxValue in 1..<Int.MAX_VALUE) state.value / all to state.viewportSize / all else null
}

@Composable
fun Modifier.scrollbar(state: LazyListState) = bar {
    val layout = state.layoutInfo
    val shown = layout.visibleItemsInfo
    if (shown.isEmpty() || !state.canScrollForward && !state.canScrollBackward) return@bar null
    // 見えていない行の高さは、見えている行の平均とみなす
    val each = shown.sumOf { it.size }.toFloat() / shown.size
    val all = each * layout.totalItemsCount + layout.afterContentPadding
    val height = layout.viewportSize.height
    if (all <= height) null
    else (state.firstVisibleItemIndex * each + state.firstVisibleItemScrollOffset) / all to height / all
}

private val SCROLL_SIDE = 18.dp

/** 縦に並べて、はみ出したらスクロールする部分。 */
@Composable
fun Scroll(content: @Composable ColumnScope.() -> Unit) {
    val state = rememberScrollState()
    Column(
        Modifier.fillMaxSize().imePadding().scrollbar(state).verticalScroll(state).navigationBarsPadding()
            .padding(horizontal = SCROLL_SIDE, vertical = 14.dp),
        content = content,
    )
}

/** 内容のまとまりを分ける帯。[Scroll] の中で、画面の端から端まで引く。 */
@Composable
fun Band() = Column(
    Modifier.padding(top = 18.dp).layout { measurable, limits ->
        val side = SCROLL_SIDE.roundToPx()
        val band = measurable.measure(limits.copy(minWidth = limits.maxWidth + side * 2, maxWidth = limits.maxWidth + side * 2))
        layout(limits.maxWidth, band.height) { band.place(-side, 0) }
    },
) {
    HorizontalDivider(color = Line)
    Box(Modifier.fillMaxWidth().height(8.dp).background(Desk))
}

@Composable
fun FieldTitle(text: String, modifier: Modifier = Modifier.padding(top = 18.dp, bottom = 5.dp)) = Text(
    text, modifier,
    color = Muted, style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.Bold,
)

/** 右端に操作を置いた見出し。 */
@Composable
fun FieldTitle(text: String, action: @Composable () -> Unit) =
    Row(Modifier.fillMaxWidth().padding(top = 6.dp).heightIn(min = 48.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
        FieldTitle(text, Modifier)
        action()
    }

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun Choice(
    modifier: Modifier = Modifier,
    on: Boolean = false,
    padding: PaddingValues = PaddingValues(horizontal = 14.dp, vertical = 11.dp),
    onLongClick: (() -> Unit)? = null,
    onClick: () -> Unit,
    content: @Composable RowScope.() -> Unit,
) = Row(
    modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(if (on) Picked else Color.Transparent)
        .combinedClickable(onLongClick = onLongClick, onClick = onClick).padding(padding),
    Arrangement.spacedBy(10.dp),
    Alignment.CenterVertically,
    content,
)

@Composable
fun Field(
    value: String,
    onText: (String) -> Unit,
    modifier: Modifier = Modifier,
    placeholder: String? = null,
    lines: Int = 1,
    hidden: Boolean = false,
    error: Boolean = false,
    /** 英数字だけを入れる欄。全角で入力されないようにする。 */
    ascii: Boolean = false,
    action: ImeAction = ImeAction.Default,
    trailing: (@Composable () -> Unit)? = null,
    onDone: (() -> Unit)? = null,
) = OutlinedTextField(
    value, onText, modifier.fillMaxWidth(),
    textStyle = MaterialTheme.typography.bodyLarge,
    placeholder = placeholder?.let { { Text(it, color = Muted, maxLines = 2, overflow = TextOverflow.Ellipsis) } },
    singleLine = lines == 1,
    minLines = lines,
    maxLines = if (lines == 1) 1 else 12,
    isError = error,
    visualTransformation = if (hidden) PasswordVisualTransformation() else VisualTransformation.None,
    keyboardOptions = KeyboardOptions(
        keyboardType = when {
            hidden -> KeyboardType.Password
            ascii && lines == 1 -> KeyboardType.Uri
            ascii -> KeyboardType.Ascii
            else -> KeyboardType.Text
        },
        imeAction = if (onDone != null && action == ImeAction.Default) ImeAction.Done else action,
    ),
    keyboardActions = KeyboardActions { onDone?.invoke() },
    trailingIcon = trailing,
    shape = RoundedCornerShape(8.dp),
    colors = OutlinedTextFieldDefaults.colors(
        unfocusedBorderColor = Line, unfocusedContainerColor = Base, focusedContainerColor = Base,
    ),
)

@Composable
fun Main(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    Button(onClick, modifier, enabled, RoundedCornerShape(8.dp)) { Text(text) }

@Composable
fun Sub(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    OutlinedButton(onClick, modifier, enabled, RoundedCornerShape(8.dp)) { Text(text, color = if (enabled) Ink else Muted) }

/** 確認や入力の小さな画面。 */
@Composable
fun Ask(
    title: String,
    close: () -> Unit,
    ok: String,
    run: () -> Unit,
    enabled: Boolean = true,
    cancel: String? = tr("common.cancel"),
    onCancel: () -> Unit = close,
    content: @Composable ColumnScope.() -> Unit = {},
) = AlertDialog(
    onDismissRequest = close,
    confirmButton = { TextButton(run, enabled = enabled) { Text(ok, fontWeight = FontWeight.Bold) } },
    dismissButton = cancel?.let { { TextButton(onCancel) { Text(it, color = Muted) } } },
    title = { Text(title) },
    text = {
        Column(Modifier.heightIn(max = 420.dp).verticalScroll(rememberScrollState()), Arrangement.spacedBy(6.dp), content = content)
    },
    shape = RoundedCornerShape(14.dp),
)

/** 知らせと失敗。 */
@Composable
fun StatusBar(modifier: Modifier = Modifier) {
    val s = Store.status?.takeIf { it.reader == null || it.reader === (Store.screens.last() as? Screen.Pdf)?.reader }
        ?: Store.progress?.let { Status(it, false) } ?: return
    Surface(
        modifier.padding(12.dp), RoundedCornerShape(10.dp),
        color = if (s.error) Selected else Ink,
        contentColor = if (s.error) Danger else Base,
        shadowElevation = 6.dp,
    ) {
        Row(Modifier.padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                s.text, Modifier.weight(1f, fill = false).padding(vertical = 12.dp),
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 6, overflow = TextOverflow.Ellipsis,
            )
            if (s.problems.isNotEmpty()) TextButton({ Store.popup = Popup.Problems(s.problems) }) {
                Text(tr("import.problems"))
            }
            if (s.error) PicButton(R.drawable.ic_x, tr("reader.close")) { Store.clearStatus() }
            else Spacer(Modifier.width(16.dp))
        }
    }
}
