package ch.benavo.mountli

import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.View
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebView
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts.RequestMultiplePermissions
import androidx.core.graphics.ColorUtils
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsCompat.Type
import ch.benavo.mountli.files.PhotoJob

/**
 * The window of the app. `scripts/android-app.sh` puts it in the place of the one that Tauri makes.
 *
 * Android draws the bars of the system and the keyboard on top of an app, and only new WebViews tell the page where.
 * So the page gets the space that is left between them, and never hears about the rest.
 */
class MainActivity : TauriActivity() {
    private val frame: View get() = findViewById(android.R.id.content)
    private var page: WebView? = null

    /** Android asks a person only twice. Afterwards it says no at once, and only its settings can change that. */
    private var asked = false
    private val question = registerForActivityResult(RequestMultiplePermissions()) {
        if (PhotoJob.allowed(this)) {
            PhotoJob.plan(applicationContext)
        } else if (!asked && !mayAsk()) {
            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
        }
    }

    private fun mayAsk(): Boolean = shouldShowRequestPermissionRationale(PhotoJob.permissions().first())

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        // Otherwise Android may move the whole window out of the way of the keyboard, in addition to the space below.
        @Suppress("DEPRECATION")
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
        ViewCompat.setOnApplyWindowInsetsListener(frame) { view, insets ->
            val taken = insets.getInsets(Type.systemBars() or Type.displayCutout() or Type.ime())
            view.setPadding(taken.left, taken.top, taken.right, taken.bottom)
            WindowInsetsCompat.CONSUMED
        }
    }

    override fun onWebViewCreate(webView: WebView) {
        page = webView
        webView.addJavascriptInterface(this, "android")
    }

    /** Somebody may come back from the settings. */
    override fun onResume() {
        super.onResume()
        if (PhotoJob.allowed(this)) PhotoJob.plan(applicationContext)
        page?.evaluateJavascript("dispatchEvent(new Event('photos'))", null)
    }

    /** Whether Mountli may read the photos of this phone. */
    @JavascriptInterface
    fun photos(): Boolean = PhotoJob.allowed(this)

    /** Asks for that. The page hears about the answer when it is in front again. */
    @JavascriptInterface
    fun askForPhotos() = runOnUiThread {
        asked = mayAsk()
        question.launch(PhotoJob.permissions())
    }

    /** The page tells its colour, such as "rgb(28, 32, 36)", because Mountli can be dark while the system is light. */
    @JavascriptInterface
    fun paint(color: String) = runOnUiThread {
        val (red, green, blue) = Regex("\\d+").findAll(color).map { it.value.toInt() }.toList()
        val paint = Color.rgb(red, green, blue)
        frame.setBackgroundColor(paint)
        val dark = ColorUtils.calculateLuminance(paint) < 0.5
        val none = Color.TRANSPARENT
        val bars = if (dark) SystemBarStyle.dark(none) else SystemBarStyle.light(none, none)
        enableEdgeToEdge(bars, bars)
    }
}
