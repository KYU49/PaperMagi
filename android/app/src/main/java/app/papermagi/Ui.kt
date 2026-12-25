// 画面全体で使う色、書体、部品。画面ごとに色を書かず、必ずここから使う。
// 色はデスクトップ版の `theme.rs` に合わせる。

package app.papermagi

import androidx.annotation.DrawableRes
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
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
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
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

val White = Color.White
val Accent = Color(0xFFAB1C23)
val Picked = Color(0xFFF6DCDD)
val Selected = Color(0xFFFCF0F0)
val Ink = Color(0xFF17191C)
val Muted = Color(0xFF62676C)
val Hover = Color(0xFFF2F3F3)
val Line = Color(0xFFE6E8E8)
/** PDFの紙の外側。 */
val Desk = Color(0xFFECEEEE)
val SelectionBlue = Color(0xFF2468CC)
val Danger = Color(0xFFB3261E)

fun hex(text: String): Color = runCatching { Color(text.toColorInt()) }.getOrDefault(Color(0xFF858B90))

private val zen = FontFamily(
    Font(R.font.zen_regular, FontWeight.Normal),
    Font(R.font.zen_medium, FontWeight.Medium),
    Font(R.font.zen_bold, FontWeight.Bold),
)

@Composable
fun Theme(content: @Composable () -> Unit) {
    val colors = lightColorScheme(
        primary = Accent,
        onPrimary = White,
        primaryContainer = Picked,
        onPrimaryContainer = Ink,
        secondary = Muted,
        secondaryContainer = Picked,
        onSecondaryContainer = Ink,
        background = White,
        onBackground = Ink,
        surface = White,
        onSurface = Ink,
        surfaceVariant = Hover,
        onSurfaceVariant = Muted,
        surfaceContainerLowest = White,
        surfaceContainerLow = White,
        surfaceContainer = White,
        surfaceContainerHigh = White,
        surfaceContainerHighest = Hover,
        outline = Color(0xFFB9BEC2),
        outlineVariant = Line,
        error = Danger,
    )
    // 日本語の書体は、中国語や韓国語の文字を持っていない
    val font = if (Texts.language in setOf("ja", "en")) zen else FontFamily.Default
    fun TextStyle.own() = copy(fontFamily = font)
    val base = Typography()
    val type = Typography(
        titleLarge = base.titleLarge.own().copy(fontSize = 19.sp, fontWeight = FontWeight.Bold),
        titleMedium = base.titleMedium.own().copy(fontWeight = FontWeight.Bold),
        titleSmall = base.titleSmall.own().copy(fontWeight = FontWeight.Bold),
        headlineSmall = base.headlineSmall.own().copy(fontSize = 17.sp, fontWeight = FontWeight.Bold),
        bodyLarge = base.bodyLarge.own().copy(fontSize = 15.sp, lineHeight = 23.sp, letterSpacing = 0.sp),
        bodyMedium = base.bodyMedium.own().copy(letterSpacing = 0.sp),
        bodySmall = base.bodySmall.own().copy(letterSpacing = 0.sp),
        labelLarge = base.labelLarge.own().copy(letterSpacing = 0.sp),
        labelMedium = base.labelMedium.own().copy(letterSpacing = 0.sp),
        labelSmall = base.labelSmall.own().copy(letterSpacing = 0.sp),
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
fun Bar(content: @Composable RowScope.() -> Unit) = Column(Modifier.background(White).statusBarsPadding()) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 54.dp).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
    HorizontalDivider(color = Line)
}

/** 縦に並べて、はみ出したらスクロールする部分。 */
@Composable
fun Scroll(content: @Composable ColumnScope.() -> Unit) = Column(
    Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).navigationBarsPadding()
        .padding(horizontal = 18.dp, vertical = 14.dp),
    content = content,
)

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
    colors = OutlinedTextFieldDefaults.colors(unfocusedBorderColor = Line),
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
    val s = Store.status ?: return
    Surface(
        modifier.padding(12.dp), RoundedCornerShape(10.dp),
        color = if (s.error) Color(0xFFFFF4F3) else Ink,
        contentColor = if (s.error) Danger else White,
        shadowElevation = 6.dp,
    ) {
        Row(Modifier.padding(start = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                s.text, Modifier.weight(1f, fill = false).padding(vertical = 12.dp),
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 6, overflow = TextOverflow.Ellipsis,
            )
            if (s.error) PicButton(R.drawable.ic_x, tr("reader.close")) { Store.clearStatus() }
            else Spacer(Modifier.width(16.dp))
        }
    }
}
